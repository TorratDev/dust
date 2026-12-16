//! ARM64 Native Code Execution (NCE) scanner, trap table, and optional `aarch64` host backend.

use arm_jit::{BackendKind, CpuBackend, StepOutcome};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrapKind {
    Svc(u16),
    MrsTpidrro,
    MrsCntvct,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrapDescriptor {
    pub offset: u64,
    pub raw_insn: u32,
    pub kind: TrapKind,
}

/// Scans guest AArch64 `.text` machine words for `SVC` and trapped `MRS` instructions
/// so NCE can patch them with branches to the host trap trampoline.
pub struct NceScanner;

impl NceScanner {
    pub fn scan_text(base_addr: u64, words: &[u32]) -> Vec<TrapDescriptor> {
        let mut traps = Vec::new();
        for (i, &insn) in words.iter().enumerate() {
            let offset = base_addr + (i as u64) * 4;
            if (insn & 0xFFE0_001F) == 0xD400_0001 {
                traps.push(TrapDescriptor {
                    offset,
                    raw_insn: insn,
                    kind: TrapKind::Svc(((insn >> 5) & 0xFFFF) as u16),
                });
            } else if (insn & 0xFFF0_0000) == 0xD530_0000 {
                let sysreg = (insn >> 5) & 0x7FFF;
                if sysreg == 0x5E83 {
                    traps.push(TrapDescriptor {
                        offset,
                        raw_insn: insn,
                        kind: TrapKind::MrsTpidrro,
                    });
                } else if sysreg == 0x5F01 {
                    traps.push(TrapDescriptor {
                        offset,
                        raw_insn: insn,
                        kind: TrapKind::MrsCntvct,
                    });
                }
            }
        }
        traps
    }
}

/// Encodes an AArch64 `BL imm26` instruction from `from` to `to`.
/// Returns `None` if either address is not 4-byte aligned or the offset exceeds `±128 MiB`.
pub fn encode_aarch64_bl(from: u64, to: u64) -> Option<u32> {
    encode_aarch64_branch(0x9400_0000, from, to)
}

/// Encodes an AArch64 `B imm26` instruction from `from` to `to`.
/// Returns `None` if either address is not 4-byte aligned or the offset exceeds `±128 MiB`.
pub fn encode_aarch64_b(from: u64, to: u64) -> Option<u32> {
    encode_aarch64_branch(0x1400_0000, from, to)
}

fn encode_aarch64_branch(opcode: u32, from: u64, to: u64) -> Option<u32> {
    if (from & 3) != 0 || (to & 3) != 0 {
        return None;
    }
    let delta = (to as i128) - (from as i128);
    let imm26 = delta >> 2;
    if !(-(1 << 25)..(1 << 25)).contains(&imm26) {
        return None;
    }
    Some(opcode | ((imm26 as u32) & 0x03FF_FFFF))
}

/// Patched guest `.text` words paired with a 16-byte-aligned trampoline stub table.
#[derive(Clone, Debug)]
pub struct NceTrampolineTable {
    pub base_addr: u64,
    pub traps: Vec<TrapDescriptor>,
    pub patched_text: Vec<u32>,
    pub trampoline_words: Vec<u32>,
    pub trampoline_base_addr: u64,
}

impl NceTrampolineTable {
    /// Number of 32-bit AArch64 instructions per trampoline stub.
    pub const STUB_WORDS: usize = 4;

    /// Scans `text_words`, generates a 16-byte-aligned trampoline table immediately after the
    /// text region, and patches each trapped `SVC`/`MRS` instruction with `BL` to its stub.
    pub fn build(base_addr: u64, text_words: &[u32]) -> Self {
        const MOVZ_X16_BASE: u32 = 0xD280_0010;
        const NOP: u32 = 0xD503_201F;
        const RET: u32 = 0xD65F_03C0;

        let traps = NceScanner::scan_text(base_addr, text_words);
        let mut patched_text = text_words.to_vec();

        // Align the trampoline table start to 16 bytes (4 words).
        let text_end_addr = base_addr + (text_words.len() as u64) * 4;
        let trampoline_base_addr = (text_end_addr + 15) & !15;
        let mut trampoline_words = Vec::with_capacity(traps.len() * Self::STUB_WORDS);

        for (idx, trap) in traps.iter().enumerate() {
            let stub_addr = trampoline_base_addr + ((idx * Self::STUB_WORDS) as u64) * 4;
            let trap_imm = (idx as u32) & 0xFFFF;
            trampoline_words.push(MOVZ_X16_BASE | (trap_imm << 5));
            trampoline_words.push(NOP);
            trampoline_words.push(NOP);
            trampoline_words.push(RET);

            let word_idx = ((trap.offset - base_addr) / 4) as usize;
            if let Some(bl) = encode_aarch64_bl(trap.offset, stub_addr) {
                if let Some(slot) = patched_text.get_mut(word_idx) {
                    *slot = bl;
                }
            }
        }

        NceTrampolineTable {
            base_addr,
            traps,
            patched_text,
            trampoline_words,
            trampoline_base_addr,
        }
    }
}

#[cfg(target_arch = "aarch64")]
mod native_arm64 {
    use super::NceTrampolineTable;
    use std::ptr::NonNull;

    pub struct NativeCodeMapping {
        ptr: NonNull<u8>,
        len: usize,
        text_bytes_len: usize,
    }

    // SAFETY: The mapped RX code buffer is immutable once published and freed on Drop.
    unsafe impl Send for NativeCodeMapping {}
    unsafe impl Sync for NativeCodeMapping {}

    impl NativeCodeMapping {
        pub fn from_table(table: &NceTrampolineTable) -> Option<Self> {
            let text_bytes_len = table.patched_text.len() * 4;
            let pad_bytes = (table.trampoline_base_addr
                - (table.base_addr + text_bytes_len as u64)) as usize;
            let tramp_bytes_len = table.trampoline_words.len() * 4;
            let total_bytes = (text_bytes_len + pad_bytes + tramp_bytes_len).max(4096);
            let page_aligned = (total_bytes + 4095) & !4095;

            let ptr = alloc_rw(page_aligned)?;
            unsafe {
                let base = ptr.as_ptr();
                std::ptr::write_bytes(base, 0, page_aligned);
                for (i, &w) in table.patched_text.iter().enumerate() {
                    std::ptr::copy_nonoverlapping(w.to_le_bytes().as_ptr(), base.add(i * 4), 4);
                }
                let tramp_off = text_bytes_len + pad_bytes;
                for (i, &w) in table.trampoline_words.iter().enumerate() {
                    std::ptr::copy_nonoverlapping(
                        w.to_le_bytes().as_ptr(),
                        base.add(tramp_off + i * 4),
                        4,
                    );
                }
            }

            if !protect_rx(ptr, page_aligned) {
                unsafe { free_mem(ptr, page_aligned) };
                return None;
            }

            let mapping = NativeCodeMapping {
                ptr,
                len: page_aligned,
                text_bytes_len,
            };
            mapping.invalidate_icache(0, page_aligned);
            Some(mapping)
        }

        pub fn code_ptr(&self) -> *const u8 {
            self.ptr.as_ptr()
        }

        pub fn len(&self) -> usize {
            self.len
        }

        pub fn invalidate_icache(&self, offset: usize, len: usize) {
            let start = offset.min(self.len);
            let end = offset.saturating_add(len).min(self.len);
            if end <= start {
                return;
            }
            let ptr = unsafe { self.ptr.as_ptr().add(start) };
            flush_icache_range(ptr, end - start);
        }
    }

    impl Drop for NativeCodeMapping {
        fn drop(&mut self) {
            unsafe {
                free_mem(self.ptr, self.len);
            }
        }
    }

    #[cfg(unix)]
    fn alloc_rw(len: usize) -> Option<NonNull<u8>> {
        const PROT_READ: i32 = 0x1;
        const PROT_WRITE: i32 = 0x2;
        const MAP_PRIVATE: i32 = 0x02;
        #[cfg(target_os = "macos")]
        const MAP_ANON: i32 = 0x1000;
        #[cfg(not(target_os = "macos"))]
        const MAP_ANON: i32 = 0x20;

        extern "C" {
            fn mmap(
                addr: *mut u8,
                len: usize,
                prot: i32,
                flags: i32,
                fd: i32,
                offset: isize,
            ) -> *mut u8;
        }

        let p = unsafe {
            mmap(
                std::ptr::null_mut(),
                len,
                PROT_READ | PROT_WRITE,
                MAP_PRIVATE | MAP_ANON,
                -1,
                0,
            )
        };
        if p as isize == -1 {
            None
        } else {
            NonNull::new(p)
        }
    }

    #[cfg(unix)]
    fn protect_rx(ptr: NonNull<u8>, len: usize) -> bool {
        const PROT_READ: i32 = 0x1;
        const PROT_EXEC: i32 = 0x4;
        extern "C" {
            fn mprotect(addr: *mut u8, len: usize, prot: i32) -> i32;
        }
        unsafe { mprotect(ptr.as_ptr(), len, PROT_READ | PROT_EXEC) == 0 }
    }

    #[cfg(unix)]
    unsafe fn free_mem(ptr: NonNull<u8>, len: usize) {
        extern "C" {
            fn munmap(addr: *mut u8, len: usize) -> i32;
        }
        let _ = munmap(ptr.as_ptr(), len);
    }

    #[cfg(unix)]
    fn flush_icache_range(ptr: *const u8, len: usize) {
        let start = ptr as usize;
        let end = start + len;
        let mut addr = start & !63;
        while addr < end {
            unsafe {
                std::arch::asm!(
                    "dc cvau, {0}",
                    "dsb ish",
                    "ic ivau, {0}",
                    in(reg) addr,
                    options(nostack, preserves_flags)
                );
            }
            addr += 64;
        }
        unsafe {
            std::arch::asm!("dsb ish", "isb", options(nostack, preserves_flags));
        }
    }

    #[cfg(windows)]
    fn alloc_rw(len: usize) -> Option<NonNull<u8>> {
        const MEM_COMMIT: u32 = 0x1000;
        const MEM_RESERVE: u32 = 0x2000;
        const PAGE_READWRITE: u32 = 0x04;
        extern "system" {
            fn VirtualAlloc(addr: *mut u8, size: usize, alloc_type: u32, protect: u32) -> *mut u8;
        }
        let p = unsafe {
            VirtualAlloc(
                std::ptr::null_mut(),
                len,
                MEM_COMMIT | MEM_RESERVE,
                PAGE_READWRITE,
            )
        };
        NonNull::new(p)
    }

    #[cfg(windows)]
    fn protect_rx(ptr: NonNull<u8>, len: usize) -> bool {
        const PAGE_EXECUTE_READ: u32 = 0x20;
        extern "system" {
            fn VirtualProtect(
                addr: *mut u8,
                size: usize,
                new_protect: u32,
                old_protect: *mut u32,
            ) -> i32;
        }
        let mut old = 0u32;
        unsafe { VirtualProtect(ptr.as_ptr(), len, PAGE_EXECUTE_READ, &mut old) != 0 }
    }

    #[cfg(windows)]
    unsafe fn free_mem(ptr: NonNull<u8>, _len: usize) {
        const MEM_RELEASE: u32 = 0x8000;
        extern "system" {
            fn VirtualFree(addr: *mut u8, size: usize, free_type: u32) -> i32;
        }
        let _ = VirtualFree(ptr.as_ptr(), 0, MEM_RELEASE);
    }

    #[cfg(windows)]
    fn flush_icache_range(ptr: *const u8, len: usize) {
        extern "system" {
            fn GetCurrentProcess() -> *mut u8;
            fn FlushInstructionCache(process: *mut u8, base: *const u8, size: usize) -> i32;
        }
        unsafe {
            let _ = FlushInstructionCache(GetCurrentProcess(), ptr, len);
        }
    }
}

/// NCE backend implementation. Native execution is active only when `target_arch = "aarch64"`.
pub struct NceBackend {
    pub traps: Vec<TrapDescriptor>,
    pub table: NceTrampolineTable,
    #[cfg(target_arch = "aarch64")]
    mapping: Option<native_arm64::NativeCodeMapping>,
}

impl NceBackend {
    pub fn new(base_addr: u64, text_words: &[u32]) -> Self {
        let table = NceTrampolineTable::build(base_addr, text_words);
        let traps = table.traps.clone();
        #[cfg(target_arch = "aarch64")]
        let mapping = native_arm64::NativeCodeMapping::from_table(&table);
        NceBackend {
            traps,
            table,
            #[cfg(target_arch = "aarch64")]
            mapping,
        }
    }

    pub const fn is_supported() -> bool {
        cfg!(target_arch = "aarch64")
    }

    pub fn has_native_mapping(&self) -> bool {
        #[cfg(target_arch = "aarch64")]
        {
            self.mapping.is_some()
        }
        #[cfg(not(target_arch = "aarch64"))]
        {
            false
        }
    }
}

impl CpuBackend for NceBackend {
    fn kind(&self) -> BackendKind {
        if Self::is_supported() {
            BackendKind::Native
        } else {
            BackendKind::CraneliftJit
        }
    }

    fn run_cycles(&mut self, _budget: u64) -> StepOutcome {
        StepOutcome {
            cycles_executed: 0,
            halted: false,
        }
    }

    fn invalidate_range(&mut self, start_addr: u64, end_addr: u64) {
        #[cfg(target_arch = "aarch64")]
        if let Some(mapping) = &self.mapping {
            if end_addr > start_addr && start_addr >= self.table.base_addr {
                let offset = (start_addr - self.table.base_addr) as usize;
                let len = (end_addr - start_addr) as usize;
                mapping.invalidate_icache(offset, len);
            }
        }
        #[cfg(not(target_arch = "aarch64"))]
        let _ = (start_addr, end_addr);
    }

    fn flush_cache(&mut self) {
        #[cfg(target_arch = "aarch64")]
        if let Some(mapping) = &self.mapping {
            mapping.invalidate_icache(0, mapping.len());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_branch_handles_forward_backward_alignment_and_range() {
        // Forward +16 bytes -> imm26 = 4
        assert_eq!(encode_aarch64_bl(0x1000, 0x1010), Some(0x9400_0004));
        assert_eq!(encode_aarch64_b(0x1000, 0x1010), Some(0x1400_0004));

        // Backward -8 bytes -> imm26 = -2 (0x03FF_FFFE)
        assert_eq!(encode_aarch64_bl(0x1008, 0x1000), Some(0x97FF_FFFE));

        // Unaligned rejected
        assert_eq!(encode_aarch64_bl(0x1002, 0x1010), None);
        assert_eq!(encode_aarch64_b(0x1000, 0x1011), None);

        // Out of +-128 MiB range rejected
        assert_eq!(encode_aarch64_bl(0x1000, 0x1000 + (128 << 20)), None);
    }

    #[test]
    fn trampoline_table_patches_svc_and_mrs_to_bl() {
        let words = [
            0xD280_0000, // MOVZ X0, #0
            0xD400_0021, // SVC #1
            0xD53B_D060, // MRS X0, TPIDRRO_EL0 (sysreg 0x5E83)
            0xD53B_E021, // MRS X1, CNTVCT_EL0  (sysreg 0x5F01)
            0xD65F_03C0, // RET
        ];
        let table = NceTrampolineTable::build(0x8000_0000, &words);
        assert_eq!(table.traps.len(), 3);
        assert_eq!(table.traps[0].kind, TrapKind::Svc(1));
        assert_eq!(table.traps[1].kind, TrapKind::MrsTpidrro);
        assert_eq!(table.traps[2].kind, TrapKind::MrsCntvct);

        // Text is 5 words (20 bytes) -> aligned to 16 bytes = +32 bytes = 0x8000_0020
        assert_eq!(table.trampoline_base_addr, 0x8000_0020);
        assert_eq!(table.trampoline_words.len(), 3 * NceTrampolineTable::STUB_WORDS);

        // Verify each trapped word was patched to BL targeting its stub
        assert_eq!(
            table.patched_text[1],
            encode_aarch64_bl(0x8000_0004, 0x8000_0020).unwrap()
        );
        assert_eq!(
            table.patched_text[2],
            encode_aarch64_bl(0x8000_0008, 0x8000_0030).unwrap()
        );
        assert_eq!(
            table.patched_text[3],
            encode_aarch64_bl(0x8000_000C, 0x8000_0040).unwrap()
        );
        // Untrapped instructions preserved
        assert_eq!(table.patched_text[0], 0xD280_0000);
        assert_eq!(table.patched_text[4], 0xD65F_03C0);

        // Verify stub contents (MOVZ X16, #idx ... RET)
        assert_eq!(table.trampoline_words[0], 0xD280_0010);
        assert_eq!(table.trampoline_words[3], 0xD65F_03C0);
        assert_eq!(table.trampoline_words[4], 0xD280_0010 | (1 << 5));
        assert_eq!(table.trampoline_words[8], 0xD280_0010 | (2 << 5));
    }

    #[test]
    fn nce_backend_builds_traps_and_table() {
        let words = [0xD400_0001, 0xD65F_03C0]; // SVC #0, RET
        let mut backend = NceBackend::new(0x1000_0000, &words);
        assert_eq!(backend.traps.len(), 1);
        assert_eq!(backend.table.traps.len(), 1);
        backend.invalidate_range(0x1000_0000, 0x1000_0008);
        backend.flush_cache();
        assert_eq!(backend.has_native_mapping(), NceBackend::is_supported());
    }
}
