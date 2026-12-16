//! 64-bit Horizon NX HLE kernel built on `horizon-hle`.

use crate::audio::AudoutDevice;
use crate::cpu::state::Arm64State;
use crate::gpu::SwitchGpu;
use crate::hle::services::{
    fsp::FspState,
    hid::{HidState, HID_SHARED_MEM_ADDR},
    misc::{handle_audout, handle_misc_service},
    nvdrv::NvdrvState,
    sm::handle_sm,
    vi::ViState,
    KNOWN_SERVICES,
};
use crate::loader::romfs::RomFs;
use horizon_hle::{
    Arbiter, Event, Handle, HandleTable, MemoryRegionKind, Mutex as HleMutex, NxIpcBuffer,
    PagePerms, ResultCode, Scheduler, ThreadId, VirtualMemory, PAGE_SIZE,
};
use std::collections::HashMap;
use std::path::PathBuf;

pub const MAIN_SP: u64 = 0x0000_0000_0F00_0000;
pub const STACK_SIZE: usize = 0x20_0000; // 2 MiB
pub const TLS_BASE_ADDR: u64 = 0x0000_0000_1000_0000;
pub const HEAP_BASE_ADDR: u64 = 0x0000_0000_2000_0000;

#[derive(Clone, Debug)]
pub enum KernelObject {
    Thread(ThreadId),
    Event(usize),
    Mutex(usize),
    Session(String),
    SharedMemory(u64, usize),
    TransferMemory(u64, usize),
}

pub struct Kernel {
    pub mem: VirtualMemory,
    pub handles: HandleTable<KernelObject>,
    pub scheduler: Scheduler,
    pub arbiter: Arbiter,
    pub events: Vec<Event>,
    pub mutexes: Vec<HleMutex>,
    pub main_thread_handle: Handle,
    pub process_exited: bool,
    pub title_id: u64,
    pub heap_size: usize,
    pub tls_counter: u64,
    pub debug_output: Vec<String>,
    pub port_handles: HashMap<String, Handle>,
    pub vi: ViState,
    pub nvdrv: NvdrvState,
    pub hid: HidState,
    pub fsp: FspState,
    pub gpu: SwitchGpu,
    pub audout: AudoutDevice,
}

impl Kernel {
    pub fn new(
        title_id: u64,
        romfs: Option<RomFs>,
        save_root: Option<PathBuf>,
    ) -> Result<Self, String> {
        let mut mem = VirtualMemory::new();

        // Map main stack
        mem.map(
            MAIN_SP - STACK_SIZE as u64,
            STACK_SIZE,
            PagePerms::RW,
            MemoryRegionKind::Stack,
        )
        .map_err(|e| format!("failed to map NX stack: {e:?}"))?;

        // Map main thread TLS page
        mem.map(
            TLS_BASE_ADDR,
            PAGE_SIZE * 4,
            PagePerms::RW,
            MemoryRegionKind::IpcTls,
        )
        .map_err(|e| format!("failed to map NX TLS: {e:?}"))?;

        let mut scheduler = Scheduler::new();
        let main_tid = scheduler.spawn("main", 0x2C, 0, MAIN_SP, TLS_BASE_ADDR);
        let _ = scheduler.schedule();

        let mut handles = HandleTable::new();
        let main_thread_handle = handles.insert(KernelObject::Thread(main_tid));

        let mut hid = HidState::new();
        hid.ensure_shared_mem(&mut mem);

        Ok(Kernel {
            mem,
            handles,
            scheduler,
            arbiter: Arbiter::new(),
            events: Vec::new(),
            mutexes: Vec::new(),
            main_thread_handle,
            process_exited: false,
            title_id,
            heap_size: 0,
            tls_counter: 1,
            debug_output: Vec::new(),
            port_handles: HashMap::new(),
            vi: ViState::new(),
            nvdrv: NvdrvState::new(),
            hid,
            fsp: FspState::new(romfs, save_root),
            gpu: SwitchGpu::new(),
            audout: AudoutDevice::new(),
        })
    }

