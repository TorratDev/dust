use ahash::AHashMap;
use bitflags::bitflags;

pub const PAGE_SHIFT: u64 = 12;
pub const PAGE_SIZE: usize = 1 << PAGE_SHIFT; // 4 KiB
pub const PAGE_MASK: u64 = (PAGE_SIZE as u64) - 1;

bitflags! {
    /// 4 KiB page access permissions.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct PagePerms: u8 {
        const READ  = 1 << 0;
        const WRITE = 1 << 1;
        const EXEC  = 1 << 2;
        const RW    = Self::READ.bits() | Self::WRITE.bits();
        const RX    = Self::READ.bits() | Self::EXEC.bits();
        const RWX   = Self::READ.bits() | Self::WRITE.bits() | Self::EXEC.bits();
    }
}

/// Logical Horizon address-space region classification.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MemoryRegionKind {
    Code,
    Heap,
    Linear,
    Stack,
    IpcTls,
    Shared,
    Io,
}

/// Errors returned by [`VirtualMemory`] operations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemoryError {
    Unaligned,
    AlreadyMapped,
    Unmapped,
    PermissionDenied,
    ZeroSize,
}

#[derive(Clone, Debug)]
struct Page {
    perms: PagePerms,
    kind: MemoryRegionKind,
    data: Box<[u8; PAGE_SIZE]>,
}

/// Metadata returned by [`VirtualMemory::query`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageInfo {
    pub perms: PagePerms,
    pub kind: MemoryRegionKind,
}

/// 4 KiB page-granular virtual memory manager with RWX permission checks.
#[derive(Clone, Debug, Default)]
pub struct VirtualMemory {
    pages: AHashMap<u64, Page>,
}

impl VirtualMemory {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn mapped_page_count(&self) -> usize {
        self.pages.len()
    }

    /// Returns all mapped 4 KiB pages sorted by ascending guest base address.
    pub fn mapped_pages(&self) -> Vec<(u64, PageInfo, &[u8; PAGE_SIZE])> {
        let mut pages: Vec<(u64, PageInfo, &[u8; PAGE_SIZE])> = self
            .pages
            .iter()
            .map(|(&page_idx, p)| {
                (
                    page_idx << PAGE_SHIFT,
                    PageInfo {
                        perms: p.perms,
                        kind: p.kind,
                    },
                    &*p.data,
                )
            })
            .collect();
        pages.sort_unstable_by_key(|&(base_addr, _, _)| base_addr);
        pages
    }

    #[inline]
    fn validate_range(addr: u64, size: usize) -> Result<(u64, usize), MemoryError> {
        if size == 0 {
            return Err(MemoryError::ZeroSize);
        }
        if (addr & PAGE_MASK) != 0 || (size & (PAGE_SIZE - 1)) != 0 {
            return Err(MemoryError::Unaligned);
        }
        Ok((addr >> PAGE_SHIFT, size >> PAGE_SHIFT))
    }

    /// Maps `size` bytes at `addr` (both must be 4 KiB aligned).
    pub fn map(
        &mut self,
        addr: u64,
        size: usize,
        perms: PagePerms,
        kind: MemoryRegionKind,
    ) -> Result<(), MemoryError> {
        let (start_page, num_pages) = Self::validate_range(addr, size)?;
        for i in 0..num_pages as u64 {
            if self.pages.contains_key(&(start_page + i)) {
                return Err(MemoryError::AlreadyMapped);
            }
        }
        for i in 0..num_pages as u64 {
            self.pages.insert(
                start_page + i,
                Page {
                    perms,
                    kind,
                    data: Box::new([0u8; PAGE_SIZE]),
                },
            );
        }
        Ok(())
    }

    /// Unmaps `size` bytes starting at `addr`.
    pub fn unmap(&mut self, addr: u64, size: usize) -> Result<(), MemoryError> {
        let (start_page, num_pages) = Self::validate_range(addr, size)?;
        for i in 0..num_pages as u64 {
            if !self.pages.contains_key(&(start_page + i)) {
                return Err(MemoryError::Unmapped);
            }
        }
        for i in 0..num_pages as u64 {
            self.pages.remove(&(start_page + i));
        }
        Ok(())
    }

    /// Updates permissions on a mapped range.
    pub fn reprotect(&mut self, addr: u64, size: usize, perms: PagePerms) -> Result<(), MemoryError> {
        let (start_page, num_pages) = Self::validate_range(addr, size)?;
        for i in 0..num_pages as u64 {
            if !self.pages.contains_key(&(start_page + i)) {
                return Err(MemoryError::Unmapped);
            }
        }
        for i in 0..num_pages as u64 {
            if let Some(page) = self.pages.get_mut(&(start_page + i)) {
                page.perms = perms;
            }
        }
        Ok(())
    }

    pub fn query(&self, addr: u64) -> Option<PageInfo> {
        self.pages.get(&(addr >> PAGE_SHIFT)).map(|p| PageInfo {
            perms: p.perms,
            kind: p.kind,
        })
    }

    /// Reads `dst.len()` bytes starting at `addr`, checking [`PagePerms::READ`] on each page.
    pub fn read(&self, addr: u64, dst: &mut [u8]) -> Result<(), MemoryError> {
        self.read_with_perms(addr, dst, PagePerms::READ)
    }

