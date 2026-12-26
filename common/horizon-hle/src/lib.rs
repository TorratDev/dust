pub mod handle;
pub mod ipc;
pub mod memory;
pub mod scheduler;
pub mod sync;

pub use handle::{
    is_pseudo_handle, Handle, HandleTable, CURRENT_PROCESS_HANDLE, CURRENT_THREAD_HANDLE,
};
pub use ipc::{
    CmifInHeader, CmifOutHeader, CtrCommandHeader, CtrIpcBuffer, HashMapServiceRegistry,
    HipcHeader, NxIpcBuffer, ServiceHandler, ServiceRegistry, CMIF_IN_MAGIC, CMIF_OUT_MAGIC,
};
pub use memory::{MemoryError, MemoryRegionKind, PageInfo, PagePerms, VirtualMemory, PAGE_SIZE};
pub use scheduler::{Scheduler, Thread, ThreadId, ThreadState, WaitReason};
pub use sync::{Arbiter, Event, Mutex, ResetType, Semaphore, SyncError};

/// Horizon OS 32-bit `Result` code (`0` = success).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ResultCode(pub u32);

impl ResultCode {
    pub const OK: Self = ResultCode(0);
    pub const ERR_INVALID_HANDLE: Self = ResultCode(0xD8E0_07F7);
    pub const ERR_NOT_IMPLEMENTED: Self = ResultCode(0xD900_182F);
    pub const ERR_TIMEOUT: Self = ResultCode(0x0940_1BFE);

    #[inline]
    pub const fn is_ok(self) -> bool {
        self.0 == 0
    }

