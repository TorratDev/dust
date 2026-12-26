use ahash::AHashMap;
use std::sync::atomic::{AtomicUsize, Ordering};

pub const DEFAULT_PAGE_SHIFT: u32 = 12; // 4 KiB
pub const DEFAULT_MAX_BLOCKS: usize = 16_384;
const L1_CACHE_SIZE: usize = 4096;
const L1_CACHE_MASK: usize = L1_CACHE_SIZE - 1;

/// Cache key identifying a compiled basic block by guest PC and architectural mode flags
/// (e.g., Thumb/ARM32/AArch64/EL state).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BlockKey {
    pub pc: u64,
    pub flags: u32,
}

impl BlockKey {
    #[inline]
    pub const fn new(pc: u64, flags: u32) -> Self {
        BlockKey { pc, flags }
    }
}

/// Metadata for a compiled basic block stored in [`BlockCache`].
#[derive(Clone, Copy, Debug)]
pub struct CompiledBlock {
    pub code_ptr: *const u8,
    pub start_addr: u64,
    pub end_addr: u64,
    pub chain_slot: Option<usize>,
}

// SAFETY: Compiled JIT code pointers are immutable after finalization and only invoked on the CPU thread.
unsafe impl Send for CompiledBlock {}
unsafe impl Sync for CompiledBlock {}

/// Direct block-chaining jump table.
///
/// Each slot holds either `0` (unchained, falls back to dispatcher) or the raw address of a
/// target block's entry point. Invalidating a block zeroes its slot atomically so chained
/// callers immediately fall back to the dispatcher.
pub struct ChainTable {
    slots: Vec<AtomicUsize>,
}

impl ChainTable {
    pub fn new(capacity: usize) -> Self {
        let mut slots = Vec::with_capacity(capacity);
        for _ in 0..capacity {
            slots.push(AtomicUsize::new(0));
        }
        ChainTable { slots }
    }

    #[inline]
    pub fn capacity(&self) -> usize {
        self.slots.len()
    }

    #[inline]
    pub fn slot_ptr(&self, slot: usize) -> *const AtomicUsize {
        &self.slots[slot] as *const AtomicUsize
    }

    #[inline]
    pub fn set(&self, slot: usize, target: *const u8) {
        if let Some(cell) = self.slots.get(slot) {
            cell.store(target as usize, Ordering::Release);
        }
    }

    #[inline]
    pub fn get(&self, slot: usize) -> usize {
        self.slots
            .get(slot)
            .map_or(0, |c| c.load(Ordering::Acquire))
    }

    #[inline]
    pub fn clear(&self, slot: usize) {
        if let Some(cell) = self.slots.get(slot) {
            cell.store(0, Ordering::Release);
        }
    }

    pub fn clear_all(&self) {
        for cell in &self.slots {
            cell.store(0, Ordering::Release);
        }
    }
}

/// Page-indexed basic block cache with write invalidation and direct block chaining.
pub struct BlockCache {
    page_shift: u32,
    max_blocks: usize,
    blocks: AHashMap<BlockKey, CompiledBlock>,
    page_blocks: AHashMap<u64, Vec<BlockKey>>,
    l1: Box<[Option<(BlockKey, CompiledBlock)>; L1_CACHE_SIZE]>,
    chain_table: ChainTable,
    next_chain_slot: usize,
    pub pages_to_reenable: Vec<u64>,
    pub needs_enable_all: bool,
}

impl Default for BlockCache {
    fn default() -> Self {
        Self::new(DEFAULT_PAGE_SHIFT, DEFAULT_MAX_BLOCKS)
    }
}

