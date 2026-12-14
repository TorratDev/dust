//! `gsp::Gpu` service, GX command queue processor, and dual-screen framebuffer presentation.

use emu_api::FrameBuffer;
use horizon_hle::{CtrIpcBuffer, ResultCode, VirtualMemory};
use pica200_wgpu::{ColorFormat, DisplayTransferParams, Pica200Renderer};

pub const GSP_SHARED_MEM_ADDR: u32 = 0x1000_4000;

#[derive(Clone, Copy, Debug, Default)]
pub struct FramebufferInfo {
    pub active_fb: u32,
    pub fb_addr_left: u32,
    pub fb_addr_right: u32,
    pub stride: u32,
    pub format: u32,
    pub shown_fb: u32,
}

pub struct GspService {
    pub renderer: Pica200Renderer,
    pub shared_mem_handle: u32,
    pub irq_event_handle: Option<u32>,
    pub has_right: bool,
    pub lcd_force_black: bool,
    pub top_fb: FramebufferInfo,
    pub bottom_fb: FramebufferInfo,
    pub hw_regs: [u32; 0x100],
}

impl GspService {
    pub fn new(shared_mem_handle: u32) -> Self {
        GspService {
            renderer: Pica200Renderer::new_headless(),
            shared_mem_handle,
            irq_event_handle: None,
            has_right: false,
            lcd_force_black: false,
            top_fb: FramebufferInfo::default(),
            bottom_fb: FramebufferInfo::default(),
            hw_regs: [0; 0x100],
        }
    }

    pub fn handle(&mut self, buf: &mut CtrIpcBuffer, mem: &mut VirtualMemory) -> ResultCode {
        let cmd = buf.header().command_id();
        let params = buf.read_normal_params().to_vec();
        let trans = buf.read_translate_params().to_vec();

        match cmd {
            // WriteHWRegs
            0x0001 => {
                let reg_addr = params.first().copied().unwrap_or(0);
                let size = params.get(1).copied().unwrap_or(0) as usize;
                let ptr = trans.get(1).copied().unwrap_or(0);
                if ptr != 0 && size > 0 {
                    let mut data = vec![0u8; size.min(0x400)];
                    if mem.read(ptr as u64, &mut data).is_ok() {
                        for (i, chunk) in data.chunks_exact(4).enumerate() {
                            let val = u32::from_le_bytes(chunk.try_into().unwrap());
                            let idx = ((reg_addr as usize / 4) + i) % self.hw_regs.len();
                            self.hw_regs[idx] = val;
                        }
                    }
                }
                buf.write_reply(cmd, ResultCode::OK, &[], &[]);
            }
            // WriteHWRegsWithMask
            0x0002 => {
                buf.write_reply(cmd, ResultCode::OK, &[], &[]);
            }
            // ReadHWRegs
            0x0004 => {
                let reg_addr = params.first().copied().unwrap_or(0);
                let size = params.get(1).copied().unwrap_or(0) as usize;
                let ptr = trans.get(1).copied().unwrap_or(0);
                if ptr != 0 && size > 0 {
                    let mut out = vec![0u8; size.min(0x400)];
                    for (i, chunk) in out.chunks_exact_mut(4).enumerate() {
                        let idx = ((reg_addr as usize / 4) + i) % self.hw_regs.len();
                        chunk.copy_from_slice(&self.hw_regs[idx].to_le_bytes());
                    }
                    let _ = mem.write(ptr as u64, &out);
                }
                buf.write_reply(cmd, ResultCode::OK, &[], &[]);
            }
            // SetBufferSwap
            0x0005 => {
                let screen_id = params.first().copied().unwrap_or(0);
                let info = FramebufferInfo {
                    active_fb: params.get(1).copied().unwrap_or(0),
                    fb_addr_left: params.get(2).copied().unwrap_or(0),
                    fb_addr_right: params.get(3).copied().unwrap_or(0),
                    stride: params.get(4).copied().unwrap_or(0),
                    format: params.get(5).copied().unwrap_or(0),
                    shown_fb: params.get(6).copied().unwrap_or(0),
                };
                if screen_id == 0 {
                    self.top_fb = info;
                } else {
                    self.bottom_fb = info;
                }
                buf.write_reply(cmd, ResultCode::OK, &[], &[]);
            }
            // FlushDataCache / InvalidateDataCache
            0x0008 | 0x0009 => {
                buf.write_reply(cmd, ResultCode::OK, &[], &[]);
            }
            // SetLcdForceBlack
            0x000B => {
                self.lcd_force_black = params.first().copied().unwrap_or(0) != 0;
                buf.write_reply(cmd, ResultCode::OK, &[], &[]);
            }
            // TriggerCmdReqQueue
            0x000C => {
                self.process_gx_command_queue(mem);
                buf.write_reply(cmd, ResultCode::OK, &[], &[]);
            }
            // RegisterInterruptRelayQueue
            0x0013 => {
                let event_handle = trans.get(1).copied().unwrap_or(0);
                if event_handle != 0 {
                    self.irq_event_handle = Some(event_handle);
                }
                // Return flags=0, thread_id=0, and GSP shared memory handle
                buf.write_reply(cmd, ResultCode::OK, &[0, 0], &[0x0, self.shared_mem_handle]);
            }
            // AcquireRight
            0x0016 => {
                self.has_right = true;
                buf.write_reply(cmd, ResultCode::OK, &[], &[]);
            }
            // ReleaseRight
            0x0017 => {
                self.has_right = false;
                buf.write_reply(cmd, ResultCode::OK, &[], &[]);
            }
            // ImportDisplayCaptureInfo / SaveVramSysArea / RestoreVramSysArea
            0x0018..=0x001A => {
                buf.write_reply(cmd, ResultCode::OK, &[0; 8], &[]);
            }
            _ => {
                buf.write_reply(cmd, ResultCode::OK, &[], &[]);
            }
        }
        ResultCode::OK
    }

