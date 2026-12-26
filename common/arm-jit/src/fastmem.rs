use std::ffi::c_void;
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Once;

pub const DEFAULT_PAGE_SHIFT: u32 = 12;
pub const DEFAULT_PAGE_SIZE: usize = 1 << DEFAULT_PAGE_SHIFT;
const MAX_ARENAS: usize = 64;

/// Errors returned by fastmem and software MMU operations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FastmemError {
    OutOfBounds(u64),
    Unmapped(u64),
    PlatformError(String),
}

/// Software MMU fallback for unmapped or MMIO guest addresses.
pub trait SoftMmu {
    fn read(&mut self, addr: u64, size: usize) -> Result<u64, FastmemError>;
    fn write(&mut self, addr: u64, size: usize, value: u64) -> Result<(), FastmemError>;
}

/// Page protection flags for [`FastmemArena`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemProtect {
    None,
    ReadOnly,
    ReadWrite,
    ReadWriteExec,
}

struct ArenaSlot {
    base: AtomicUsize,
    size: AtomicUsize,
    page_size: AtomicUsize,
    last_fault_guest: AtomicU64,
    fault_count: AtomicUsize,
}

impl ArenaSlot {
    const fn empty() -> Self {
        ArenaSlot {
            base: AtomicUsize::new(0),
            size: AtomicUsize::new(0),
            page_size: AtomicUsize::new(DEFAULT_PAGE_SIZE),
            last_fault_guest: AtomicU64::new(0),
            fault_count: AtomicUsize::new(0),
        }
    }
}

static ARENA_SLOTS: [ArenaSlot; MAX_ARENAS] = [const { ArenaSlot::empty() }; MAX_ARENAS];
static HANDLER_INIT: Once = Once::new();

fn register_arena(base: usize, size: usize, page_size: usize) -> Result<usize, FastmemError> {
    ensure_fault_handler_installed();
    for (idx, slot) in ARENA_SLOTS.iter().enumerate() {
        if slot
            .base
            .compare_exchange(0, base, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            slot.size.store(size, Ordering::Release);
            slot.page_size.store(page_size, Ordering::Release);
            slot.last_fault_guest.store(0, Ordering::Release);
            slot.fault_count.store(0, Ordering::Release);
            return Ok(idx);
        }
    }
    Err(FastmemError::PlatformError(
        "maximum number of fastmem arenas exceeded".to_owned(),
    ))
}

fn unregister_arena(slot_idx: usize) {
    if let Some(slot) = ARENA_SLOTS.get(slot_idx) {
        slot.size.store(0, Ordering::Release);
        slot.base.store(0, Ordering::Release);
    }
}

fn find_arena_for_fault(fault_addr: usize) -> Option<&'static ArenaSlot> {
    for slot in &ARENA_SLOTS {
        let base = slot.base.load(Ordering::Acquire);
        if base == 0 {
            continue;
        }
        let size = slot.size.load(Ordering::Acquire);
        if fault_addr >= base && fault_addr < base.saturating_add(size) {
            return Some(slot);
        }
    }
    None
}

/// Host-mapped virtual memory arena with OS page-fault handling and [`SoftMmu`] fallback.
pub struct FastmemArena {
    base: NonNull<u8>,
    size: usize,
    page_size: usize,
    slot_idx: usize,
    committed: Vec<bool>,
}

// SAFETY: The arena owns its reserved virtual memory range and updates slot metadata atomically.
unsafe impl Send for FastmemArena {}
unsafe impl Sync for FastmemArena {}