impl BlockCache {
    pub fn new(page_shift: u32, max_blocks: usize) -> Self {
        let l1: Box<[Option<(BlockKey, CompiledBlock)>; L1_CACHE_SIZE]> =
            vec![None::<(BlockKey, CompiledBlock)>; L1_CACHE_SIZE]
                .into_boxed_slice()
                .try_into()
                .unwrap_or_else(|_| unreachable!());
        BlockCache {
            page_shift,
            max_blocks,
            blocks: AHashMap::new(),
            page_blocks: AHashMap::new(),
            l1,
            chain_table: ChainTable::new(max_blocks),
            next_chain_slot: 0,
            pages_to_reenable: Vec::new(),
            needs_enable_all: false,
        }
    }

    #[inline]
    const fn l1_index(key: BlockKey) -> usize {
        ((key.pc >> 2) as usize) & L1_CACHE_MASK
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.blocks.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }

    #[inline]
    pub fn should_flush(&self) -> bool {
        self.blocks.len() >= self.max_blocks
    }

    #[inline]
    pub fn chain_table(&self) -> &ChainTable {
        &self.chain_table
    }

    /// Allocates a chain slot for a block exit.
    pub fn alloc_chain_slot(&mut self) -> Option<usize> {
        if self.next_chain_slot < self.chain_table.capacity() {
            let slot = self.next_chain_slot;
            self.next_chain_slot += 1;
            Some(slot)
        } else {
            None
        }
    }

    #[inline]
    pub fn get(&self, key: BlockKey) -> Option<&CompiledBlock> {
        let idx = Self::l1_index(key);
        if let Some((k, block)) = self.l1[idx].as_ref() {
            if *k == key {
                return Some(block);
            }
        }
        self.blocks.get(&key)
    }

    pub fn insert(&mut self, key: BlockKey, block: CompiledBlock) {
        if let Some(prev) = self.blocks.insert(key, block) {
            if let Some(slot) = prev.chain_slot {
                self.chain_table.clear(slot);
            }
        }
        self.l1[Self::l1_index(key)] = Some((key, block));
        let start_page = block.start_addr >> self.page_shift;
        let end_page = block.end_addr.saturating_sub(1) >> self.page_shift;
        for page in start_page..=end_page {
            let entry = self.page_blocks.entry(page).or_default();
            if !entry.contains(&key) {
                entry.push(key);
            }
        }
    }

    /// Links a caller's chain slot to a target block already in the cache.
    pub fn chain(&self, from_slot: usize, target_key: BlockKey) -> bool {
        if let Some(target) = self.get(target_key) {
            self.chain_table.set(from_slot, target.code_ptr);
            true
        } else {
            false
        }
    }

    /// Invalidates all blocks overlapping `[addr, addr + size)`.
    pub fn invalidate_addr(&mut self, addr: u64, size: u64) {
        if size == 0 {
            return;
        }
        self.invalidate_range(addr, addr.saturating_add(size));
    }

    /// Invalidates all blocks overlapping `[start, end)`.
    pub fn invalidate_range(&mut self, start: u64, end: u64) {
        if start >= end {
            return;
        }
        let start_page = start >> self.page_shift;
        let end_page = (end - 1) >> self.page_shift;
        for page in start_page..=end_page {
            let Some(keys) = self.page_blocks.get_mut(&page) else {
                continue;
            };
            let mut i = 0;
            while i < keys.len() {
                let key = keys[i];
                let remove = if let Some(block) = self.blocks.get(&key) {
                    block.start_addr < end && block.end_addr > start
                } else {
                    true
                };
                if remove {
                    let idx = Self::l1_index(key);
                    if matches!(self.l1[idx], Some((k, _)) if k == key) {
                        self.l1[idx] = None;
                    }
                    if let Some(removed) = self.blocks.remove(&key) {
                        if let Some(slot) = removed.chain_slot {
                            self.chain_table.clear(slot);
                        }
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

    pub fn flush_all(&mut self) {
        self.blocks.clear();
        self.page_blocks.clear();
        self.l1.fill(None);
        self.pages_to_reenable.clear();
        self.chain_table.clear_all();
        self.next_chain_slot = 0;
        self.needs_enable_all = true;
    }
}