    /// Processes pending GX commands in GSP shared memory (`GSP_SHARED_MEM_ADDR + 0x800`).
    pub fn process_gx_command_queue(&mut self, mem: &mut VirtualMemory) {
        let queue_base = GSP_SHARED_MEM_ADDR as u64 + 0x800;
        let Ok(hdr) = mem.read_u32(queue_base) else {
            return;
        };
        let index = hdr & 0xFF;
        let count = (hdr >> 8) & 0xFF;
        if count == 0 {
            return;
        }

        for n in 0..count.min(15) {
            let slot = (index + n) % 15;
            let cmd_addr = queue_base + 0x20 + (slot as u64) * 0x20;
            let mut cmd_bytes = [0u8; 0x20];
            if mem.read(cmd_addr, &mut cmd_bytes).is_err() {
                break;
            }
            let cmd_id = cmd_bytes[0];
            let arg = |idx: usize| -> u32 {
                u32::from_le_bytes(cmd_bytes[idx * 4..idx * 4 + 4].try_into().unwrap())
            };

            match cmd_id {
                // RequestDma
                0x00 => {
                    let src = arg(1);
                    let dst = arg(2);
                    let size = arg(3) as usize;
                    if size > 0 && size <= 16 * 1024 * 1024 {
                        let mut buf = vec![0u8; size];
                        if mem.read(src as u64, &mut buf).is_ok() {
                            let _ = mem.write(dst as u64, &buf);
                        }
                    }
                }
                // ProcessCommandList
                0x01 => {
                    let list_addr = arg(1);
                    let size = arg(2) as usize;
                    if (4..=4 * 1024 * 1024).contains(&size) {
                        let mut raw = vec![0u8; size];
                        if mem.read(list_addr as u64, &mut raw).is_ok() {
                            let words: Vec<u32> = raw
                                .chunks_exact(4)
                                .map(|c| u32::from_le_bytes(c.try_into().unwrap()))
                                .collect();
                            let mem_cell = std::cell::RefCell::new(&mut *mem);
                            self.renderer.execute_command_list(
                                &words,
                                &mut |addr, dst| {
                                    let _ = mem_cell.borrow().read(addr as u64, dst);
                                },
                                &mut |addr, src| {
                                    let _ = mem_cell.borrow_mut().write(addr as u64, src);
                                },
                            );
                        }
                    }
                }
                // MemoryFill
                0x02 => {
                    for pair in [(arg(1), arg(2), arg(3)), (arg(4), arg(5), arg(6))] {
                        let (start, val, end) = pair;
                        if end > start && (end - start) <= 16 * 1024 * 1024 {
                            let bytes = val.to_le_bytes();
                            let len = (end - start) as usize;
                            let mut fill = vec![0u8; len];
                            for (i, b) in fill.iter_mut().enumerate() {
                                *b = bytes[i & 3];
                            }
                            let _ = mem.write(start as u64, &fill);
                        }
                    }
                }
                // DisplayTransfer
                0x03 => {
                    let src_addr = arg(1);
                    let dst_addr = arg(2);
                    let src_dim = arg(3);
                    let dst_dim = arg(4);
                    let flags = arg(5);

                    let src_w = (src_dim & 0xFFFF).max(1);
                    let src_h = ((src_dim >> 16) & 0xFFFF).max(1);
                    let dst_w = (dst_dim & 0xFFFF).max(1);
                    let dst_h = ((dst_dim >> 16) & 0xFFFF).max(1);
                    let src_fmt = ColorFormat::from_raw((flags >> 8) & 7);
                    let dst_fmt = ColorFormat::from_raw((flags >> 12) & 7);
                    let flip_vertical = (flags & 1) != 0;
                    let scale_mode = (flags >> 24) & 3;

                    let src_len = (src_w as usize) * (src_h as usize) * src_fmt.bytes_per_pixel();
                    let dst_len = (dst_w as usize) * (dst_h as usize) * dst_fmt.bytes_per_pixel();
                    let mut src_buf = vec![0u8; src_len];
                    let mut dst_buf = vec![0u8; dst_len];
                    if mem.read(src_addr as u64, &mut src_buf).is_ok() {
                        Pica200Renderer::display_transfer(
                            &src_buf,
                            &mut dst_buf,
                            DisplayTransferParams {
                                src_width: src_w,
                                src_height: src_h,
                                dst_width: dst_w,
                                dst_height: dst_h,
                                src_format: src_fmt,
                                dst_format: dst_fmt,
                                flip_vertical,
                                downscale_x: scale_mode >= 1,
                                downscale_y: scale_mode >= 2,
                            },
                        );
                        let _ = mem.write(dst_addr as u64, &dst_buf);
                    }
                }
                // TextureCopy
                0x04 => {
                    let src_addr = arg(1);
                    let dst_addr = arg(2);
                    let size = arg(3) as usize;
                    if size > 0 && size <= 16 * 1024 * 1024 {
                        let mut buf = vec![0u8; size];
                        if mem.read(src_addr as u64, &mut buf).is_ok() {
                            let _ = mem.write(dst_addr as u64, &buf);
                        }
                    }
                }
                _ => {}
            }
        }

        // Clear queue count
        let _ = mem.write_u32(queue_base, index);
    }

