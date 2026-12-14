use cranelift_codegen::ir::Signature;
use cranelift_codegen::settings::{self, Configurable};
use cranelift_codegen::Context;
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext};
use cranelift_jit::{JITBuilder, JITModule};
use cranelift_module::{FuncId, Linkage, Module};

/// Builder for configuring a reusable [`JitContext`] with custom host helper symbols.
pub struct JitContextBuilder {
    symbols: Vec<(String, *const u8)>,
    opt_level: &'static str,
}

impl Default for JitContextBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl JitContextBuilder {
    pub fn new() -> Self {
        JitContextBuilder {
            symbols: Vec::new(),
            opt_level: "speed",
        }
    }

    pub fn opt_level(mut self, level: &'static str) -> Self {
        self.opt_level = level;
        self
    }

    pub fn symbol(mut self, name: impl Into<String>, ptr: *const u8) -> Self {
        self.symbols.push((name.into(), ptr));
        self
    }

    pub fn build(self) -> Result<JitContext, String> {
        let mut flag_builder = settings::builder();
        flag_builder
            .set("opt_level", self.opt_level)
            .map_err(|e| format!("failed to set opt_level: {e}"))?;
        flag_builder
            .set("use_colocated_libcalls", "false")
            .map_err(|e| format!("failed to set use_colocated_libcalls: {e}"))?;
        flag_builder
            .set("is_pic", "false")
            .map_err(|e| format!("failed to set is_pic: {e}"))?;

        let isa_builder = cranelift_native::builder()
            .map_err(|e| format!("host architecture unsupported by Cranelift: {e}"))?;
        let isa = isa_builder
            .finish(settings::Flags::new(flag_builder))
            .map_err(|e| format!("failed to build Cranelift ISA: {e}"))?;

        let mut jit_builder = JITBuilder::with_isa(isa, cranelift_module::default_libcall_names());
        for (name, ptr) in self.symbols {
            jit_builder.symbol(name, ptr);
        }
        let module = JITModule::new(jit_builder);
        let ctx = module.make_context();

        Ok(JitContext {
            module,
            ctx,
            builder_ctx: FunctionBuilderContext::new(),
        })
    }
}

/// Reusable Cranelift `0.116` JIT compilation context.
pub struct JitContext {
    module: JITModule,
    ctx: Context,
    builder_ctx: FunctionBuilderContext,
}

impl JitContext {
    pub fn new() -> Result<Self, String> {
        JitContextBuilder::new().build()
    }

    #[inline]
    pub fn module(&self) -> &JITModule {
        &self.module
    }

    #[inline]
    pub fn module_mut(&mut self) -> &mut JITModule {
        &mut self.module
    }

    #[inline]
    pub fn pointer_type(&self) -> cranelift_codegen::ir::Type {
        self.module.target_config().pointer_type()
    }

    #[inline]
    pub fn default_call_conv(&self) -> cranelift_codegen::isa::CallConv {
        self.module.target_config().default_call_conv
    }

    pub fn make_signature(&self) -> Signature {
        self.module.make_signature()
    }

    pub fn declare_import(&mut self, name: &str, sig: &Signature) -> Result<FuncId, String> {
        self.module
            .declare_function(name, Linkage::Import, sig)
            .map_err(|e| format!("failed to declare import `{name}`: {e}"))
    }

    /// Compiles and finalizes a JIT function using the provided IR builder closure,
    /// returning a raw pointer to the emitted machine code.
    pub fn compile_function(
        &mut self,
        name: &str,
        sig: Signature,
        build: impl FnOnce(&mut FunctionBuilder, &mut JITModule) -> Result<(), String>,
    ) -> Result<*const u8, String> {
        let func_id = self
            .module
            .declare_function(name, Linkage::Local, &sig)
            .map_err(|e| format!("failed to declare function `{name}`: {e}"))?;

        self.module.clear_context(&mut self.ctx);
        self.ctx.func.signature = sig;

        {
            let mut builder = FunctionBuilder::new(&mut self.ctx.func, &mut self.builder_ctx);
            build(&mut builder, &mut self.module)?;
            builder.finalize();
        }

        self.module
            .define_function(func_id, &mut self.ctx)
            .map_err(|e| format!("failed to define function `{name}`: {e}"))?;
        self.module.clear_context(&mut self.ctx);
        self.module
            .finalize_definitions()
            .map_err(|e| format!("failed to finalize `{name}`: {e}"))?;

        Ok(self.module.get_finalized_function(func_id))
    }
}