    #[inline]
    pub const fn is_err(self) -> bool {
        self.0 != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handle_table_lifecycle_and_pseudo_handles() {
        assert!(is_pseudo_handle(CURRENT_THREAD_HANDLE));
        assert!(is_pseudo_handle(CURRENT_PROCESS_HANDLE));
        assert!(!is_pseudo_handle(0));

        let mut table = HandleTable::new();
        let h1 = table.insert("obj_a");
        let h2 = table.insert("obj_b");
        assert_ne!(h1, h2);
        assert_eq!(table.len(), 2);
        assert_eq!(table.get(h1), Some(&"obj_a"));
        assert_eq!(table.close(h1), Some("obj_a"));
        assert_eq!(table.get(h1), None); // stale handle rejected after close

        let h3 = table.insert("obj_c");
        assert_ne!(h1, h3); // generation bumped
        assert_eq!(table.get(h3), Some(&"obj_c"));
        assert_eq!(table.get(h1), None);
    }

    #[test]
    fn scheduler_priority_events_and_mutex_wakeup() {
        let mut sched = Scheduler::new();
        let low = sched.spawn("low", 40, 0x1000, 0x2000, 0x3000);
        let high = sched.spawn("high", 10, 0x4000, 0x5000, 0x6000);

        assert_eq!(sched.schedule(), Some(high));

        let mut ev = Event::new(ResetType::OneShot);
        assert!(!sched.wait_event(&mut ev, None));
        assert_eq!(sched.thread(high).unwrap().state, ThreadState::Waiting(WaitReason::Event));

        assert_eq!(sched.schedule(), Some(low));

        let mut mtx = Mutex::new();
        assert!(sched.lock_mutex(&mut mtx, None));
        assert!(sched.lock_mutex(&mut mtx, None)); // recursive

        assert_eq!(sched.signal_event(&mut ev), 1);
        // High-priority thread preempts low-priority thread on next schedule()
        assert_eq!(sched.schedule(), Some(high));

        // High tries to lock mutex held by low -> blocks
        assert!(!sched.lock_mutex(&mut mtx, None));
        assert_eq!(sched.schedule(), Some(low));

        sched.unlock_mutex(&mut mtx).unwrap();
        assert_eq!(mtx.owner, Some(low)); // still 1 recursive lock left
        sched.unlock_mutex(&mut mtx).unwrap();
        assert_eq!(mtx.owner, Some(high)); // transferred to high
        assert_eq!(sched.schedule(), Some(high));
    }

    #[test]
    fn scheduler_timeout_and_arbiter() {
        let mut sched = Scheduler::new();
        let t1 = sched.spawn("t1", 20, 0, 0, 0);
        assert_eq!(sched.schedule(), Some(t1));

        let mut arb = Arbiter::new();
        sched.arbitrate_wait(&mut arb, 0x1000_0000, Some(50));
        assert_eq!(arb.waiter_count(0x1000_0000), 1);
        assert_eq!(sched.schedule(), None);

        let woken = sched.advance_time(50);
        assert_eq!(woken, vec![t1]);
        assert_eq!(sched.schedule(), Some(t1));
    }

    #[test]
    fn virtual_memory_rwx_and_cross_page() {
        let mut mem = VirtualMemory::new();
        mem.map(0x1000, PAGE_SIZE * 2, PagePerms::RW, MemoryRegionKind::Heap)
            .unwrap();
        assert_eq!(
            mem.map(0x2000, PAGE_SIZE, PagePerms::RW, MemoryRegionKind::Heap),
            Err(MemoryError::AlreadyMapped)
        );

        // Cross-page write & read at 0x1FFE..0x2002
        mem.write_u32(0x1FFE, 0xDEAD_BEEF).unwrap();
        assert_eq!(mem.read_u32(0x1FFE), Ok(0xDEAD_BEEF));

        let mut code = [0u8; 4];
        assert_eq!(mem.fetch_code(0x1FFE, &mut code), Err(MemoryError::PermissionDenied));

        mem.reprotect(0x1000, PAGE_SIZE * 2, PagePerms::RX).unwrap();
        mem.fetch_code(0x1FFE, &mut code).unwrap();
        assert_eq!(u32::from_le_bytes(code), 0xDEAD_BEEF);
        assert_eq!(
            mem.write_u32(0x1FFE, 0x1234_5678),
            Err(MemoryError::PermissionDenied)
        );

        // Single-page fast paths and sorted mapped_pages() output
        mem.map(0x4000, PAGE_SIZE, PagePerms::RW, MemoryRegionKind::Code)
            .unwrap();
        mem.write_u32(0x4004, 0xAABB_CCDD).unwrap();
        assert_eq!(mem.read_u32(0x4004), Ok(0xAABB_CCDD));
        assert_eq!(mem.write(0x4004, &[]), Ok(()));
        assert_eq!(mem.read(0x4004, &mut []), Ok(()));
        let pages = mem.mapped_pages();
        assert_eq!(pages.len(), 3);
        assert_eq!(
            pages.iter().map(|&(base, _, _)| base).collect::<Vec<_>>(),
            vec![0x1000, 0x2000, 0x4000]
        );
        assert_eq!(pages[0].1.perms, PagePerms::RX);
        assert_eq!(pages[2].1.kind, MemoryRegionKind::Code);
        assert_eq!(&pages[2].2[4..8], &0xAABB_CCDDu32.to_le_bytes());
    }

    #[test]
    fn ipc_buffers_and_service_registry_round_trip() {
        struct EchoService;
        impl ServiceHandler for EchoService {
            fn service_name(&self) -> &str {
                "echo:"
            }
            fn handle_ctr(&mut self, buf: &mut CtrIpcBuffer) -> ResultCode {
                let cmd = buf.header().command_id();
                let arg = buf.read_normal_params().first().copied().unwrap_or(0);
                buf.write_reply(cmd, ResultCode::OK, &[arg.wrapping_add(1)], &[]);
                ResultCode::OK
            }
            fn handle_nx(&mut self, buf: &mut NxIpcBuffer) -> ResultCode {
                let (hdr, payload) = buf.read_cmif_request().unwrap();
                let mut reply_payload = [0u8; 4];
                let val = u32::from_le_bytes(payload[0..4].try_into().unwrap());
                reply_payload.copy_from_slice(&(val + hdr.command_id).to_le_bytes());
                buf.write_cmif_response(ResultCode::OK, &reply_payload);
                ResultCode::OK
            }
        }

        let mut reg = HashMapServiceRegistry::new();
        reg.register(Box::new(EchoService));
        assert!(reg.has_service("echo:"));

        let mut ctr_buf = CtrIpcBuffer::new();
        ctr_buf.write_request(0x0005, &[41], &[]);
        let res = reg.get_mut("echo:").unwrap().handle_ctr(&mut ctr_buf);
        assert!(res.is_ok());
        assert_eq!(ctr_buf.result_code(), ResultCode::OK);
        assert_eq!(ctr_buf.words[2], 42);

        let mut nx_buf = NxIpcBuffer::new();
        nx_buf.write_cmif_request(10, &32u32.to_le_bytes());
        let res_nx = reg.get_mut("echo:").unwrap().handle_nx(&mut nx_buf);
        assert!(res_nx.is_ok());
        let (out_hdr, out_payload) = nx_buf.read_cmif_response().unwrap();
        assert_eq!(out_hdr.result, ResultCode::OK);
        assert_eq!(u32::from_le_bytes(out_payload[0..4].try_into().unwrap()), 42);
    }
}