impl FastmemArena {
    /// Reserves a host virtual memory region of `size` bytes (rounded up to `page_size`)
    /// with `PAGE_NOACCESS` / `PROT_NONE` and installs the process fault handler.
    pub fn new(size: usize) -> Result<Self, FastmemError> {
        let page_size = DEFAULT_PAGE_SIZE;
        let aligned_size = size.max(page_size).next_multiple_of(page_size);
        let base_ptr = platform_reserve(aligned_size)?;
        let base = NonNull::new(base_ptr)
            .ok_or_else(|| FastmemError::PlatformError("reserved null pointer".to_owned()))?;
        let slot_idx = match register_arena(base.as_ptr() as usize, aligned_size, page_size) {
            Ok(idx) => idx,
            Err(err) => {
                unsafe { platform_release(base.as_ptr(), aligned_size) };
                return Err(err);
            }
        };
        let num_pages = aligned_size / page_size;
        Ok(FastmemArena {
            base,
            size: aligned_size,
            page_size,
            slot_idx,
            committed: vec![false; num_pages],
        })
    }

    #[inline]
    pub fn base_ptr(&self) -> *mut u8 {
        self.base.as_ptr()
    }

    #[inline]
    pub fn size(&self) -> usize {
        self.size
    }

    #[inline]
    pub fn fault_count(&self) -> usize {
        ARENA_SLOTS[self.slot_idx].fault_count.load(Ordering::Acquire)
    }

    #[inline]
    pub fn last_fault_guest_addr(&self) -> u64 {
        ARENA_SLOTS[self.slot_idx]
            .last_fault_guest
            .load(Ordering::Acquire)
    }

    /// Commits and sets protection on a guest range `[guest_addr, guest_addr + len)`.
    pub fn map_range(
        &mut self,
        guest_addr: u64,
        len: usize,
        protect: MemProtect,
    ) -> Result<(), FastmemError> {
        let start = usize::try_from(guest_addr).map_err(|_| FastmemError::OutOfBounds(guest_addr))?;
        let end = start
            .checked_add(len)
            .filter(|&e| e <= self.size)
            .ok_or(FastmemError::OutOfBounds(guest_addr))?;

        let start_page = start / self.page_size;
        let end_page = end.div_ceil(self.page_size);
        let region_ptr = unsafe { self.base.as_ptr().add(start_page * self.page_size) };
        let region_len = (end_page - start_page) * self.page_size;
        platform_commit_and_protect(region_ptr, region_len, protect)?;

        for p in start_page..end_page {
            self.committed[p] = protect != MemProtect::None;
        }
        Ok(())
    }

    /// Changes protection on an already-committed guest range (e.g. write-protecting JIT code pages).
    pub fn protect_range(
        &mut self,
        guest_addr: u64,
        len: usize,
        protect: MemProtect,
    ) -> Result<(), FastmemError> {
        let start = usize::try_from(guest_addr).map_err(|_| FastmemError::OutOfBounds(guest_addr))?;
        let end = start
            .checked_add(len)
            .filter(|&e| e <= self.size)
            .ok_or(FastmemError::OutOfBounds(guest_addr))?;

        let start_page = start / self.page_size;
        let end_page = end.div_ceil(self.page_size);
        let region_ptr = unsafe { self.base.as_ptr().add(start_page * self.page_size) };
        let region_len = (end_page - start_page) * self.page_size;
        platform_protect(region_ptr, region_len, protect)
    }

    pub fn is_page_committed(&self, guest_addr: u64) -> bool {
        let Ok(offset) = usize::try_from(guest_addr) else {
            return false;
        };
        if offset >= self.size {
            return false;
        }
        self.committed[offset / self.page_size]
    }

    /// Direct fastmem read when the guest range is mapped and within the arena.
    ///
    /// # Safety
    /// Caller must ensure the guest range is mapped with readable protection (or handled by fault handler).
    pub unsafe fn read_fast<T: Copy>(&self, guest_addr: u64) -> Result<T, FastmemError> {
        let offset = usize::try_from(guest_addr).map_err(|_| FastmemError::OutOfBounds(guest_addr))?;
        let end = offset
            .checked_add(std::mem::size_of::<T>())
            .filter(|&e| e <= self.size)
            .ok_or(FastmemError::OutOfBounds(guest_addr))?;
        let _ = end;
        let ptr = unsafe { self.base.as_ptr().add(offset).cast::<T>() };
        Ok(unsafe { ptr::read_unaligned(ptr) })
    }

