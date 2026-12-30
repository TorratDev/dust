use super::{helpers, state::CpuState, Jit};
use crate::emu::Emu;
use cranelift_codegen::settings::{self, Configurable};
use cranelift_jit::{JITBuilder, JITModule};
use std::collections::HashMap;

pub type BlockFn = extern "C" fn(
    emu: *mut Emu<Jit>,
    state: *mut CpuState,
    ptrs: *const u8,
    timings: *const u8,
    max_cycles: u32,
) -> u32;

pub const MAX_CACHED_BLOCKS: usize = 16_384;
pub const PAGE_SHIFT: u32 = 14; // 16 KiB, matching bus Ptrs::PAGE_SHIFT

/// Maps mirrored guest addresses to a canonical address in a single alias period.
/// False aliasing when the main RAM size differs (debugger 8 MiB) or SWRAM layout is 32 KiB is
/// intentional: it can only cause extra invalidation, never a missed one.
#[inline]
pub(crate) fn canonical_addr(addr: u32) -> u32 {
    match addr >> 24 {
        0x02 => 0x0200_0000 | (addr & 0x003F_FFFF), // 4 MiB period
        0x03 => 0x0300_0000 | (addr & 0x0000_3FFF), // 16 KiB period (smallest SWRAM mirror)
        0x06 => 0x0600_0000 | (addr & 0x0001_FFFF), // 128 KiB period (VRAM)
        _ => addr,
    }
}

const FAST_CACHE_SIZE: usize = 4096;
const FAST_CACHE_MASK: usize = FAST_CACHE_SIZE - 1;

#[derive(Clone, Copy)]
struct FastEntry {
    key: u32,
    fn_ptr: Option<BlockFn>,
}

const EMPTY_FAST_ENTRY: FastEntry = FastEntry {
    key: 0,
    fn_ptr: None,
};

#[derive(Clone, Copy)]
pub struct CompiledBlock {
    pub fn_ptr: BlockFn,
    pub start_addr: u32,
    pub end_addr: u32,
}

pub struct BlockCache {
    is_arm9: bool,
    max_cached_blocks: usize,
    module: Option<JITModule>,
    blocks: HashMap<u32, CompiledBlock>,
    page_blocks: HashMap<u32, Vec<u32>>,
    fast: Vec<FastEntry>,
    pub pages_to_reenable: Vec<u32>,
}

impl Default for BlockCache {
    fn default() -> Self {
        Self::new(true)
    }
}

impl BlockCache {
    pub fn new(is_arm9: bool) -> Self {
        BlockCache {
            is_arm9,
            max_cached_blocks: MAX_CACHED_BLOCKS,
            module: None,
            blocks: HashMap::new(),
            page_blocks: HashMap::new(),
            fast: vec![EMPTY_FAST_ENTRY; FAST_CACHE_SIZE],
            pages_to_reenable: Vec::new(),
        }
    }

    pub fn set_max_cached_blocks(&mut self, max: usize) {
        self.max_cached_blocks = max.max(1);
    }

    #[inline]
    pub fn pack_key(pc: u32, thumb: bool) -> u32 {
        (pc & !1) | (thumb as u32)
    }

    /// Initializes the Cranelift JIT module if not yet created, returning an error instead of
    /// panicking if the host/target does not support JIT compilation or executable mapping.
    pub fn try_init(&mut self) -> Result<(), String> {
        if self.module.is_some() {
            return Ok(());
        }

        let mut flag_builder = settings::builder();
        #[cfg(target_os = "android")]
        {
            // Fast compilation avoids frame hitches on budget ARM64 cores; PIC is required on Android.
            flag_builder
                .set("opt_level", "none")
                .map_err(|e| e.to_string())?;
            flag_builder
                .set("is_pic", "true")
                .map_err(|e| e.to_string())?;
        }
        #[cfg(not(target_os = "android"))]
        {
            flag_builder
                .set("opt_level", "speed")
                .map_err(|e| e.to_string())?;
            flag_builder
                .set("is_pic", "false")
                .map_err(|e| e.to_string())?;
        }
        flag_builder
            .set("use_colocated_libcalls", "false")
            .map_err(|e| e.to_string())?;
        if !cfg!(debug_assertions) {
            flag_builder
                .set("enable_verifier", "false")
                .map_err(|e| e.to_string())?;
        }
        flag_builder
            .set("unwind_info", "false")
            .map_err(|e| e.to_string())?;

        let isa_builder = cranelift_native::builder().map_err(|e| e.to_string())?;
        let isa = isa_builder
            .finish(settings::Flags::new(flag_builder))
            .map_err(|e| e.to_string())?;

        let mut builder = JITBuilder::with_isa(isa, cranelift_module::default_libcall_names());
        helpers::register_symbols(&mut builder);
        self.module = Some(JITModule::new(builder));
        Ok(())
    }