    pub fn handle_svc(&mut self, svc_id: u16, cpu: &mut Arm64State) {
        match svc_id {
            // SetHeapSize(size: x1) -> (res: x0, addr: x1)
            0x01 => {
                let req_size = (cpu.x[1] as usize + PAGE_SIZE - 1) & !(PAGE_SIZE - 1);
                if req_size > self.heap_size {
                    let delta = req_size - self.heap_size;
                    let addr = HEAP_BASE_ADDR + self.heap_size as u64;
                    if self
                        .mem
                        .map(addr, delta, PagePerms::RW, MemoryRegionKind::Heap)
                        .is_ok()
                    {
                        self.heap_size = req_size;
                    }
                }
                cpu.x[0] = ResultCode::OK.0 as u64;
                cpu.x[1] = HEAP_BASE_ADDR;
            }
            // SetMemoryPermission(addr: x0, size: x1, perm: x2)
            0x02 => {
                let addr = cpu.x[0];
                let size = cpu.x[1] as usize;
                let perm = match cpu.x[2] & 7 {
                    1 => PagePerms::READ,
                    3 => PagePerms::RW,
                    5 => PagePerms::RX,
                    _ => PagePerms::RW,
                };
                let _ = self.mem.reprotect(addr, size.max(PAGE_SIZE), perm);
                cpu.x[0] = ResultCode::OK.0 as u64;
            }
            // SetMemoryAttribute
            0x03 => {
                cpu.x[0] = ResultCode::OK.0 as u64;
            }
            // MapMemory(dst: x0, src: x1, size: x2)
            0x04 => {
                let dst = cpu.x[0];
                let src = cpu.x[1];
                let size = (cpu.x[2] as usize).max(PAGE_SIZE);
                let _ = self
                    .mem
                    .map(dst, size, PagePerms::RW, MemoryRegionKind::Heap);
                let mut buf = vec![0u8; size];
                if self.mem.read(src, &mut buf).is_ok() {
                    let _ = self.mem.write(dst, &buf);
                }
                cpu.x[0] = ResultCode::OK.0 as u64;
            }
            // UnmapMemory
            0x05 => {
                let dst = cpu.x[0];
                let size = (cpu.x[1] as usize).max(PAGE_SIZE);
                let _ = self.mem.unmap(dst, size);
                cpu.x[0] = ResultCode::OK.0 as u64;
            }
            // QueryMemory(info_ptr: x0, pageinfo_ptr: x1, addr: x2)
            0x06 => {
                let info_ptr = cpu.x[0];
                let addr = cpu.x[2];
                let perm = if self.mem.query(addr).is_some() { 3u32 } else { 0u32 };
                let state = if self.mem.query(addr).is_some() { 5u32 } else { 0u32 };
                let _ = self.mem.write_u64(info_ptr, addr & !(PAGE_SIZE as u64 - 1));
                let _ = self.mem.write_u64(info_ptr + 8, PAGE_SIZE as u64);
                let _ = self.mem.write_u32(info_ptr + 16, state);
                let _ = self.mem.write_u32(info_ptr + 24, perm);
                cpu.x[0] = ResultCode::OK.0 as u64;
                cpu.x[1] = 0;
            }
            // ExitProcess
            0x07 => {
                self.process_exited = true;
                cpu.halted = true;
            }
            // CreateThread(entry: x1, arg: x2, sp: x3, prio: x4, core: x5) -> (res, handle)
            0x08 => {
                let entry = cpu.x[1];
                let arg = cpu.x[2];
                let sp = cpu.x[3];
                let prio = cpu.x[4] as u8;
                let tls = TLS_BASE_ADDR + self.tls_counter * 0x200;
                self.tls_counter += 1;
                let tid = self.scheduler.spawn("worker", prio, entry, sp, tls);
                let h = self.handles.insert(KernelObject::Thread(tid));
                let _ = arg;
                cpu.x[0] = ResultCode::OK.0 as u64;
                cpu.x[1] = h as u64;
            }
            // StartThread / ExitThread / SleepThread
            0x09 | 0x0B => {
                cpu.x[0] = ResultCode::OK.0 as u64;
            }
            0x0A => {
                cpu.halted = true;
            }
            // GetThreadPriority / SetThreadPriority / GetThreadCoreMask
            0x0C => {
                cpu.x[0] = ResultCode::OK.0 as u64;
                cpu.x[1] = 0x2C;
            }
            0x0D => {
                cpu.x[0] = ResultCode::OK.0 as u64;
            }
            0x0E => {
                cpu.x[0] = ResultCode::OK.0 as u64;
                cpu.x[1] = 0;
                cpu.x[2] = 0xF;
            }
            // SignalEvent / ClearEvent
            0x11 => {
                let h = cpu.x[0] as Handle;
                if let Some(KernelObject::Event(idx)) = self.handles.get(h).cloned() {
                    if let Some(ev) = self.events.get_mut(idx) {
                        self.scheduler.signal_event(ev);
                    }
                }
                cpu.x[0] = ResultCode::OK.0 as u64;
            }
            0x12 | 0x17 => {
                let h = cpu.x[0] as Handle;
                if let Some(KernelObject::Event(idx)) = self.handles.get(h).cloned() {
                    if let Some(ev) = self.events.get_mut(idx) {
                        ev.clear();
                    }
                }
                cpu.x[0] = ResultCode::OK.0 as u64;
            }
            // MapSharedMemory / UnmapSharedMemory / CreateTransferMemory
            0x13 => {
                let addr = cpu.x[1];
                let size = (cpu.x[2] as usize).max(PAGE_SIZE);
                if addr != HID_SHARED_MEM_ADDR {
                    let _ = self
                        .mem
                        .map(addr, size, PagePerms::RW, MemoryRegionKind::Shared);
                }
                cpu.x[0] = ResultCode::OK.0 as u64;
            }
            0x14 => {
                cpu.x[0] = ResultCode::OK.0 as u64;
            }
            0x15 => {
                let addr = cpu.x[1];
                let size = cpu.x[2] as usize;
                let h = self.handles.insert(KernelObject::TransferMemory(addr, size));
                cpu.x[0] = ResultCode::OK.0 as u64;
                cpu.x[1] = h as u64;
            }
            // CloseHandle
            0x16 => {
                let h = cpu.x[0] as Handle;
                let _ = self.handles.close(h);
                cpu.x[0] = ResultCode::OK.0 as u64;
            }
            // WaitSynchronization
            0x18 => {
                cpu.x[0] = ResultCode::OK.0 as u64;
                cpu.x[1] = 0;
            }
            // CancelSynchronization
            0x19 => {
                cpu.x[0] = ResultCode::OK.0 as u64;
            }
            // ArbitrateLock / ArbitrateUnlock / WaitProcessWideKeyAtomic / SignalProcessWideKey
            0x1A..=0x1D => {
                cpu.x[0] = ResultCode::OK.0 as u64;
            }
            // GetSystemTick
            0x1E => {
                cpu.x[0] = cpu.cycles;
            }
            // ConnectToNamedPort(name_ptr: x1) -> (res: x0, handle: x1)
            0x1F => {
                let name = self.read_cstr(cpu.x[1], 64);
                let h = if let Some(&existing) = self.port_handles.get(&name) {
                    existing
                } else {
                    let h = self.handles.insert(KernelObject::Session(name.clone()));
                    self.port_handles.insert(name, h);
                    h
                };
                cpu.x[0] = ResultCode::OK.0 as u64;
                cpu.x[1] = h as u64;
            }
            // SendSyncRequest(handle: x0)
            0x21 => {
                let h = cpu.x[0] as Handle;
                let tls_addr = cpu.tpidrro_el0;
                let res = self.dispatch_ipc(h, tls_addr);
                cpu.x[0] = res.0 as u64;
            }
            // SendSyncRequestWithUserBuffer(buf: x0, size: x1, handle: x2)
            0x22 => {
                let buf_addr = cpu.x[0];
                let h = cpu.x[2] as Handle;
                let res = self.dispatch_ipc(h, buf_addr);
                cpu.x[0] = res.0 as u64;
            }
            // GetThreadId
            0x25 => {
                cpu.x[0] = ResultCode::OK.0 as u64;
                cpu.x[1] = 1;
            }
            // Break
            0x26 => {
                cpu.halted = true;
            }
            // OutputDebugString(str_ptr: x0, len: x1)
            0x27 => {
                let len = (cpu.x[1] as usize).min(1024);
                let mut bytes = vec![0u8; len];
                if self.mem.read(cpu.x[0], &mut bytes).is_ok() {
                    let s = String::from_utf8_lossy(&bytes).into_owned();
                    self.debug_output.push(s);
                }
                cpu.x[0] = ResultCode::OK.0 as u64;
            }
            // GetInfo(info_type: x1, handle: x2, sub_id: x3) -> (res: x0, val: x1)
            0x29 => {
                let info_type = cpu.x[1];
                let val: u64 = match info_type {
                    2 => 0x0800_0000,       // AliasRegionAddress
                    3 => 0x10_0000_0000,    // AliasRegionSize
                    4 => HEAP_BASE_ADDR,    // HeapRegionAddress
                    5 => 0x10_0000_0000,    // HeapRegionSize
                    6 => 0x0400_0000,       // TotalMemorySize (64 MiB)
                    7 => self.heap_size as u64,
                    11 => 0xFFFF_FFFF_FFFF_FFFE, // RandomEntropy
                    12 => 0x0800_0000,      // AslrRegionAddress
                    13 => 0x7F_0000_0000,   // AslrRegionSize
                    14 => 0x0800_0000,      // StackRegionAddress
                    15 => 0x10_0000_0000,   // StackRegionSize
                    18 => self.title_id,    // ProgramId
                    _ => 0,
                };
                cpu.x[0] = ResultCode::OK.0 as u64;
                cpu.x[1] = val;
            }
            _ => {
                cpu.x[0] = ResultCode::OK.0 as u64;
            }
        }
    }

