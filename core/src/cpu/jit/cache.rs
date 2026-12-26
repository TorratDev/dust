use super::{
    compiler::{declare_helpers, HelperIds},
    helpers,
    state::CpuState,
    Jit,
};
use crate::emu::Emu;
use ahash::AHashMap;
use cranelift_codegen::{
    settings::{self, Configurable},
    Context,
};
use cranelift_frontend::FunctionBuilderContext;
use cranelift_jit::{JITBuilder, JITModule};
use cranelift_module::Module;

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
    max_cached_blocks: usize,
    module: Option<JITModule>,
    helpers: Option<HelperIds>,
    ctx: Context,
    fb_ctx: FunctionBuilderContext,
    blocks: AHashMap<u32, CompiledBlock>,
    page_blocks: AHashMap<u32, Vec<u32>>,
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
            max_cached_blocks: MAX_CACHED_BLOCKS,
            module: None,
            helpers: None,
            ctx: Context::new(),
            fb_ctx: FunctionBuilderContext::new(),
            blocks: AHashMap::new(),
            page_blocks: AHashMap::new(),
            pages_to_reenable: Vec::new(),
            needs_enable_all: false,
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

        let isa_builder = cranelift_native::builder().map_err(|e| e.to_string())?;
        let isa = isa_builder
            .finish(settings::Flags::new(flag_builder))
            .map_err(|e| e.to_string())?;

        let mut builder = JITBuilder::with_isa(isa, cranelift_module::default_libcall_names());
        helpers::register_symbols(&mut builder);
        self.module = Some(JITModule::new(builder));
        self.helpers = None;
        Ok(())
    }

    pub fn ensure_module(&mut self) -> &mut JITModule {
        self.try_init().expect("failed to build Cranelift ISA");
        self.module.as_mut().unwrap()
    }

    pub(super) fn prepare_codegen(
        &mut self,
    ) -> (
        &mut JITModule,
        &HelperIds,
        &mut Context,
        &mut FunctionBuilderContext,
    ) {
        self.try_init().expect("failed to build Cranelift ISA");
        let module = self.module.as_mut().unwrap();
        let ptr_ty = module.target_config().pointer_type();
        let is_arm9 = self.is_arm9;
        let helpers = self
            .helpers
            .get_or_insert_with(|| declare_helpers(module, ptr_ty, is_arm9));
        (module, helpers, &mut self.ctx, &mut self.fb_ctx)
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
        self.blocks.len() >= self.max_cached_blocks
    }

    pub fn flush_all(&mut self) {
        self.blocks.clear();
        self.page_blocks.clear();
        self.pages_to_reenable.clear();
        self.ctx.clear();
        self.helpers = None;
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
