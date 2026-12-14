/// Opaque 32-bit Horizon kernel object handle.
pub type Handle = u32;

/// Pseudo-handle referring to the currently executing thread.
pub const CURRENT_THREAD_HANDLE: Handle = 0xFFFF_8000;
/// Pseudo-handle referring to the current process.
pub const CURRENT_PROCESS_HANDLE: Handle = 0xFFFF_8001;

#[inline]
pub const fn is_pseudo_handle(handle: Handle) -> bool {
    handle == CURRENT_THREAD_HANDLE || handle == CURRENT_PROCESS_HANDLE
}

const INDEX_BITS: u32 = 15;
const INDEX_MASK: u32 = (1 << INDEX_BITS) - 1;
const GEN_SHIFT: u32 = INDEX_BITS;
const GEN_MASK: u32 = 0x7FFF;

#[derive(Clone, Debug)]
struct Slot<T> {
    generation: u16,
    value: Option<T>,
}

/// Generational handle table for kernel objects.
///
/// Handle layout: `[30..15]: generation (non-zero 15-bit) | [14..0]: slot index`.
#[derive(Clone, Debug)]
pub struct HandleTable<T> {
    slots: Vec<Slot<T>>,
    free_indices: Vec<u16>,
    active_count: usize,
}

impl<T> Default for HandleTable<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> HandleTable<T> {
    pub fn new() -> Self {
        HandleTable {
            slots: Vec::new(),
            free_indices: Vec::new(),
            active_count: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.active_count
    }

    pub fn is_empty(&self) -> bool {
        self.active_count == 0
    }

    /// Inserts a kernel object and returns its newly allocated [`Handle`].
    pub fn insert(&mut self, value: T) -> Handle {
        self.active_count += 1;
        if let Some(idx) = self.free_indices.pop() {
            let slot = &mut self.slots[idx as usize];
            slot.value = Some(value);
            Self::encode(idx, slot.generation)
        } else {
            let idx = u16::try_from(self.slots.len()).expect("handle table capacity exceeded");
            assert!((idx as u32) <= INDEX_MASK, "handle table index overflow");
            let generation = 1u16;
            self.slots.push(Slot {
                generation,
                value: Some(value),
            });
            Self::encode(idx, generation)
        }
    }

    pub fn get(&self, handle: Handle) -> Option<&T> {
        let (idx, gen) = Self::decode(handle)?;
        let slot = self.slots.get(idx as usize)?;
        if slot.generation == gen {
            slot.value.as_ref()
        } else {
            None
        }
    }

    pub fn get_mut(&mut self, handle: Handle) -> Option<&mut T> {
        let (idx, gen) = Self::decode(handle)?;
        let slot = self.slots.get_mut(idx as usize)?;
        if slot.generation == gen {
            slot.value.as_mut()
        } else {
            None
        }
    }

    pub fn contains(&self, handle: Handle) -> bool {
        self.get(handle).is_some()
    }

    /// Closes a handle, returning the owned kernel object if valid.
    pub fn close(&mut self, handle: Handle) -> Option<T> {
        let (idx, gen) = Self::decode(handle)?;
        let slot = self.slots.get_mut(idx as usize)?;
        if slot.generation != gen {
            return None;
        }
        let value = slot.value.take()?;
        slot.generation = (slot.generation % (GEN_MASK as u16)) + 1;
        self.free_indices.push(idx);
        self.active_count -= 1;
        Some(value)
    }

    #[inline]
    fn encode(index: u16, generation: u16) -> Handle {
        ((generation as u32 & GEN_MASK) << GEN_SHIFT) | (index as u32 & INDEX_MASK)
    }

    #[inline]
    fn decode(handle: Handle) -> Option<(u16, u16)> {
        if handle == 0 || is_pseudo_handle(handle) || (handle & 0x8000_0000) != 0 {
            return None;
        }
        let index = (handle & INDEX_MASK) as u16;
        let generation = ((handle >> GEN_SHIFT) & GEN_MASK) as u16;
        if generation == 0 {
            return None;
        }
        Some((index, generation))
    }
}
