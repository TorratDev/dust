use super::{helpers, state::CpuState, Jit};
use crate::emu::Emu;
use cranelift_codegen::settings::{self, Configurable};
use cranelift_jit::{JITBuilder, JITModule};
use std::collections::HashMap;

pub type BlockFn = extern "C" fn(emu: *mut Emu<Jit>, state: *mut CpuState) -> u32;

pub const MAX_CACHED_BLOCKS: usize = 16_384;
pub const PAGE_SHIFT: u32 = 14; // 16 KiB, matching bus Ptrs::PAGE_SHIFT

#[derive(Clone, Copy)]
pub struct CompiledBlock {
    pub fn_ptr: BlockFn,
    pub start_addr: u32,
    pub end_addr: u32,
}

pub struct BlockCache {
    is_arm9: bool,
    module: Option<JITModule>,
    blocks: HashMap<u32, CompiledBlock>,
    page_blocks: HashMap<u32, Vec<u32>>,
    pub pages_to_reenable: Vec<u32>,
    pub needs_enable_all: bool,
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
            module: None,
            blocks: HashMap::new(),
            page_blocks: HashMap::new(),
            pages_to_reenable: Vec::new(),
            needs_enable_all: false,
        }
    }

    #[inline]
    pub fn pack_key(pc: u32, thumb: bool) -> u32 {
        (pc & !1) | (thumb as u32)
    }

    pub fn ensure_module(&mut self) -> &mut JITModule {
        if self.module.is_none() {
            let mut flag_builder = settings::builder();
            flag_builder.set("opt_level", "speed").unwrap();
            flag_builder.set("use_colocated_libcalls", "false").unwrap();
            flag_builder.set("is_pic", "false").unwrap();

            let isa_builder =
                cranelift_native::builder().expect("host architecture not supported by Cranelift");
            let isa = isa_builder
                .finish(settings::Flags::new(flag_builder))
                .expect("failed to build Cranelift ISA");

            let mut builder = JITBuilder::with_isa(isa, cranelift_module::default_libcall_names());
            helpers::register_symbols(&mut builder);
            self.module = Some(JITModule::new(builder));
        }
        self.module.as_mut().unwrap()
    }

    #[inline]
    pub fn get(&self, key: u32) -> Option<BlockFn> {
        self.blocks.get(&key).map(|b| b.fn_ptr)
    }

    pub fn insert(&mut self, key: u32, block: CompiledBlock) {
        self.blocks.insert(key, block);
        let start_page = block.start_addr >> PAGE_SHIFT;
        let end_page = block.end_addr.saturating_sub(1) >> PAGE_SHIFT;
        for page in start_page..=end_page {
            let entry = self.page_blocks.entry(page).or_default();
            if !entry.contains(&key) {
                entry.push(key);
            }
        }
    }

    pub fn should_flush(&self) -> bool {
        self.blocks.len() >= MAX_CACHED_BLOCKS
    }

    pub fn flush_all(&mut self) {
        self.blocks.clear();
        self.page_blocks.clear();
        self.pages_to_reenable.clear();
        self.module = None;
        self.needs_enable_all = true;
    }

    pub fn invalidate_word(&mut self, addr: u32) {
        let page = addr >> PAGE_SHIFT;
        let Some(keys) = self.page_blocks.get_mut(&page) else {
            return;
        };
        let word_start = addr & !3;
        let word_end = word_start.saturating_add(4);

        let mut i = 0;
        while i < keys.len() {
            let key = keys[i];
            let remove = if let Some(block) = self.blocks.get(&key) {
                block.start_addr < word_end && block.end_addr > word_start
            } else {
                true
            };
            if remove {
                self.blocks.remove(&key);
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

    pub fn invalidate_word_range(&mut self, (start, end): (u32, u32)) {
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
                    block.start_addr < end && block.end_addr > start
                } else {
                    true
                };
                if remove {
                    self.blocks.remove(&key);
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

    #[inline]
    pub fn is_arm9(&self) -> bool {
        self.is_arm9
    }
}