    /// Fetches executable code bytes starting at `addr`, checking [`PagePerms::EXEC`].
    pub fn fetch_code(&self, addr: u64, dst: &mut [u8]) -> Result<(), MemoryError> {
        self.read_with_perms(addr, dst, PagePerms::EXEC)
    }

    fn read_with_perms(
        &self,
        mut addr: u64,
        mut dst: &mut [u8],
        required: PagePerms,
    ) -> Result<(), MemoryError> {
        if dst.is_empty() {
            return Ok(());
        }
        let first_off = (addr & PAGE_MASK) as usize;
        if dst.len() <= PAGE_SIZE - first_off {
            let page = self
                .pages
                .get(&(addr >> PAGE_SHIFT))
                .ok_or(MemoryError::Unmapped)?;
            if !page.perms.contains(required) {
                return Err(MemoryError::PermissionDenied);
            }
            dst.copy_from_slice(&page.data[first_off..first_off + dst.len()]);
            return Ok(());
        }
        while !dst.is_empty() {
            let page_idx = addr >> PAGE_SHIFT;
            let page_off = (addr & PAGE_MASK) as usize;
            let page = self.pages.get(&page_idx).ok_or(MemoryError::Unmapped)?;
            if !page.perms.contains(required) {
                return Err(MemoryError::PermissionDenied);
            }
            let chunk = dst.len().min(PAGE_SIZE - page_off);
            dst[..chunk].copy_from_slice(&page.data[page_off..page_off + chunk]);
            addr = addr.wrapping_add(chunk as u64);
            dst = &mut dst[chunk..];
        }
        Ok(())
    }

    /// Writes `src` starting at `addr`, checking [`PagePerms::WRITE`] on every touched page
    /// before mutating any bytes.
    pub fn write(&mut self, addr: u64, src: &[u8]) -> Result<(), MemoryError> {
        if src.is_empty() {
            return Ok(());
        }
        let first_off = (addr & PAGE_MASK) as usize;
        if src.len() <= PAGE_SIZE - first_off {
            let page = self
                .pages
                .get_mut(&(addr >> PAGE_SHIFT))
                .ok_or(MemoryError::Unmapped)?;
            if !page.perms.contains(PagePerms::WRITE) {
                return Err(MemoryError::PermissionDenied);
            }
            page.data[first_off..first_off + src.len()].copy_from_slice(src);
            return Ok(());
        }

        // Pre-validate all touched pages so failed writes are atomic.
        let mut check_addr = addr;
        let mut remaining = src.len();
        while remaining > 0 {
            let page_idx = check_addr >> PAGE_SHIFT;
            let page_off = (check_addr & PAGE_MASK) as usize;
            let page = self.pages.get(&page_idx).ok_or(MemoryError::Unmapped)?;
            if !page.perms.contains(PagePerms::WRITE) {
                return Err(MemoryError::PermissionDenied);
            }
            let chunk = remaining.min(PAGE_SIZE - page_off);
            check_addr = check_addr.wrapping_add(chunk as u64);
            remaining -= chunk;
        }

        let mut cur_addr = addr;
        let mut cur_src = src;
        while !cur_src.is_empty() {
            let page_idx = cur_addr >> PAGE_SHIFT;
            let page_off = (cur_addr & PAGE_MASK) as usize;
            let page = self.pages.get_mut(&page_idx).unwrap();
            let chunk = cur_src.len().min(PAGE_SIZE - page_off);
            page.data[page_off..page_off + chunk].copy_from_slice(&cur_src[..chunk]);
            cur_addr = cur_addr.wrapping_add(chunk as u64);
            cur_src = &cur_src[chunk..];
        }
        Ok(())
    }

    /// Writes bytes bypassing write-protection (for kernel/loader initialization).
    pub fn write_kernel(&mut self, mut addr: u64, mut src: &[u8]) -> Result<(), MemoryError> {
        while !src.is_empty() {
            let page_idx = addr >> PAGE_SHIFT;
            let page_off = (addr & PAGE_MASK) as usize;
            let page = self.pages.get_mut(&page_idx).ok_or(MemoryError::Unmapped)?;
            let chunk = src.len().min(PAGE_SIZE - page_off);
            page.data[page_off..page_off + chunk].copy_from_slice(&src[..chunk]);
            addr = addr.wrapping_add(chunk as u64);
            src = &src[chunk..];
        }
        Ok(())
    }

    pub fn read_u32(&self, addr: u64) -> Result<u32, MemoryError> {
        let mut buf = [0u8; 4];
        self.read(addr, &mut buf)?;
        Ok(u32::from_le_bytes(buf))
    }

    pub fn write_u32(&mut self, addr: u64, val: u32) -> Result<(), MemoryError> {
        self.write(addr, &val.to_le_bytes())
    }

    pub fn read_u64(&self, addr: u64) -> Result<u64, MemoryError> {
        let mut buf = [0u8; 8];
        self.read(addr, &mut buf)?;
        Ok(u64::from_le_bytes(buf))
    }

    pub fn write_u64(&mut self, addr: u64, val: u64) -> Result<(), MemoryError> {
        self.write(addr, &val.to_le_bytes())
    }
}
