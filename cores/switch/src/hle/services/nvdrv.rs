//! `nvdrv` / `nvdrv:a` / `nvdrv:s` IOCTL dispatcher -> `SwitchGpu`.

use crate::gpu::SwitchGpu;
use horizon_hle::{NxIpcBuffer, ResultCode, VirtualMemory};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NvDeviceKind {
    NvMap,
    NvHostAsGpu,
    NvHostCtrl,
    NvHostCtrlGpu,
    NvHostGpu,
}

pub struct NvdrvState {
    pub fds: HashMap<u32, NvDeviceKind>,
    pub next_fd: u32,
}

impl Default for NvdrvState {
    fn default() -> Self {
        Self::new()
    }
}

impl NvdrvState {
    pub fn new() -> Self {
        NvdrvState {
            fds: HashMap::new(),
            next_fd: 1,
        }
    }

    pub fn handle(
        &mut self,
        cmd_id: u32,
        buf: &mut NxIpcBuffer,
        gpu: &mut SwitchGpu,
        mem: &VirtualMemory,
    ) {
        match cmd_id {
            0 => {
                // Open(device_path) -> fd, error_code
                let dev = buf
                    .read_cmif_request()
                    .map(|(_, p)| String::from_utf8_lossy(p).into_owned())
                    .unwrap_or_default();
                let kind = if dev.contains("nvmap") {
                    NvDeviceKind::NvMap
                } else if dev.contains("nvhost-as-gpu") {
                    NvDeviceKind::NvHostAsGpu
                } else if dev.contains("nvhost-ctrl-gpu") {
                    NvDeviceKind::NvHostCtrlGpu
                } else if dev.contains("nvhost-gpu") {
                    NvDeviceKind::NvHostGpu
                } else {
                    NvDeviceKind::NvHostCtrl
                };
                let fd = self.next_fd;
                self.next_fd += 1;
                self.fds.insert(fd, kind);
                let mut resp = [0u8; 8];
                resp[0..4].copy_from_slice(&fd.to_le_bytes());
                buf.write_cmif_response(ResultCode::OK, &resp);
            }
            1 => {
                // Ioctl(fd, ioctl_id)
                let (fd, ioctl_id, payload) = match buf.read_cmif_request() {
                    Some((_, p)) if p.len() >= 8 => (
                        u32::from_le_bytes(p[0..4].try_into().unwrap()),
                        u32::from_le_bytes(p[4..8].try_into().unwrap()),
                        p[8..].to_vec(),
                    ),
                    _ => {
                        buf.write_cmif_response(ResultCode::OK, &[0u8; 4]);
                        return;
                    }
                };

                let dev = self.fds.get(&fd).copied().unwrap_or(NvDeviceKind::NvHostCtrl);
                match (dev, ioctl_id & 0xFFFF) {
                    (NvDeviceKind::NvMap, 0x0101) => {
                        // NVMAP_IOC_CREATE
                        let size = if payload.len() >= 4 {
                            u32::from_le_bytes(payload[0..4].try_into().unwrap())
                        } else {
                            0x1000
                        };
                        let handle = gpu.nvmap_create(size);
                        let mut resp = [0u8; 8];
                        resp[4..8].copy_from_slice(&handle.to_le_bytes());
                        buf.write_cmif_response(ResultCode::OK, &resp);
                    }
                    (NvDeviceKind::NvMap, 0x0104) => {
                        // NVMAP_IOC_ALLOC
                        if payload.len() >= 16 {
                            let handle = u32::from_le_bytes(payload[0..4].try_into().unwrap());
                            let addr = u64::from_le_bytes(payload[8..16].try_into().unwrap());
                            gpu.nvmap_alloc(handle, addr);
                        }
                        buf.write_cmif_response(ResultCode::OK, &[0u8; 4]);
                    }
                    (NvDeviceKind::NvHostAsGpu, 0x4106) => {
                        // NVGPU_AS_IOCTL_MAP_BUFFER_EX
                        if payload.len() >= 24 {
                            let handle = u32::from_le_bytes(payload[4..8].try_into().unwrap());
                            let size = u64::from_le_bytes(payload[8..16].try_into().unwrap());
                            let offset = u64::from_le_bytes(payload[16..24].try_into().unwrap());
                            let va = gpu.map_gpu_space(
                                handle,
                                if offset != 0 { Some(offset) } else { None },
                                size,
                            );
                            let mut resp = [0u8; 12];
                            resp[4..12].copy_from_slice(&va.to_le_bytes());
                            buf.write_cmif_response(ResultCode::OK, &resp);
                            return;
                        }
                        buf.write_cmif_response(ResultCode::OK, &[0u8; 4]);
                    }
                    (NvDeviceKind::NvHostGpu, 0x4808) => {
                        // NVGPU_IOCTL_CHANNEL_SUBMIT_GPFIFO
                        let entries: Vec<u64> = payload
                            .chunks_exact(8)
                            .map(|c| u64::from_le_bytes(c.try_into().unwrap()))
                            .collect();
                        gpu.submit_gpfifo(&entries, mem);
                        buf.write_cmif_response(ResultCode::OK, &[0u8; 4]);
                    }
                    _ => {
                        buf.write_cmif_response(ResultCode::OK, &[0u8; 4]);
                    }
                }
            }
            2 => {
                // Close(fd)
                if let Some((_, p)) = buf.read_cmif_request() {
                    if p.len() >= 4 {
                        let fd = u32::from_le_bytes(p[0..4].try_into().unwrap());
                        self.fds.remove(&fd);
                    }
                }
                buf.write_cmif_response(ResultCode::OK, &[0u8; 4]);
            }
            3 => {
                // Initialize -> OK
                buf.write_cmif_response(ResultCode::OK, &[0u8; 4]);
            }
            _ => {
                buf.write_cmif_response(ResultCode::OK, &[0u8; 4]);
            }
        }
    }
}
