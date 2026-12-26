//! Horizon 3DS HLE kernel, memory map, handle table, cooperative scheduler, and SVC dispatcher.

use crate::audio::{DspBackend, HleDsp};
use crate::cpu::state::Arm11State;
use crate::hle::fs::FsState;
use crate::hle::services::apt::AptService;
use crate::hle::services::cfg::CfgService;
use crate::hle::services::dsp::DspService;
use crate::hle::services::fs_user::FsUserService;
use crate::hle::services::gsp::{GspService, GSP_SHARED_MEM_ADDR};
use crate::hle::services::hid::{HidService, HID_SHARED_MEM_ADDR};
use crate::hle::services::srv::SrvService;
use crate::hle::services::stubs::{handle_stub_service, is_stub_service};
use crate::loader::RomFs;
use horizon_hle::{
    Arbiter, CtrIpcBuffer, Event, HandleTable, MemoryRegionKind, Mutex, PagePerms, ResetType,
    ResultCode, Scheduler, Semaphore, ThreadId, VirtualMemory, WaitReason, CURRENT_PROCESS_HANDLE,
    CURRENT_THREAD_HANDLE, PAGE_SIZE,
};
use std::collections::HashMap;
use std::path::PathBuf;

pub const STACK_BASE: u32 = 0x0FFF_0000;
pub const STACK_SIZE: usize = 0x1_0000;
pub const MAIN_SP: u32 = 0x0FFF_FFE0;
pub const VRAM_BASE: u32 = 0x1F00_0000;
pub const VRAM_SIZE: usize = 0x0060_0000; // 6 MiB
pub const CONFIG_PAGE_ADDR: u32 = 0x1FF8_0000;
pub const TLS_BASE_ADDR: u32 = 0x1FF8_2000;
pub const TLS_AREA_SIZE: usize = 0x4000;

#[derive(Debug)]
pub enum KernelObject {
    Thread(ThreadId),
    Event(Event),
    Mutex(Mutex),
    Semaphore(Semaphore),
    Arbiter(Arbiter),
    SharedMemory { addr: u32, size: u32 },
    Port(String),
    ServiceSession(String),
    FsFile(u32),
    FsDir(u32),
}

pub struct Kernel {
    pub mem: VirtualMemory,
    pub handles: HandleTable<KernelObject>,
    pub scheduler: Scheduler,
    pub current_thread: ThreadId,
    pub thread_contexts: HashMap<ThreadId, Arm11State>,
    pub fs: FsState,
    pub dsp: Box<dyn DspBackend>,
    pub gsp: GspService,
    pub hid: HidService,
    pub apt: AptService,
    pub dsp_svc: DspService,
    pub srv_notif_event: u32,
    pub exited: bool,
    pub debug_output: Vec<String>,
    next_heap_addr: u32,
    next_linear_addr: u32,
    next_shared_addr: u32,
    next_tls_slot: u32,
}

impl Kernel {
    pub fn new(title_id: u64, romfs: Option<RomFs>, save_root: Option<PathBuf>) -> Result<Self, String> {
        let mut mem = VirtualMemory::new();
        Self::map_system_regions(&mut mem)?;
        Ok(Self::with_memory(mem, title_id, romfs, save_root))
    }

    /// Maps the fixed Horizon 3DS system memory regions (stack, shared mem, VRAM, config, TLS).
    pub fn map_system_regions(mem: &mut VirtualMemory) -> Result<(), String> {
        mem.map(STACK_BASE as u64, STACK_SIZE, PagePerms::RW, MemoryRegionKind::Stack)
            .map_err(|e| format!("map stack: {e:?}"))?;
        mem.map(
            HID_SHARED_MEM_ADDR as u64,
            PAGE_SIZE,
            PagePerms::RW,
            MemoryRegionKind::Shared,
        )
        .map_err(|e| format!("map hid sharedmem: {e:?}"))?;
        mem.map(
            GSP_SHARED_MEM_ADDR as u64,
            PAGE_SIZE,
            PagePerms::RW,
            MemoryRegionKind::Shared,
        )
        .map_err(|e| format!("map gsp sharedmem: {e:?}"))?;
        mem.map(VRAM_BASE as u64, VRAM_SIZE, PagePerms::RW, MemoryRegionKind::Io)
            .map_err(|e| format!("map vram: {e:?}"))?;
        mem.map(
            CONFIG_PAGE_ADDR as u64,
            PAGE_SIZE,
            PagePerms::READ,
            MemoryRegionKind::Shared,
        )
        .map_err(|e| format!("map config page: {e:?}"))?;
        mem.map(
            TLS_BASE_ADDR as u64,
            TLS_AREA_SIZE,
            PagePerms::RW,
            MemoryRegionKind::IpcTls,
        )
        .map_err(|e| format!("map tls: {e:?}"))?;
        Ok(())
    }