    /// Direct fastmem write when the guest range is within the arena.
    ///
    /// # Safety
    /// Caller must ensure the guest range is mapped (a write-protected page triggers the OS fault handler).
    pub unsafe fn write_fast<T: Copy>(&mut self, guest_addr: u64, value: T) -> Result<(), FastmemError> {
        let offset = usize::try_from(guest_addr).map_err(|_| FastmemError::OutOfBounds(guest_addr))?;
        let end = offset
            .checked_add(std::mem::size_of::<T>())
            .filter(|&e| e <= self.size)
            .ok_or(FastmemError::OutOfBounds(guest_addr))?;
        let _ = end;
        let ptr = unsafe { self.base.as_ptr().add(offset).cast::<T>() };
        unsafe { ptr::write_unaligned(ptr, value) };
        Ok(())
    }

    /// Reads `size` bytes (1, 2, 4, or 8) via fastmem if committed, falling back to `soft_mmu`.
    pub fn read_with_fallback(
        &self,
        guest_addr: u64,
        size: usize,
        soft_mmu: &mut impl SoftMmu,
    ) -> Result<u64, FastmemError> {
        if self.is_range_committed(guest_addr, size) {
            unsafe {
                return match size {
                    1 => self.read_fast::<u8>(guest_addr).map(|v| v as u64),
                    2 => self.read_fast::<u16>(guest_addr).map(|v| v as u64),
                    4 => self.read_fast::<u32>(guest_addr).map(|v| v as u64),
                    8 => self.read_fast::<u64>(guest_addr),
                    _ => soft_mmu.read(guest_addr, size),
                };
            }
        }
        soft_mmu.read(guest_addr, size)
    }

    /// Writes `size` bytes (1, 2, 4, or 8) via fastmem if committed, falling back to `soft_mmu`.
    pub fn write_with_fallback(
        &mut self,
        guest_addr: u64,
        size: usize,
        value: u64,
        soft_mmu: &mut impl SoftMmu,
    ) -> Result<(), FastmemError> {
        if self.is_range_committed(guest_addr, size) {
            unsafe {
                return match size {
                    1 => self.write_fast::<u8>(guest_addr, value as u8),
                    2 => self.write_fast::<u16>(guest_addr, value as u16),
                    4 => self.write_fast::<u32>(guest_addr, value as u32),
                    8 => self.write_fast::<u64>(guest_addr, value),
                    _ => soft_mmu.write(guest_addr, size, value),
                };
            }
        }
        soft_mmu.write(guest_addr, size, value)
    }

    fn is_range_committed(&self, guest_addr: u64, size: usize) -> bool {
        let Ok(start) = usize::try_from(guest_addr) else {
            return false;
        };
        let Some(end) = start.checked_add(size) else {
            return false;
        };
        if end > self.size || size == 0 {
            return false;
        }
        let start_page = start / self.page_size;
        let end_page = end.div_ceil(self.page_size);
        self.committed[start_page..end_page].iter().all(|&c| c)
    }
}

impl Drop for FastmemArena {
    fn drop(&mut self) {
        unregister_arena(self.slot_idx);
        unsafe {
            platform_release(self.base.as_ptr(), self.size);
        }
    }
}

#[cfg(windows)]
mod platform {
    use super::*;

    const MEM_COMMIT: u32 = 0x1000;
    const MEM_RESERVE: u32 = 0x2000;
    const MEM_RELEASE: u32 = 0x8000;
    const PAGE_NOACCESS: u32 = 0x01;
    const PAGE_READONLY: u32 = 0x02;
    const PAGE_READWRITE: u32 = 0x04;
    const PAGE_EXECUTE_READWRITE: u32 = 0x40;
    const EXCEPTION_ACCESS_VIOLATION: u32 = 0xC000_0005;
    const EXCEPTION_CONTINUE_EXECUTION: i32 = -1;
    const EXCEPTION_CONTINUE_SEARCH: i32 = 0;