    fn dispatch_ipc(&mut self, handle: Handle, ipc_addr: u64) -> ResultCode {
        let Some(KernelObject::Session(service_name)) = self.handles.get(handle).cloned() else {
            return ResultCode::OK;
        };

        let mut buf = NxIpcBuffer::new();
        let _ = self.mem.read(ipc_addr, &mut buf.bytes);

        let cmd_id = buf
            .read_cmif_request()
            .map(|(h, _)| h.command_id)
            .unwrap_or(0);

        match service_name.as_str() {
            "sm:" => {
                let (res, opened_service) = handle_sm(cmd_id, &mut buf, KNOWN_SERVICES);
                if let Some(svc) = opened_service {
                    let new_h = self.handles.insert(KernelObject::Session(svc));
                    // Return move handle in IPC descriptor
                    buf.bytes[8..12].copy_from_slice(&0u32.to_le_bytes());
                    buf.bytes[12..16].copy_from_slice(&new_h.to_le_bytes());
                }
                self.write_ipc_buf(ipc_addr, &buf);
                return res;
            }
            "vi:m" | "vi:u" => self.vi.handle(cmd_id, &mut buf),
            "nvdrv" | "nvdrv:a" | "nvdrv:s" => {
                self.nvdrv.handle(cmd_id, &mut buf, &mut self.gpu, &self.mem);
            }
            "hid" => self.hid.handle(cmd_id, &mut buf, &mut self.mem),
            "fsp-srv" => self.fsp.handle(cmd_id, &mut buf),
            "audout:u" => handle_audout(cmd_id, &mut buf, &mut self.audout, &self.mem),
            other => handle_misc_service(other, cmd_id, &mut buf),
        }

        self.write_ipc_buf(ipc_addr, &buf);
        ResultCode::OK
    }

    fn write_ipc_buf(&mut self, ipc_addr: u64, buf: &NxIpcBuffer) {
        let _ = self.mem.write(ipc_addr, &buf.bytes);
    }

    fn read_cstr(&self, addr: u64, max_len: usize) -> String {
        let mut out = Vec::new();
        for i in 0..max_len {
            let mut b = [0u8; 1];
            if self.mem.read(addr + i as u64, &mut b).is_err() || b[0] == 0 {
                break;
            }
            out.push(b[0]);
        }
        String::from_utf8_lossy(&out).into_owned()
    }
}