    /// Constructs a `Kernel` using an already-populated `VirtualMemory`.
    pub fn with_memory(
        mem: VirtualMemory,
        title_id: u64,
        romfs: Option<RomFs>,
        save_root: Option<PathBuf>,
    ) -> Self {
        let mut handles = HandleTable::new();
        let mut scheduler = Scheduler::new();
        let main_tid = scheduler.spawn("main", 0x30, 0, MAIN_SP as u64, TLS_BASE_ADDR as u64);
        let _main_thread_handle = handles.insert(KernelObject::Thread(main_tid));

        let hid_shm = handles.insert(KernelObject::SharedMemory {
            addr: HID_SHARED_MEM_ADDR,
            size: PAGE_SIZE as u32,
        });
        let hid_events = [
            handles.insert(KernelObject::Event(Event::new(ResetType::OneShot))),
            handles.insert(KernelObject::Event(Event::new(ResetType::OneShot))),
            handles.insert(KernelObject::Event(Event::new(ResetType::OneShot))),
            handles.insert(KernelObject::Event(Event::new(ResetType::OneShot))),
            handles.insert(KernelObject::Event(Event::new(ResetType::OneShot))),
        ];
        let gsp_shm = handles.insert(KernelObject::SharedMemory {
            addr: GSP_SHARED_MEM_ADDR,
            size: PAGE_SIZE as u32,
        });
        let apt_lock = handles.insert(KernelObject::Mutex(Mutex::new()));
        let apt_notif = handles.insert(KernelObject::Event(Event::new(ResetType::OneShot)));
        let apt_resume = handles.insert(KernelObject::Event(Event::new(ResetType::OneShot)));
        let dsp_sem = handles.insert(KernelObject::Semaphore(Semaphore::new(1, 1)));
        let srv_notif = handles.insert(KernelObject::Event(Event::new(ResetType::OneShot)));

        Kernel {
            mem,
            handles,
            scheduler,
            current_thread: main_tid,
            thread_contexts: HashMap::new(),
            fs: FsState::new(title_id, romfs, save_root),
            dsp: Box::new(HleDsp::new()),
            gsp: GspService::new(gsp_shm),
            hid: HidService::new(hid_shm, hid_events),
            apt: AptService::new(apt_lock, apt_notif, apt_resume),
            dsp_svc: DspService::new(dsp_sem),
            srv_notif_event: srv_notif,
            exited: false,
            debug_output: Vec::new(),
            next_heap_addr: 0x0800_0000,
            next_linear_addr: 0x1400_0000,
            next_shared_addr: 0x1010_0000,
            next_tls_slot: 1,
        }
    }

    pub fn signal_vblank(&mut self) {
        if let Some(ev_handle) = self.gsp.irq_event_handle {
            if let Some(KernelObject::Event(ev)) = self.handles.get_mut(ev_handle) {
                self.scheduler.signal_event(ev);
            }
        }
        // Also signal HID pad event so games waiting on HID don't stall
        if let Some(KernelObject::Event(ev)) = self.handles.get_mut(self.hid.event_handles[0]) {
            self.scheduler.signal_event(ev);
        }
    }