    #[repr(C)]
    struct ExceptionRecord {
        exception_code: u32,
        exception_flags: u32,
        exception_record: *mut ExceptionRecord,
        exception_address: *mut c_void,
        number_parameters: u32,
        exception_information: [usize; 15],
    }

    #[repr(C)]
    struct ExceptionPointers {
        exception_record: *mut ExceptionRecord,
        context_record: *mut c_void,
    }

    type VectoredHandler = unsafe extern "system" fn(*mut ExceptionPointers) -> i32;

    extern "system" {
        fn VirtualAlloc(
            lp_address: *mut c_void,
            dw_size: usize,
            fl_allocation_type: u32,
            fl_protect: u32,
        ) -> *mut c_void;
        fn VirtualProtect(
            lp_address: *mut c_void,
            dw_size: usize,
            fl_new_protect: u32,
            lpfl_old_protect: *mut u32,
        ) -> i32;
        fn VirtualFree(lp_address: *mut c_void, dw_size: usize, dw_free_type: u32) -> i32;
        fn AddVectoredExceptionHandler(first: u32, handler: VectoredHandler) -> *mut c_void;
    }

    fn to_win_prot(protect: MemProtect) -> u32 {
        match protect {
            MemProtect::None => PAGE_NOACCESS,
            MemProtect::ReadOnly => PAGE_READONLY,
            MemProtect::ReadWrite => PAGE_READWRITE,
            MemProtect::ReadWriteExec => PAGE_EXECUTE_READWRITE,
        }
    }

    unsafe extern "system" fn veh_handler(info: *mut ExceptionPointers) -> i32 {
        let record = unsafe { &*(*info).exception_record };
        if record.exception_code != EXCEPTION_ACCESS_VIOLATION || record.number_parameters < 2 {
            return EXCEPTION_CONTINUE_SEARCH;
        }
        let fault_addr = record.exception_information[1];
        let Some(slot) = find_arena_for_fault(fault_addr) else {
            return EXCEPTION_CONTINUE_SEARCH;
        };

        let base = slot.base.load(Ordering::Acquire);
        let page_size = slot.page_size.load(Ordering::Acquire);
        let guest_addr = (fault_addr - base) as u64;
        slot.last_fault_guest.store(guest_addr, Ordering::Release);
        slot.fault_count.fetch_add(1, Ordering::AcqRel);

        let page_start = (fault_addr & !(page_size - 1)) as *mut c_void;
        let mut old_prot = 0u32;
        if unsafe { VirtualProtect(page_start, page_size, PAGE_READWRITE, &mut old_prot) } != 0 {
            EXCEPTION_CONTINUE_EXECUTION
        } else {
            EXCEPTION_CONTINUE_SEARCH
        }
    }

    pub fn ensure_fault_handler_installed() {
        HANDLER_INIT.call_once(|| unsafe {
            AddVectoredExceptionHandler(1, veh_handler);
        });
    }

    pub fn platform_reserve(size: usize) -> Result<*mut u8, FastmemError> {
        let ptr = unsafe { VirtualAlloc(ptr::null_mut(), size, MEM_RESERVE, PAGE_NOACCESS) };
        if ptr.is_null() {
            Err(FastmemError::PlatformError(
                "VirtualAlloc(MEM_RESERVE) failed".to_owned(),
            ))
        } else {
            Ok(ptr.cast::<u8>())
        }
    }

    pub fn platform_commit_and_protect(
        ptr: *mut u8,
        size: usize,
        protect: MemProtect,
    ) -> Result<(), FastmemError> {
        let res = unsafe { VirtualAlloc(ptr.cast::<c_void>(), size, MEM_COMMIT, to_win_prot(protect)) };
        if res.is_null() {
            Err(FastmemError::PlatformError(
                "VirtualAlloc(MEM_COMMIT) failed".to_owned(),
            ))
        } else {
            Ok(())
        }
    }