    pub fn ensure_module(&mut self) -> &mut JITModule {
        self.try_init().expect("failed to build Cranelift ISA");
        self.module.as_mut().unwrap()
    }

    #[inline]
    pub fn get(&self, key: u32) -> Option<BlockFn> {
        let entry = self.fast[(key as usize) & FAST_CACHE_MASK];
        if entry.key == key {
            if let Some(fn_ptr) = entry.fn_ptr {
                return Some(fn_ptr);
            }
        }
        self.blocks.get(&key).map(|b| b.fn_ptr)
    }

    #[inline]
    fn block_canonical_range(block: &CompiledBlock) -> (u32, u32) {
        let start = canonical_addr(block.start_addr);
        let len = block
            .end_addr
            .saturating_sub(block.start_addr)
            .max(1);
        (start, start.wrapping_add(len))
    }

    pub fn insert(&mut self, key: u32, block: CompiledBlock) {
        self.blocks.insert(key, block);
        self.fast[(key as usize) & FAST_CACHE_MASK] = FastEntry {
            key,
            fn_ptr: Some(block.fn_ptr),
        };
        let (start, end) = Self::block_canonical_range(&block);
        let start_page = start >> PAGE_SHIFT;
        let end_page = end.saturating_sub(1) >> PAGE_SHIFT;
        for page in start_page..=end_page {
            let entry = self.page_blocks.entry(page).or_default();
            if !entry.contains(&key) {
                entry.push(key);
            }
        }
    }

    pub fn should_flush(&self) -> bool {
        self.blocks.len() >= self.max_cached_blocks
    }

    pub fn flush_all(&mut self) {
        self.blocks.clear();
        self.fast.fill(EMPTY_FAST_ENTRY);
        for page in self.page_blocks.keys() {
            self.pages_to_reenable.push(*page);
        }
        self.page_blocks.clear();
        self.module = None;
    }

    fn invalidate_canonical_range(&mut self, start: u32, end: u32) {
        if start >= end {
            return;
        }
        let start_page = start >> PAGE_SHIFT;
        let end_page = (end - 1) >> PAGE_SHIFT;
        for page in start_page..=end_page {
            let Some(keys) = self.page_blocks.get_mut(&page) else {
                continue;
            };
            let mut i = 0;
            while i < keys.len() {
                let key = keys[i];
                let remove = if let Some(block) = self.blocks.get(&key) {
                    let (block_start, block_end) = Self::block_canonical_range(block);
                    block_start < end && block_end > start
                } else {
                    true
                };
                if remove {
                    self.blocks.remove(&key);
                    let idx = (key as usize) & FAST_CACHE_MASK;
                    if self.fast[idx].key == key {
                        self.fast[idx] = EMPTY_FAST_ENTRY;
                    }
                    keys.swap_remove(i);
                } else {
                    i += 1;
                }
            }
            if keys.is_empty() {
                self.page_blocks.remove(&page);
                self.pages_to_reenable.push(page);
            }
        }
    }

    pub fn invalidate_word(&mut self, addr: u32) {
        let word_start = canonical_addr(addr & !3);
        self.invalidate_canonical_range(word_start, word_start.saturating_add(4));
    }

    pub fn invalidate_word_range(&mut self, (start, end): (u32, u32)) {
        if start >= end {
            return;
        }
        let mut cur = start;
        while cur < end {
            let (base, period) = match cur >> 24 {
                0x02 => (0x0200_0000u32, 0x0040_0000u32),
                0x03 => (0x0300_0000u32, 0x0000_4000u32),
                0x06 => (0x0600_0000u32, 0x0002_0000u32),
                _ => (0, 0),
            };
            let next_boundary = if period == 0 {
                end
            } else {
                let off = cur.wrapping_sub(base);
                base.wrapping_add((off / period + 1).saturating_mul(period))
            };
            let chunk_end = if next_boundary <= cur {
                end
            } else {
                end.min(next_boundary)
            };
            let canonical_start = canonical_addr(cur);
            let canonical_end = canonical_start.wrapping_add(chunk_end - cur);
            self.invalidate_canonical_range(canonical_start, canonical_end);
            cur = chunk_end;
        }
    }

    #[inline]
    pub fn is_arm9(&self) -> bool {
        self.is_arm9
    }

    #[inline]
    pub fn has_page(&self, page: u32) -> bool {
        self.page_blocks.contains_key(&page)
    }
}