    /// Dispatches a pending `SVC #imm` from `cpu`.
    /// Returns `true` if the SVC modified guest memory mappings (requiring JIT invalidation).
    pub fn handle_svc(&mut self, cpu: &mut Arm11State) -> bool {
        let svc_id = cpu.pending_svc;
        cpu.has_pending_svc = 0;
        let mut mem_dirty = false;

        match svc_id {
            // ControlMemory
            0x01 => {
                let op = cpu.r[0];
                let addr0 = cpu.r[1];
                let _addr1 = cpu.r[2];
                let size = (cpu.r[3] as usize + PAGE_SIZE - 1) & !(PAGE_SIZE - 1);
                let _perms = cpu.r[4];
                let memop = op & 0xF;
                let is_linear = (op & 0x10000) != 0;

                if memop == 1 || memop == 3 {
                    // COMMIT / ALLOC
                    let target = if addr0 != 0 {
                        addr0
                    } else if is_linear {
                        let a = self.next_linear_addr;
                        self.next_linear_addr = a.wrapping_add(size as u32);
                        a
                    } else {
                        let a = self.next_heap_addr;
                        self.next_heap_addr = a.wrapping_add(size as u32);
                        a
                    };
                    if size > 0 {
                        let kind = if is_linear {
                            MemoryRegionKind::Linear
                        } else {
                            MemoryRegionKind::Heap
                        };
                        if self.mem.map(target as u64, size, PagePerms::RW, kind).is_ok() {
                            mem_dirty = true;
                        }
                    }
                    cpu.r[0] = ResultCode::OK.0;
                    cpu.r[1] = target;
                } else if memop == 0 {
                    // FREE
                    if addr0 != 0 && size > 0 && self.mem.unmap(addr0 as u64, size).is_ok() {
                        mem_dirty = true;
                    }
                    cpu.r[0] = ResultCode::OK.0;
                    cpu.r[1] = addr0;
                } else {
                    cpu.r[0] = ResultCode::OK.0;
                    cpu.r[1] = addr0;
                }
            }
            // QueryMemory
            0x02 => {
                let addr = cpu.r[2];
                if let Some(info) = self.mem.query(addr as u64) {
                    cpu.r[0] = ResultCode::OK.0;
                    cpu.r[1] = addr & !(PAGE_SIZE as u32 - 1);
                    cpu.r[2] = PAGE_SIZE as u32;
                    cpu.r[3] = info.perms.bits() as u32;
                    cpu.r[4] = 3; // Private / Mapped
                } else {
                    cpu.r[0] = ResultCode::OK.0;
                    cpu.r[1] = addr & !(PAGE_SIZE as u32 - 1);
                    cpu.r[2] = PAGE_SIZE as u32;
                    cpu.r[3] = 0;
                    cpu.r[4] = 0; // Free
                }
            }
            // ExitProcess
            0x03 => {
                self.exited = true;
                cpu.halted = 1;
            }
            // CreateThread
            0x08 => {
                let entry = cpu.r[0];
                let arg = cpu.r[1];
                let stack_top = cpu.r[2];
                let prio = cpu.r[3] as u8;
                let tls = TLS_BASE_ADDR + self.next_tls_slot * 0x200;
                self.next_tls_slot = (self.next_tls_slot + 1) % 32;
                let tid = self
                    .scheduler
                    .spawn("worker", prio, entry as u64, stack_top as u64, tls as u64);
                let mut child = Arm11State::new();
                child.r[0] = arg;
                child.r[13] = stack_top;
                child.r[15] = entry & !1;
                child.set_thumb((entry & 1) != 0);
                child.tls_base = tls;
                self.thread_contexts.insert(tid, child);
                let handle = self.handles.insert(KernelObject::Thread(tid));
                cpu.r[0] = ResultCode::OK.0;
                cpu.r[1] = handle;
            }
            // ExitThread
            0x09 => {
                self.scheduler.exit_current();
                self.reschedule(cpu);
            }
            // SleepThread
            0x0A => {
                let ns = (cpu.r[0] as u64) | ((cpu.r[1] as u64) << 32);
                if ns == 0 {
                    self.scheduler.yield_current();
                } else {
                    self.scheduler.block_current(WaitReason::Sleep, Some(ns));
                }
                cpu.r[0] = ResultCode::OK.0;
                self.reschedule(cpu);
            }
            // GetThreadPriority
            0x0B => {
                let prio = self
                    .scheduler
                    .thread(self.current_thread)
                    .map_or(0x30, |t| t.priority as u32);
                cpu.r[0] = ResultCode::OK.0;
                cpu.r[1] = prio;
            }
            // SetThreadPriority
            0x0C => {
                cpu.r[0] = ResultCode::OK.0;
            }
            // CreateMutex
            0x13 => {
                let initial_locked = cpu.r[1] != 0;
                let mut mtx = Mutex::new();
                if initial_locked {
                    mtx.owner = Some(self.current_thread);
                    mtx.lock_count = 1;
                }
                let h = self.handles.insert(KernelObject::Mutex(mtx));
                cpu.r[0] = ResultCode::OK.0;
                cpu.r[1] = h;
            }
            // ReleaseMutex
            0x14 => {
                let h = cpu.r[0];
                if let Some(KernelObject::Mutex(mtx)) = self.handles.get_mut(h) {
                    let _ = self.scheduler.unlock_mutex(mtx);
                    cpu.r[0] = ResultCode::OK.0;
                } else {
                    cpu.r[0] = ResultCode::ERR_INVALID_HANDLE.0;
                }
            }
            // CreateSemaphore
            0x15 => {
                let init = cpu.r[1] as i32;
                let max = cpu.r[2] as i32;
                let h = self
                    .handles
                    .insert(KernelObject::Semaphore(Semaphore::new(init, max)));
                cpu.r[0] = ResultCode::OK.0;
                cpu.r[1] = h;
            }
            // ReleaseSemaphore
            0x16 => {
                let h = cpu.r[1];
                let count = cpu.r[2] as i32;
                if let Some(KernelObject::Semaphore(sem)) = self.handles.get_mut(h) {
                    let prev = sem.count;
                    let _ = self.scheduler.release_semaphore(sem, count);
                    cpu.r[0] = ResultCode::OK.0;
                    cpu.r[1] = prev as u32;
                } else {
                    cpu.r[0] = ResultCode::ERR_INVALID_HANDLE.0;
                }
            }
            // CreateEvent
            0x17 => {
                let reset = if cpu.r[1] == 1 {
                    ResetType::Sticky
                } else {
                    ResetType::OneShot
                };
                let h = self.handles.insert(KernelObject::Event(Event::new(reset)));
                cpu.r[0] = ResultCode::OK.0;
                cpu.r[1] = h;
            }
            // SignalEvent
            0x18 => {
                let h = cpu.r[0];
                if let Some(KernelObject::Event(ev)) = self.handles.get_mut(h) {
                    self.scheduler.signal_event(ev);
                    cpu.r[0] = ResultCode::OK.0;
                } else {
                    cpu.r[0] = ResultCode::ERR_INVALID_HANDLE.0;
                }
            }
            // ClearEvent
            0x19 => {
                let h = cpu.r[0];
                if let Some(KernelObject::Event(ev)) = self.handles.get_mut(h) {
                    ev.clear();
                    cpu.r[0] = ResultCode::OK.0;
                } else {
                    cpu.r[0] = ResultCode::ERR_INVALID_HANDLE.0;
                }
            }
            // CreateMemoryBlock
            0x1D => {
                let addr = cpu.r[1];
                let size = (cpu.r[2] as usize + PAGE_SIZE - 1) & !(PAGE_SIZE - 1);
                let target = if addr != 0 {
                    addr
                } else {
                    let a = self.next_shared_addr;
                    self.next_shared_addr = a.wrapping_add(size as u32);
                    a
                };
                if size > 0
                    && self.mem.query(target as u64).is_none()
                    && self
                        .mem
                        .map(target as u64, size, PagePerms::RW, MemoryRegionKind::Shared)
                        .is_ok()
                {
                    mem_dirty = true;
                }
                let h = self.handles.insert(KernelObject::SharedMemory {
                    addr: target,
                    size: size as u32,
                });
                cpu.r[0] = ResultCode::OK.0;
                cpu.r[1] = h;
            }
            // MapMemoryBlock
            0x1E => {
                let h = cpu.r[0];
                let addr = cpu.r[1];
                if let Some(KernelObject::SharedMemory { size, .. }) = self.handles.get(h) {
                    let sz = *size as usize;
                    if addr != 0
                        && sz > 0
                        && self.mem.query(addr as u64).is_none()
                        && self
                            .mem
                            .map(addr as u64, sz, PagePerms::RW, MemoryRegionKind::Shared)
                            .is_ok()
                    {
                        mem_dirty = true;
                    }
                    cpu.r[0] = ResultCode::OK.0;
                } else {
                    cpu.r[0] = ResultCode::ERR_INVALID_HANDLE.0;
                }
            }
            // UnmapMemoryBlock
            0x1F => {
                cpu.r[0] = ResultCode::OK.0;
            }
            // CreateAddressArbiter
            0x21 => {
                let h = self
                    .handles
                    .insert(KernelObject::Arbiter(Arbiter::new()));
                cpu.r[0] = ResultCode::OK.0;
                cpu.r[1] = h;
            }
            // ArbitrateAddress
            0x22 => {
                let h = cpu.r[0];
                let addr = cpu.r[1] as u64;
                let op = cpu.r[2];
                let val = cpu.r[3] as i32;
                let ns = (cpu.r[4] as u64) | ((cpu.r[5] as u64) << 32);
                if let Some(KernelObject::Arbiter(arb)) = self.handles.get_mut(h) {
                    match op {
                        0 => {
                            self.scheduler.arbitrate_signal(
                                arb,
                                addr,
                                if val > 0 { Some(val as usize) } else { None },
                            );
                        }
                        1 => {
                            self.scheduler.arbitrate_wait(arb, addr, Some(ns));
                            self.reschedule(cpu);
                        }
                        _ => {}
                    }
                    cpu.r[0] = ResultCode::OK.0;
                } else {
                    cpu.r[0] = ResultCode::ERR_INVALID_HANDLE.0;
                }
            }
            // CloseHandle
            0x23 => {
                let h = cpu.r[0];
                if let Some(obj) = self.handles.close(h) {
                    match obj {
                        KernelObject::FsFile(fid) => self.fs.close_file(fid),
                        KernelObject::FsDir(did) => self.fs.close_dir(did),
                        _ => {}
                    }
                }
                cpu.r[0] = ResultCode::OK.0;
            }
            // WaitSynchronization1
            0x24 => {
                let h = cpu.r[0];
                let _timeout_lo = cpu.r[2];
                let _timeout_hi = cpu.r[3];
                match self.handles.get_mut(h) {
                    Some(KernelObject::Event(ev)) => {
                        if !ev.signaled {
                            // Auto-satisfy in single-process HLE so homebrew doesn't deadlock on VBlank
                            ev.signal();
                        }
                        if ev.reset_type == ResetType::OneShot {
                            ev.clear();
                        }
                        cpu.r[0] = ResultCode::OK.0;
                    }
                    Some(KernelObject::Mutex(mtx)) => {
                        let _ = self.scheduler.lock_mutex(mtx, None);
                        cpu.r[0] = ResultCode::OK.0;
                    }
                    Some(KernelObject::Semaphore(sem)) => {
                        let _ = self.scheduler.acquire_semaphore(sem, None);
                        cpu.r[0] = ResultCode::OK.0;
                    }
                    Some(_) => {
                        cpu.r[0] = ResultCode::OK.0;
                    }
                    None => {
                        cpu.r[0] = ResultCode::ERR_INVALID_HANDLE.0;
                    }
                }
            }
            // WaitSynchronizationN
            0x25 => {
                cpu.r[0] = ResultCode::OK.0;
                cpu.r[1] = 0;
            }
            // DuplicateHandle
            0x27 => {
                let orig = cpu.r[0];
                let new_h = if orig == CURRENT_THREAD_HANDLE {
                    self.handles
                        .insert(KernelObject::Thread(self.current_thread))
                } else if orig == CURRENT_PROCESS_HANDLE {
                    self.handles.insert(KernelObject::Port("proc".to_string()))
                } else {
                    self.handles.insert(KernelObject::Port("dup".to_string()))
                };
                cpu.r[0] = ResultCode::OK.0;
                cpu.r[1] = new_h;
            }
            // GetSystemTick
            0x28 => {
                let ticks = cpu.cycles.wrapping_mul(4);
                cpu.r[0] = ticks as u32;
                cpu.r[1] = (ticks >> 32) as u32;
            }
            // GetSystemInfo
            0x2A => {
                cpu.r[0] = ResultCode::OK.0;
                cpu.r[1] = 0;
                cpu.r[2] = 0;
            }
            // GetProcessInfo
            0x2B => {
                cpu.r[0] = ResultCode::OK.0;
                cpu.r[1] = 0x0010_0000;
                cpu.r[2] = 0;
            }
            // GetThreadInfo
            0x2C => {
                cpu.r[0] = ResultCode::OK.0;
                cpu.r[1] = 0;
                cpu.r[2] = 0;
            }
            // ConnectToPort
            0x2D => {
                let ptr = cpu.r[1];
                let name = read_cstr(&self.mem, ptr, 16);
                let h = self.handles.insert(KernelObject::Port(name));
                cpu.r[0] = ResultCode::OK.0;
                cpu.r[1] = h;
            }
            // SendSyncRequest
            0x32 => {
                let handle = cpu.r[0];
                let cmdbuf_addr = cpu.tls_base as u64 + 0x80;
                let mut raw = [0u8; 256];
                let _ = self.mem.read(cmdbuf_addr, &mut raw);
                let mut ipc = CtrIpcBuffer::from_bytes(&raw);

                let res = self.dispatch_ipc(handle, &mut ipc);
                let out = ipc.to_bytes();
                let _ = self.mem.write(cmdbuf_addr, &out);
                cpu.r[0] = res.0;
            }
            // GetProcessId
            0x35 => {
                cpu.r[0] = ResultCode::OK.0;
                cpu.r[1] = 1;
            }
            // GetThreadId
            0x37 => {
                cpu.r[0] = ResultCode::OK.0;
                cpu.r[1] = self.current_thread;
            }
            // OutputDebugString
            0x3D => {
                let ptr = cpu.r[0];
                let len = (cpu.r[1] as usize).min(512);
                let mut buf = vec![0u8; len];
                if self.mem.read(ptr as u64, &mut buf).is_ok() {
                    self.debug_output
                        .push(String::from_utf8_lossy(&buf).into_owned());
                }
                cpu.r[0] = ResultCode::OK.0;
            }
            _ => {
                cpu.r[0] = ResultCode::OK.0;
            }
        }

        mem_dirty
    }

