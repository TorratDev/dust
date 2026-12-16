//! `hid` service HLE and Switch HID SharedMemory writer.

use emu_api::{Buttons, InputState};
use horizon_hle::{MemoryRegionKind, NxIpcBuffer, PagePerms, ResultCode, VirtualMemory};

pub const HID_SHARED_MEM_ADDR: u64 = 0x0000_0000_1800_0000;
pub const HID_SHARED_MEM_SIZE: usize = 0x40000; // 256 KiB

pub struct HidState {
    pub shared_mem_mapped: bool,
    pub sample_counter: u64,
}

impl Default for HidState {
    fn default() -> Self {
        Self::new()
    }
}

impl HidState {
    pub fn new() -> Self {
        HidState {
            shared_mem_mapped: false,
            sample_counter: 0,
        }
    }

    pub fn ensure_shared_mem(&mut self, mem: &mut VirtualMemory) {
        if !self.shared_mem_mapped {
            let _ = mem.map(
                HID_SHARED_MEM_ADDR,
                HID_SHARED_MEM_SIZE,
                PagePerms::RW,
                MemoryRegionKind::Shared,
            );
            self.shared_mem_mapped = true;
        }
    }

    pub fn handle(&mut self, cmd_id: u32, buf: &mut NxIpcBuffer, mem: &mut VirtualMemory) {
        self.ensure_shared_mem(mem);
        match cmd_id {
            0 => {
                // CreateAppletResource -> IAppletResource
                buf.write_cmif_response(ResultCode::OK, &[]);
            }
            100..=140 => {
                // ActivateNpad / SetSupportedNpadStyleSet / etc.
                buf.write_cmif_response(ResultCode::OK, &[]);
            }
            _ => {
                buf.write_cmif_response(ResultCode::OK, &[]);
            }
        }
    }

    /// Writes NPad buttons, sticks, and touch state into Switch HID SharedMemory.
    pub fn update_shared_memory(&mut self, input: &InputState, mem: &mut VirtualMemory) {
        self.ensure_shared_mem(mem);
        self.sample_counter = self.sample_counter.wrapping_add(1);

        let mut nx_buttons: u64 = 0;
        let b = input.buttons;
        if b.contains(Buttons::A) { nx_buttons |= 1 << 0; }
        if b.contains(Buttons::B) { nx_buttons |= 1 << 1; }
        if b.contains(Buttons::X) { nx_buttons |= 1 << 2; }
        if b.contains(Buttons::Y) { nx_buttons |= 1 << 3; }
        if b.contains(Buttons::L3) { nx_buttons |= 1 << 4; }
        if b.contains(Buttons::R3) { nx_buttons |= 1 << 5; }
        if b.contains(Buttons::L) { nx_buttons |= 1 << 6; }
        if b.contains(Buttons::R) { nx_buttons |= 1 << 7; }
        if b.contains(Buttons::ZL) { nx_buttons |= 1 << 8; }
        if b.contains(Buttons::ZR) { nx_buttons |= 1 << 9; }
        if b.contains(Buttons::START) { nx_buttons |= 1 << 10; } // Plus
        if b.contains(Buttons::SELECT) { nx_buttons |= 1 << 11; } // Minus
        if b.contains(Buttons::LEFT) { nx_buttons |= 1 << 12; }
        if b.contains(Buttons::UP) { nx_buttons |= 1 << 13; }
        if b.contains(Buttons::RIGHT) { nx_buttons |= 1 << 14; }
        if b.contains(Buttons::DOWN) { nx_buttons |= 1 << 15; }

        // NPad Handheld / Pad 0 LIFO header at 0x9A00 + 0x2800 (Handheld = index 0 or 8)
        // Write to both Npad[0] (0x9A00) and Handheld Npad[8] (0x9A00 + 8 * 0x5000 = 0x31A00)
        // plus simplified header at +0x00 for quick homebrew polling.
        let _ = mem.write_u64(HID_SHARED_MEM_ADDR, self.sample_counter);
        let _ = mem.write_u64(HID_SHARED_MEM_ADDR + 8, nx_buttons);
        let _ = mem.write_u32(HID_SHARED_MEM_ADDR + 16, input.left_stick.x as i32 as u32);
        let _ = mem.write_u32(HID_SHARED_MEM_ADDR + 20, input.left_stick.y as i32 as u32);
        let _ = mem.write_u32(HID_SHARED_MEM_ADDR + 24, input.right_stick.x as i32 as u32);
        let _ = mem.write_u32(HID_SHARED_MEM_ADDR + 28, input.right_stick.y as i32 as u32);

        for npad_base in [HID_SHARED_MEM_ADDR + 0x9A00, HID_SHARED_MEM_ADDR + 0x31A00] {
            // Common NpadInternalState::FullKeyLifo at +0x108
            let lifo = npad_base + 0x108;
            let _ = mem.write_u64(lifo + 0x08, 17); // buffer_count
            let _ = mem.write_u64(lifo + 0x10, 0);  // tail
            let _ = mem.write_u64(lifo + 0x18, 1);  // count
            let entry = lifo + 0x20;
            let _ = mem.write_u64(entry, self.sample_counter);
            let _ = mem.write_u64(entry + 0x08, self.sample_counter);
            let _ = mem.write_u64(entry + 0x10, nx_buttons);
            let _ = mem.write_u32(entry + 0x18, input.left_stick.x as i32 as u32);
            let _ = mem.write_u32(entry + 0x1C, input.left_stick.y as i32 as u32);
            let _ = mem.write_u32(entry + 0x20, input.right_stick.x as i32 as u32);
            let _ = mem.write_u32(entry + 0x24, input.right_stick.y as i32 as u32);
            let _ = mem.write_u32(entry + 0x28, 1); // attributes: IsConnected
        }

        // TouchScreenState at 0x400
        let touch_lifo = HID_SHARED_MEM_ADDR + 0x400;
        let _ = mem.write_u64(touch_lifo + 0x08, 17);
        let _ = mem.write_u64(touch_lifo + 0x18, 1);
        let t_entry = touch_lifo + 0x20;
        let _ = mem.write_u64(t_entry, self.sample_counter);
        if let Some(pt) = input.touch {
            let _ = mem.write_u64(t_entry + 0x08, 1); // count = 1
            let _ = mem.write_u32(t_entry + 0x18, pt.x as u32);
            let _ = mem.write_u32(t_entry + 0x1C, pt.y as u32);
        } else {
            let _ = mem.write_u64(t_entry + 0x08, 0);
        }
    }
}
