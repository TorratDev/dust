//! `vi:m` / `vi:u` and `nvnflinger` display service HLE.

use horizon_hle::{NxIpcBuffer, ResultCode, VirtualMemory};
use maxwell_gpu::{SWITCH_HEIGHT, SWITCH_WIDTH};

pub struct ViState {
    pub display_open: bool,
    pub layer_id: u64,
    pub fb_addr: u64,
    pub fb_width: u32,
    pub fb_height: u32,
}

impl Default for ViState {
    fn default() -> Self {
        Self::new()
    }
}

impl ViState {
    pub fn new() -> Self {
        ViState {
            display_open: false,
            layer_id: 1,
            fb_addr: 0,
            fb_width: SWITCH_WIDTH,
            fb_height: SWITCH_HEIGHT,
        }
    }

    pub fn handle(&mut self, cmd_id: u32, buf: &mut NxIpcBuffer) {
        match cmd_id {
            0 | 1 | 2 | 3 => {
                // GetDisplayService
                buf.write_cmif_response(ResultCode::OK, &[]);
            }
            1010 => {
                // OpenDisplay -> display_id (u64)
                self.display_open = true;
                buf.write_cmif_response(ResultCode::OK, &1u64.to_le_bytes());
            }
            2020 | 2021 => {
                // CreateManagedLayer / OpenLayer -> layer_id / parcel size
                let mut payload = [0u8; 16];
                payload[0..8].copy_from_slice(&self.layer_id.to_le_bytes());
                buf.write_cmif_response(ResultCode::OK, &payload);
            }
            2030 => {
                // SetFramebufferAddress (custom/direct helper or indirect layer map)
                if let Some((_, p)) = buf.read_cmif_request() {
                    if p.len() >= 8 {
                        self.fb_addr = u64::from_le_bytes(p[0..8].try_into().unwrap());
                    }
                }
                buf.write_cmif_response(ResultCode::OK, &[]);
            }
            _ => {
                buf.write_cmif_response(ResultCode::OK, &[]);
            }
        }
    }

    /// Copies guest RGBA8 framebuffer (if `fb_addr != 0`) into `dst`.
    pub fn copy_guest_framebuffer(&self, mem: &VirtualMemory, dst: &mut [u32]) -> bool {
        if self.fb_addr == 0 {
            return false;
        }
        let count = dst.len().min((self.fb_width * self.fb_height) as usize);
        let mut raw = vec![0u8; count * 4];
        if mem.read(self.fb_addr, &mut raw).is_err() {
            return false;
        }
        for (i, chunk) in raw.chunks_exact(4).enumerate() {
            dst[i] = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        }
        true
    }
}