    /// Reads top (400×240) and bottom (320×240) framebuffers from GSP shared memory / `SetBufferSwap`
    /// and writes packed RGBA8 (`0xAABBGGRR`) pixels into `fb`.
    pub fn present_to_framebuffer(&self, mem: &VirtualMemory, fb: &mut FrameBuffer) {
        if self.lcd_force_black {
            fb.clear();
            for px in &mut fb.pixels {
                *px = 0xFF00_0000;
            }
            return;
        }

        // Read GSP shared memory FramebufferUpdate structs if populated by libctru.
        let top_info = self.read_shared_fb_info(mem, 0).unwrap_or(self.top_fb);
        let bot_info = self.read_shared_fb_info(mem, 1).unwrap_or(self.bottom_fb);

        if let Some(top_dst) = fb.screen_pixels_mut(0) {
            blit_ctr_screen(mem, &top_info, 400, 240, top_dst);
        }
        if let Some(bot_dst) = fb.screen_pixels_mut(1) {
            blit_ctr_screen(mem, &bot_info, 320, 240, bot_dst);
        }
    }

    fn read_shared_fb_info(&self, mem: &VirtualMemory, screen: u32) -> Option<FramebufferInfo> {
        let base = GSP_SHARED_MEM_ADDR as u64 + 0x200 + (screen as u64) * 0x80;
        let idx = mem.read_u32(base).ok()? & 1;
        let info_off = base + 0x04 + (idx as u64) * 0x20;
        let active_fb = mem.read_u32(info_off).ok()?;
        let fb_addr_left = mem.read_u32(info_off + 0x04).ok()?;
        let fb_addr_right = mem.read_u32(info_off + 0x08).ok()?;
        let stride = mem.read_u32(info_off + 0x0C).ok()?;
        let format = mem.read_u32(info_off + 0x10).ok()?;
        let shown_fb = mem.read_u32(info_off + 0x14).ok()?;
        if fb_addr_left == 0 {
            return None;
        }
        Some(FramebufferInfo {
            active_fb,
            fb_addr_left,
            fb_addr_right,
            stride,
            format,
            shown_fb,
        })
    }
}