    fn reschedule(&mut self, cpu: &mut Arm11State) {
        self.thread_contexts.insert(self.current_thread, cpu.clone());
        if let Some(next_tid) = self.scheduler.schedule() {
            self.current_thread = next_tid;
            if let Some(next_ctx) = self.thread_contexts.get(&next_tid) {
                *cpu = next_ctx.clone();
            }
        }
    }

    fn dispatch_ipc(&mut self, handle: u32, buf: &mut CtrIpcBuffer) -> ResultCode {
        enum Target {
            Port(String),
            Service(String),
            FsFile(u32),
            FsDir(u32),
        }

        let target = match self.handles.get(handle) {
            Some(KernelObject::Port(name)) => Target::Port(name.clone()),
            Some(KernelObject::ServiceSession(name)) => Target::Service(name.clone()),
            Some(KernelObject::FsFile(fid)) => Target::FsFile(*fid),
            Some(KernelObject::FsDir(did)) => Target::FsDir(*did),
            _ => return ResultCode::ERR_INVALID_HANDLE,
        };

        match target {
            Target::Port(name) if name == "srv:" => {
                let handles = &mut self.handles;
                let notif = self.srv_notif_event;
                SrvService::handle(
                    buf,
                    &mut |svc_name| {
                        let h = handles.insert(KernelObject::ServiceSession(svc_name.to_string()));
                        Ok(h)
                    },
                    notif,
                )
            }
            Target::Service(name) => match name.as_str() {
                "gsp::Gpu" => self.gsp.handle(buf, &mut self.mem),
                "hid:USER" | "hid:SPVR" => self.hid.handle(buf),
                "apt:u" | "apt:a" | "apt:s" => self.apt.handle(buf),
                "cfg:u" | "cfg:s" | "cfg:i" => CfgService::handle(buf, &mut self.mem),
                "dsp::DSP" => self.dsp_svc.handle(buf, &mut self.mem, &mut *self.dsp),
                "fs:USER" => {
                    let handles = &mut self.handles;
                    FsUserService::handle(
                        buf,
                        &mut self.mem,
                        &mut self.fs,
                        &mut |is_dir, id| {
                            if is_dir {
                                handles.insert(KernelObject::FsDir(id))
                            } else {
                                handles.insert(KernelObject::FsFile(id))
                            }
                        },
                    )
                }
                other if is_stub_service(other) => handle_stub_service(other, buf),
                _ => {
                    let cmd = buf.header().command_id();
                    buf.write_reply(cmd, ResultCode::OK, &[], &[]);
                    ResultCode::OK
                }
            },
            Target::FsFile(fid) => FsUserService::handle_file(fid, buf, &mut self.mem, &mut self.fs),
            Target::FsDir(did) => FsUserService::handle_dir(did, buf, &mut self.mem, &mut self.fs),
            Target::Port(_) => {
                let cmd = buf.header().command_id();
                buf.write_reply(cmd, ResultCode::OK, &[], &[]);
                ResultCode::OK
            }
        }
    }
}

fn read_cstr(mem: &VirtualMemory, ptr: u32, max_len: usize) -> String {
    let mut out = Vec::new();
    for i in 0..max_len {
        let mut b = [0u8; 1];
        if mem.read(ptr as u64 + i as u64, &mut b).is_err() || b[0] == 0 {
            break;
        }
        out.push(b[0]);
    }
    String::from_utf8_lossy(&out).into_owned()
}
