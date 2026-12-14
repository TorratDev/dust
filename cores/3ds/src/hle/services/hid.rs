//! `hid:USER` service and shared-memory input ring buffer.

use emu_api::{Buttons, InputState};
use horizon_hle::{CtrIpcBuffer, ResultCode, VirtualMemory};

pub const HID_SHARED_MEM_ADDR: u32 = 0x1000_0000;

pub struct HidService {
    pub shared_mem_handle: u32,
    pub event_handles: [u32; 5],
    pub pad_index: u32,
    pub touch_index: u32,
    pub tick: u64,
}

impl HidService {
    pub fn new(shared_mem_handle: u32, event_handles: [u32; 5]) -> Self {
        HidService {
            shared_mem_handle,
            event_handles,
            pad_index: 0,
            touch_index: 0,
            tick: 0,
        }
    }

    pub fn handle(&self, buf: &mut CtrIpcBuffer) -> ResultCode {
        let cmd = buf.header().command_id();
        match cmd {
            // GetIPCHandles
            0x000A => {
                buf.write_reply(
                    cmd,
                    ResultCode::OK,
                    &[],
                    &[
                        0x14,
                        self.shared_mem_handle,
                        self.event_handles[0],
                        self.event_handles[1],
                        self.event_handles[2],
                        self.event_handles[3],
                        self.event_handles[4],
                    ],
                );
                ResultCode::OK
            }
            // GetSoundVolume
            0x0017 => {
                buf.write_reply(cmd, ResultCode::OK, &[0x3F], &[]);
                ResultCode::OK
            }
            _ => {
                buf.write_reply(cmd, ResultCode::OK, &[], &[]);
                ResultCode::OK
            }
        }
    }

    /// Writes `InputState` into the 3DS HID shared memory PAD and Touch ring buffers.
    pub fn update_shared_memory(&mut self, input: &InputState, mem: &mut VirtualMemory) {
        self.tick += 1;
        let pad_bits = buttons_to_ctr_mask(input.buttons);
        let cpad_x = input.left_stick.x >> 8;
        let cpad_y = input.left_stick.y >> 8;

        let base = HID_SHARED_MEM_ADDR as u64;
        let idx = self.pad_index % 8;
        self.pad_index = self.pad_index.wrapping_add(1);

        // PAD header at +0x00
        let _ = mem.write_u64(base, self.tick);
        let _ = mem.write_u64(base + 0x08, self.tick.saturating_sub(1));
        let _ = mem.write_u32(base + 0x10, idx);
        let _ = mem.write_u32(base + 0x1C, pad_bits);
        let _ = mem.write_u32(
            base + 0x20,
            ((cpad_x as u16 as u32) & 0xFFFF) | (((cpad_y as u16 as u32) & 0xFFFF) << 16),
        );

        // PAD ring entry at +0x28 + idx * 0x10
        let entry = base + 0x28 + (idx as u64) * 0x10;
        let _ = mem.write_u32(entry, pad_bits);
        let _ = mem.write_u32(entry + 0x04, pad_bits);
        let _ = mem.write_u32(entry + 0x08, 0);
        let _ = mem.write_u32(
            entry + 0x0C,
            ((cpad_x as u16 as u32) & 0xFFFF) | (((cpad_y as u16 as u32) & 0xFFFF) << 16),
        );

        // Touch ring buffer at +0xA8
        let tidx = self.touch_index % 8;
        self.touch_index = self.touch_index.wrapping_add(1);
        let _ = mem.write_u64(base + 0xA8, self.tick);
        let _ = mem.write_u64(base + 0xB0, self.tick.saturating_sub(1));
        let _ = mem.write_u32(base + 0xB8, tidx);
        let t_entry = base + 0xC8 + (tidx as u64) * 0x08;
        if let Some(pt) = input.touch {
            let x = pt.x.min(319) as u32;
            let y = pt.y.min(239) as u32;
            let _ = mem.write_u32(t_entry, x | (y << 16));
            let _ = mem.write_u32(t_entry + 0x04, 1);
        } else {
            let _ = mem.write_u32(t_entry, 0);
            let _ = mem.write_u32(t_entry + 0x04, 0);
        }
    }
}

pub fn buttons_to_ctr_mask(b: Buttons) -> u32 {
    let mut m = 0u32;
    if b.contains(Buttons::A) {
        m |= 1 << 0;
    }
    if b.contains(Buttons::B) {
        m |= 1 << 1;
    }
    if b.contains(Buttons::SELECT) {
        m |= 1 << 2;
    }
    if b.contains(Buttons::START) {
        m |= 1 << 3;
    }
    if b.contains(Buttons::RIGHT) {
        m |= 1 << 4;
    }
    if b.contains(Buttons::LEFT) {
        m |= 1 << 5;
    }
    if b.contains(Buttons::UP) {
        m |= 1 << 6;
    }
    if b.contains(Buttons::DOWN) {
        m |= 1 << 7;
    }
    if b.contains(Buttons::R) {
        m |= 1 << 8;
    }
    if b.contains(Buttons::L) {
        m |= 1 << 9;
    }
    if b.contains(Buttons::X) {
        m |= 1 << 10;
    }
    if b.contains(Buttons::Y) {
        m |= 1 << 11;
    }
    if b.contains(Buttons::ZL) {
        m |= 1 << 14;
    }
    if b.contains(Buttons::ZR) {
        m |= 1 << 15;
    }
    m
}