/// Converts a 3DS column-major (240px high, rotated 90° CCW) framebuffer to row-major RGBA8 (`0xAABBGGRR`).
fn blit_ctr_screen(
    mem: &VirtualMemory,
    info: &FramebufferInfo,
    width: usize,
    height: usize,
    dst: &mut [u32],
) {
    if info.fb_addr_left == 0 {
        dst.fill(0xFF00_0000);
        return;
    }

    let fmt = ColorFormat::from_raw(info.format & 7);
    let bpp = fmt.bytes_per_pixel();
    let stride = (info.stride as usize).max(height * bpp);
    let total_bytes = width * stride;
    let mut raw = vec![0u8; total_bytes];
    if mem.read(info.fb_addr_left as u64, &mut raw).is_err() {
        dst.fill(0xFF00_0000);
        return;
    }

    for x in 0..width {
        for y in 0..height {
            // 3DS framebuffer is stored bottom-to-top in each column x.
            let col_y = height - 1 - y;
            let off = x * stride + col_y * bpp;
            let rgba = if off + bpp <= raw.len() {
                let s = &raw[off..off + bpp];
                match fmt {
                    ColorFormat::Rgba8 => {
                        u32::from_le_bytes([s[3], s[2], s[1], s[0]])
                    }
                    ColorFormat::Rgb8 => {
                        u32::from_le_bytes([s[2], s[1], s[0], 0xFF])
                    }
                    ColorFormat::Rgb565 => {
                        let p = u16::from_le_bytes([s[0], s[1]]);
                        let r = (((p >> 11) & 0x1F) * 255 / 31) as u8;
                        let g = (((p >> 5) & 0x3F) * 255 / 63) as u8;
                        let b = ((p & 0x1F) * 255 / 31) as u8;
                        u32::from_le_bytes([r, g, b, 0xFF])
                    }
                    ColorFormat::Rgb5551 => {
                        let p = u16::from_le_bytes([s[0], s[1]]);
                        let r = (((p >> 11) & 0x1F) * 255 / 31) as u8;
                        let g = (((p >> 6) & 0x1F) * 255 / 31) as u8;
                        let b = (((p >> 1) & 0x1F) * 255 / 31) as u8;
                        let a = if (p & 1) != 0 { 0xFF } else { 0 };
                        u32::from_le_bytes([r, g, b, a])
                    }
                    ColorFormat::Rgba4 => {
                        let p = u16::from_le_bytes([s[0], s[1]]);
                        let r = (((p >> 12) & 0xF) * 17) as u8;
                        let g = (((p >> 8) & 0xF) * 17) as u8;
                        let b = (((p >> 4) & 0xF) * 17) as u8;
                        let a = ((p & 0xF) * 17) as u8;
                        u32::from_le_bytes([r, g, b, a])
                    }
                }
            } else {
                0xFF00_0000
            };
            dst[y * width + x] = rgba;
        }
    }
}
