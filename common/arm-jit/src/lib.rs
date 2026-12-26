pub mod backend;
pub mod cache;
#[cfg(feature = "jit")]
pub mod context;
#[cfg(feature = "jit")]
pub mod fastmem;

pub use backend::{BackendKind, CpuBackend, CraneliftJitBackend, InterpreterBackend, StepOutcome};
pub use cache::{BlockCache, BlockKey, ChainTable, CompiledBlock, DEFAULT_MAX_BLOCKS, DEFAULT_PAGE_SHIFT};
#[cfg(feature = "jit")]
pub use context::{JitContext, JitContextBuilder};
#[cfg(feature = "jit")]
pub use fastmem::{FastmemArena, FastmemError, MemProtect, SoftMmu};

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "jit")]
    use cranelift_codegen::ir::{types, AbiParam, InstBuilder};
    #[cfg(feature = "jit")]
    use std::collections::HashMap;

    #[cfg(feature = "jit")]
    #[test]
    fn cranelift_context_compiles_and_executes_block() {
        let mut ctx = JitContext::new().expect("JIT context init");
        let mut sig = ctx.make_signature();
        sig.params.push(AbiParam::new(types::I32));
        sig.returns.push(AbiParam::new(types::I32));

        let code_ptr = ctx
            .compile_function("add_seven", sig, |builder, _module| {
                let entry = builder.create_block();
                builder.append_block_params_for_function_params(entry);
                builder.switch_to_block(entry);
                builder.seal_block(entry);
                let arg = builder.block_params(entry)[0];
                let seven = builder.ins().iconst(types::I32, 7);
                let sum = builder.ins().iadd(arg, seven);
                builder.ins().return_(&[sum]);
                Ok(())
            })
            .expect("compile_function");

        let func: extern "C" fn(i32) -> i32 = unsafe { std::mem::transmute(code_ptr) };
        assert_eq!(func(35), 42);
    }

    #[test]
    fn block_cache_invalidation_and_chaining() {
        let mut cache = BlockCache::new(12, 1024);
        let k1 = BlockKey::new(0x1000, 0);
        let k2 = BlockKey::new(0x1040, 0);
        let k3 = BlockKey::new(0x2000, 0);

        let slot1 = cache.alloc_chain_slot().unwrap();
        let slot2 = cache.alloc_chain_slot().unwrap();

        cache.insert(
            k1,
            CompiledBlock {
                code_ptr: 0x1111 as *const u8,
                start_addr: 0x1000,
                end_addr: 0x1020,
                chain_slot: Some(slot1),
            },
        );
        cache.insert(
            k2,
            CompiledBlock {
                code_ptr: 0x2222 as *const u8,
                start_addr: 0x1040,
                end_addr: 0x1060,
                chain_slot: Some(slot2),
            },
        );
        cache.insert(
            k3,
            CompiledBlock {
                code_ptr: 0x3333 as *const u8,
                start_addr: 0x2000,
                end_addr: 0x2020,
                chain_slot: None,
            },
        );

        assert!(cache.chain(slot1, k2));
        assert_eq!(cache.chain_table().get(slot1), 0x2222);

        // Write overlapping k1 unchains slot1 and removes k1, leaving k2 & k3 intact
        cache.invalidate_addr(0x1004, 4);
        assert!(cache.get(k1).is_none());
        assert_eq!(cache.chain_table().get(slot1), 0);
        assert!(cache.get(k2).is_some());
        assert!(cache.get(k3).is_some());

        // Invalidating page 0x1000..0x2000 removes k2 and queues page 1 for re-enable
        cache.invalidate_range(0x1040, 0x1050);
        assert!(cache.get(k2).is_none());
        assert!(cache.pages_to_reenable.contains(&1));
    }

    #[test]
    fn block_cache_l1_collision_overwrite_and_flush() {
        let mut cache = BlockCache::new(12, 1024);
        // Same L1 slot: (0x1000 >> 2) & 4095 == (0x5000 >> 2) & 4095
        let k1 = BlockKey::new(0x1000, 0);
        let k2 = BlockKey::new(0x5000, 0);
        let k1_thumb = BlockKey::new(0x1000, 1);

        cache.insert(
            k1,
            CompiledBlock {
                code_ptr: 0x1001 as *const u8,
                start_addr: 0x1000,
                end_addr: 0x1010,
                chain_slot: None,
            },
        );
        cache.insert(
            k2,
            CompiledBlock {
                code_ptr: 0x5001 as *const u8,
                start_addr: 0x5000,
                end_addr: 0x5010,
                chain_slot: None,
            },
        );
        // Flags must match exactly on L1 lookup
        assert!(cache.get(k1_thumb).is_none());
        assert_eq!(cache.get(k1).unwrap().code_ptr, 0x1001 as *const u8);
        assert_eq!(cache.get(k2).unwrap().code_ptr, 0x5001 as *const u8);

        // Overwriting k2 updates both L1 and the backing map
        cache.insert(
            k2,
            CompiledBlock {
                code_ptr: 0x5002 as *const u8,
                start_addr: 0x5000,
                end_addr: 0x5010,
                chain_slot: None,
            },
        );
        assert_eq!(cache.get(k2).unwrap().code_ptr, 0x5002 as *const u8);

        // Invalidating k1 keeps colliding k2 intact; flushing clears both L1 and map
        cache.invalidate_addr(0x1000, 4);
        assert!(cache.get(k1).is_none());
        assert_eq!(cache.get(k2).unwrap().code_ptr, 0x5002 as *const u8);

        cache.flush_all();
        assert!(cache.get(k2).is_none());
    }

    #[test]
    fn cpu_backend_trait_implementations() {
        let mut interp = InterpreterBackend::new(|budget| StepOutcome {
            cycles_executed: budget,
            halted: false,
        });
        assert_eq!(interp.kind(), BackendKind::Interpreter);
        assert_eq!(interp.run_cycles(100).cycles_executed, 100);

        let mut jit = CraneliftJitBackend::new(BlockCache::default(), |cache, budget| {
            let key = BlockKey::new(0x8000, 0);
            if cache.get(key).is_none() {
                cache.insert(
                    key,
                    CompiledBlock {
                        code_ptr: 0x4000 as *const u8,
                        start_addr: 0x8000,
                        end_addr: 0x8010,
                        chain_slot: None,
                    },
                );
            }
            StepOutcome {
                cycles_executed: budget,
                halted: false,
            }
        });
        assert_eq!(jit.kind(), BackendKind::CraneliftJit);
        jit.run_cycles(64);
        assert_eq!(jit.cache.len(), 1);
        jit.invalidate_range(0x8000, 0x8004);
        assert_eq!(jit.cache.len(), 0);
    }

    #[cfg(feature = "jit")]
    struct MockSoftMmu {
        mem: HashMap<u64, u64>,
    }

    #[cfg(feature = "jit")]
    impl SoftMmu for MockSoftMmu {
        fn read(&mut self, addr: u64, _size: usize) -> Result<u64, FastmemError> {
            self.mem.get(&addr).copied().ok_or(FastmemError::Unmapped(addr))
        }

        fn write(&mut self, addr: u64, _size: usize, value: u64) -> Result<(), FastmemError> {
            self.mem.insert(addr, value);
            Ok(())
        }
    }

    #[cfg(feature = "jit")]
    #[test]
    fn fastmem_read_write_fault_and_soft_mmu_fallback() {
        // Reserve 16 MiB arena
        let mut arena = FastmemArena::new(16 * 1024 * 1024).expect("FastmemArena::new");
        let mut soft = MockSoftMmu {
            mem: HashMap::new(),
        };

        // Map first 64 KiB as RW
        arena.map_range(0x0000, 0x10000, MemProtect::ReadWrite).unwrap();
        arena.write_with_fallback(0x1200, 4, 0xCAFE_BABE, &mut soft).unwrap();
        assert_eq!(
            arena.read_with_fallback(0x1200, 4, &mut soft).unwrap(),
            0xCAFE_BABE
        );

        // Unmapped address routes to SoftMmu fallback
        arena
            .write_with_fallback(0x0020_0000, 4, 0x1122_3344, &mut soft)
            .unwrap();
        assert_eq!(
            arena.read_with_fallback(0x0020_0000, 4, &mut soft).unwrap(),
            0x1122_3344
        );

        // Protect page as ReadOnly, then perform a direct fastmem write to trigger OS page fault handler
        arena.protect_range(0x1000, 0x1000, MemProtect::ReadOnly).unwrap();
        unsafe {
            arena.write_fast::<u32>(0x1200, 0xDEAD_C0DE).unwrap();
            assert_eq!(arena.read_fast::<u32>(0x1200).unwrap(), 0xDEAD_C0DE);
        }
        assert!(arena.fault_count() >= 1);
        assert_eq!(arena.last_fault_guest_addr(), 0x1200);
    }
}