    pub fn platform_protect(ptr: *mut u8, size: usize, protect: MemProtect) -> Result<(), FastmemError> {
        let mut old_prot = 0u32;
        let ok = unsafe { VirtualProtect(ptr.cast::<c_void>(), size, to_win_prot(protect), &mut old_prot) };
        if ok == 0 {
            Err(FastmemError::PlatformError("VirtualProtect failed".to_owned()))
        } else {
            Ok(())
        }
    }

    pub unsafe fn platform_release(ptr: *mut u8, _size: usize) {
        unsafe {
            VirtualFree(ptr.cast::<c_void>(), 0, MEM_RELEASE);
        }
    }
}

#[cfg(unix)]
mod platform {
    use super::*;

    fn to_unix_prot(protect: MemProtect) -> libc::c_int {
        match protect {
            MemProtect::None => libc::PROT_NONE,
            MemProtect::ReadOnly => libc::PROT_READ,
            MemProtect::ReadWrite => libc::PROT_READ | libc::PROT_WRITE,
            MemProtect::ReadWriteExec => libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC,
        }
    }

    extern "C" fn sigsegv_handler(
        _sig: libc::c_int,
        info: *mut libc::siginfo_t,
        _ucontext: *mut c_void,
    ) {
        if info.is_null() {
            unsafe { libc::abort() };
        }
        let fault_addr = unsafe { (*info).si_addr() as usize };
        let Some(slot) = find_arena_for_fault(fault_addr) else {
            unsafe { libc::abort() };
        };

        let base = slot.base.load(Ordering::Acquire);
        let page_size = slot.page_size.load(Ordering::Acquire);
        let guest_addr = (fault_addr - base) as u64;
        slot.last_fault_guest.store(guest_addr, Ordering::Release);
        slot.fault_count.fetch_add(1, Ordering::AcqRel);

        let page_start = (fault_addr & !(page_size - 1)) as *mut c_void;
        unsafe {
            libc::mprotect(page_start, page_size, libc::PROT_READ | libc::PROT_WRITE);
        }
    }

    pub fn ensure_fault_handler_installed() {
        HANDLER_INIT.call_once(|| unsafe {
            let mut sa: libc::sigaction = std::mem::zeroed();
            sa.sa_sigaction = sigsegv_handler as *const () as usize;
            sa.sa_flags = libc::SA_SIGINFO | libc::SA_RESTART;
            libc::sigemptyset(&mut sa.sa_mask);
            libc::sigaction(libc::SIGSEGV, &sa, ptr::null_mut());
            #[cfg(target_os = "macos")]
            libc::sigaction(libc::SIGBUS, &sa, ptr::null_mut());
        });
    }

    pub fn platform_reserve(size: usize) -> Result<*mut u8, FastmemError> {
        let ptr = unsafe {
            libc::mmap(
                ptr::null_mut(),
                size,
                libc::PROT_NONE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                -1,
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            Err(FastmemError::PlatformError("mmap(PROT_NONE) failed".to_owned()))
        } else {
            Ok(ptr.cast::<u8>())
        }
    }

    pub fn platform_commit_and_protect(
        ptr: *mut u8,
        size: usize,
        protect: MemProtect,
    ) -> Result<(), FastmemError> {
        platform_protect(ptr, size, protect)
    }

    pub fn platform_protect(ptr: *mut u8, size: usize, protect: MemProtect) -> Result<(), FastmemError> {
        let rc = unsafe { libc::mprotect(ptr.cast::<c_void>(), size, to_unix_prot(protect)) };
        if rc != 0 {
            Err(FastmemError::PlatformError("mprotect failed".to_owned()))
        } else {
            Ok(())
        }
    }

    pub unsafe fn platform_release(ptr: *mut u8, size: usize) {
        unsafe {
            libc::munmap(ptr.cast::<c_void>(), size);
        }
    }
}

use platform::{
    ensure_fault_handler_installed, platform_commit_and_protect, platform_protect, platform_release,
    platform_reserve,
};
