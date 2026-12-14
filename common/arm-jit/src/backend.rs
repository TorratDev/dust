use crate::cache::BlockCache;

/// CPU execution backend kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BackendKind {
    Interpreter,
    CraneliftJit,
    Native,
}

/// Outcome of executing a cycle budget on a CPU backend.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StepOutcome {
    pub cycles_executed: u64,
    pub halted: bool,
}

/// Pluggable CPU execution backend interface shared by `dust-3ds` and `dust-switch`.
pub trait CpuBackend {
    fn kind(&self) -> BackendKind;
    fn run_cycles(&mut self, budget: u64) -> StepOutcome;
    fn invalidate_range(&mut self, start_addr: u64, end_addr: u64);
    fn flush_cache(&mut self);
}

/// Reference interpreter backend wrapper.
pub struct InterpreterBackend<F> {
    step_fn: F,
}

impl<F> InterpreterBackend<F>
where
    F: FnMut(u64) -> StepOutcome,
{
    pub fn new(step_fn: F) -> Self {
        InterpreterBackend { step_fn }
    }
}

impl<F> CpuBackend for InterpreterBackend<F>
where
    F: FnMut(u64) -> StepOutcome,
{
    fn kind(&self) -> BackendKind {
        BackendKind::Interpreter
    }

    fn run_cycles(&mut self, budget: u64) -> StepOutcome {
        (self.step_fn)(budget)
    }

    fn invalidate_range(&mut self, _start_addr: u64, _end_addr: u64) {}

    fn flush_cache(&mut self) {}
}

/// Cranelift JIT backend pairing a [`BlockCache`] with a guest dispatch closure.
pub struct CraneliftJitBackend<F> {
    pub cache: BlockCache,
    dispatch_fn: F,
}

impl<F> CraneliftJitBackend<F>
where
    F: FnMut(&mut BlockCache, u64) -> StepOutcome,
{
    pub fn new(cache: BlockCache, dispatch_fn: F) -> Self {
        CraneliftJitBackend { cache, dispatch_fn }
    }
}

impl<F> CpuBackend for CraneliftJitBackend<F>
where
    F: FnMut(&mut BlockCache, u64) -> StepOutcome,
{
    fn kind(&self) -> BackendKind {
        BackendKind::CraneliftJit
    }

    fn run_cycles(&mut self, budget: u64) -> StepOutcome {
        (self.dispatch_fn)(&mut self.cache, budget)
    }

    fn invalidate_range(&mut self, start_addr: u64, end_addr: u64) {
        self.cache.invalidate_range(start_addr, end_addr);
    }

    fn flush_cache(&mut self) {
        self.cache.flush_all();
    }
}
