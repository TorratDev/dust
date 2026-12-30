use super::{super::RomOutputLen, is_valid_size, key1, Contents};
use crate::{
    cpu::arm7,
    utils::{make_zero, mem_prelude::*, zero, Savestate},
    Model,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreationError {
    InvalidSize,
}

#[derive(Clone, Copy, PartialEq, Eq, Savestate)]
enum Stage {
    Initial,
    Key1,
    Key2,
    // Invalid,
}

#[derive(Savestate)]
#[load(in_place_only)]
pub struct Normal {
    #[cfg(feature = "log")]
    #[savestate(skip)]
    logger: slog::Logger,
    #[savestate(skip)]
    contents: Box<dyn Contents>,
    #[savestate(skip)]
    rom_mask: u32,
    #[savestate(skip)]
    chip_id: u32,
    #[savestate(skip)]
    key_buf: Option<Box<key1::KeyBuffer<false>>>, // Always at level 2
    stage: Stage,
}

impl Normal {
    /// # Errors
    /// - [`CreationError::InvalidSize`](CreationError::InvalidSize): the ROM contents' size is
    ///   either not a power of two or too small.
    pub fn new(
        contents: Box<dyn Contents>,
        arm7_bios: Option<&Bytes<{ arm7::BIOS_SIZE }>>,
        model: Model,
        #[cfg(feature = "log")] logger: slog::Logger,
    ) -> Result<Self, CreationError> {
        let len = contents.len();
        if !is_valid_size(len, model) {
            return Err(CreationError::InvalidSize);
        }
        let rom_mask = (len - 1) as u32;
        let chip_id = 0x0000_00C2
            | match len as u32 {
                0..=0xF_FFFF => 0,
                len @ 0x10_0000..=0xFFF_FFFF => (len >> 20) - 1,
                len @ 0x1000_0000..=0xFFFF_FFFF => 0x100 - (len >> 28),
            };
        let game_code = contents.game_code();
        Ok(Normal {
            #[cfg(feature = "log")]
            logger,
            contents,
            rom_mask,
            chip_id,
            key_buf: Some(match arm7_bios {
                Some(bios) => key1::KeyBuffer::new_boxed::<2>(game_code, bios),
                None => key1::KeyBuffer::new_builtin_boxed::<2>(game_code),
            }),
            stage: Stage::Initial,
        })
    }

    pub fn chip_id(&self) -> u32 {
        self.chip_id
    }

    pub fn into_contents(self) -> Box<dyn Contents> {
        self.contents
    }

    pub fn contents(&self) -> &dyn Contents {
        &*self.contents
    }

    pub fn contents_mut(&mut self) -> &mut dyn Contents {
        &mut *self.contents
    }

    #[must_use]
    pub fn reset(self) -> Self {
        Normal {
            stage: Stage::Initial,
            ..self
        }
    }
}

impl super::RomDevice for Normal {
    fn setup(&mut self, direct_boot: bool) -> Result<(), ()> {
        let mut buf = zero();
        self.contents.read_header(&mut buf);
        let secure_area_start = buf.read_le::<u32>(0x20);
        let is_homebrew = !(0x4000..0x8000).contains(&secure_area_start);

        if direct_boot {
            self.stage = Stage::Key2;
            if is_homebrew {
                return Ok(());
            }
            let Some(secure_area) = self.contents.secure_area_mut() else {
                return Ok(());
            };
            let secure_id = secure_area.read_le::<u64>(0);
            if secure_id == 0xE7FF_DEFF_E7FF_DEFF {
                return Ok(());
            }
            if secure_id == 0x6A62_4F79_7263_6E65 {
                secure_area.write_le::<u64>(0, 0xE7FF_DEFF_E7FF_DEFF);
                return Ok(());
            }
            let Some(key_buf) = self.key_buf.as_ref() else {
                return Err(());
            };

            let res = key_buf.decrypt_64_bit([secure_area.read_le(0), secure_area.read_le(4)]);
            secure_area.write_le(0, res[0]);
            secure_area.write_le(4, res[1]);

            let level_3_key_buf = key_buf.level_3::<2>();
            for i in (0..0x800).step_by(8) {
                let res = level_3_key_buf
                    .decrypt_64_bit([secure_area.read_le(i), secure_area.read_le(i + 4)]);
                secure_area.write_le(i, res[0]);
                secure_area.write_le(i + 4, res[1]);
            }

            if secure_area.read_le::<u32>(0) == 0x7263_6E65
                && secure_area.read_le::<u32>(4) == 0x6A62_4F79
            {
                secure_area.write_le::<u32>(0, 0xE7FF_DEFF);
                secure_area.write_le::<u32>(4, 0xE7FF_DEFF);
            } else {
                for i in (0..0x800).step_by(4) {
                    secure_area.write_le::<u32>(i, 0xE7FF_DEFF);
                }
                return Err(());
            }
        } else {
            let Some(secure_area) = self.contents.secure_area_mut() else {
                return Ok(());
            };
            let key_buf = self
                .key_buf
                .as_ref()
                .expect("key_buf should be initialized");
            let secure_id = secure_area.read_le::<u64>(0);
            if secure_id == 0xE7FF_DEFF_E7FF_DEFF || secure_id == 0x6A62_4F79_7263_6E65 {
                secure_area[..8].copy_from_slice(b"encryObj");
                let level_3_key_buf = key_buf.level_3::<2>();
                for i in (0..0x800).step_by(8) {
                    let res = level_3_key_buf
                        .encrypt_64_bit([secure_area.read_le(i), secure_area.read_le(i + 4)]);
                    secure_area.write_le(i, res[0]);
                    secure_area.write_le(i + 4, res[1]);
                }
                let res = key_buf.encrypt_64_bit([secure_area.read_le(0), secure_area.read_le(4)]);
                secure_area.write_le(0, res[0]);
                secure_area.write_le(4, res[1]);
            }
        }
        Ok(())
    }

    fn handle_rom_command(
        &mut self,
        mut cmd: Bytes<8>,
        output: &mut Bytes<0x4000>,
        output_len: RomOutputLen,
    ) {
        match self.stage {
            Stage::Initial => {
                #[cfg(feature = "log")]
                slog::trace!(self.logger, "Raw: {:016X}", cmd.read_be::<u64>(0));
                match cmd[0] {
                    0x9F => {
                        if cmd.read_be::<u64>(0) & 0x00FF_FFFF_FFFF_FFFF == 0 {
                            output[..output_len.get() as usize].fill(0xFF);
                            return;
                        }
                    }

                    0x00 => {
                        if cmd.read_be::<u64>(0) & 0x00FF_FFFF_FFFF_FFFF == 0 {
                            for start_i in (0..output_len.get() as usize).step_by(0x1000) {
                                let len = 0x1000.min(output_len.get() as usize - start_i);
                                self.contents
                                    .read_slice(0, &mut output[start_i..start_i + len]);
                            }
                            return;
                        }
                    }

                    0x90 => {
                        if cmd.read_be::<u64>(0) & 0x00FF_FFFF_FFFF_FFFF == 0 {
                            let chip_id = self.chip_id;
                            for i in (0..output_len.get() as usize).step_by(4) {
                                output.write_le(i, chip_id);
                            }
                            return;
                        }
                    }

                    0x3C => {
                        self.stage = Stage::Key1;
                        output[..output_len.get() as usize].fill(0xFF);
                        return;
                    }

                    _ => {}
                }
                // TODO: What value is returned?
                #[cfg(feature = "log")]
                slog::warn!(
                    self.logger,
                    "Unknown ROM command in raw mode: {:016X}",
                    cmd.read_be::<u64>(0)
                );
                output[..output_len.get() as usize].fill(0xFF);
            }

            Stage::Key1 => {
                #[cfg(feature = "log")]
                let prev_cmd = cmd.clone();
                {
                    let res = self
                        .key_buf
                        .as_ref()
                        .expect("key_buf should be initialized")
                        .decrypt_64_bit([cmd.read_be(4), cmd.read_be(0)]);
                    cmd.write_be(4, res[0]);
                    cmd.write_be(0, res[1]);
                }
                #[cfg(feature = "log")]
                slog::trace!(
                    self.logger,
                    "KEY1: {:016X} (decrypted from {:016X})",
                    cmd.read_be::<u64>(0),
                    prev_cmd.read_be::<u64>(0)
                );
                // TODO: Handle repeated commands for larger carts (bit 31 of chip ID set)
                // TODO: Check other command bytes for correctness too
                match cmd[0] >> 4 {
                    0x4 => {
                        // TODO: What value is returned?
                        output[..output_len.get() as usize].fill(0xFF);
                        return;
                    }

                    0x1 => {
                        let chip_id = self.chip_id;
                        for i in (0..output_len.get() as usize).step_by(4) {
                            output.write_le(i, chip_id);
                        }
                        return;
                    }

                    0x2 => {
                        // TODO: What's the actual range of the address command bytes?
                        // TODO: What happens if the read goes out of bounds? (Though it can only
                        //       happen for homebrew)
                        let start_addr = 0x4000 | (cmd[2] as u32 & 0x30) << 8;
                        for start_i in (0..output_len.get() as usize).step_by(0x1000) {
                            let len = (output_len.get() as usize - start_i).min(0x1000);
                            self.contents
                                .read_slice(start_addr, &mut output[start_i..start_i + len]);
                        }
                        return;
                    }

                    // 0x6 => {
                    //     // TODO: What value is returned?
                    //     make_zero(&mut output[..output_len.get() as usize]);
                    //     self.cmd_encryption = State::Key2;
                    //     return;
                    // }
                    0xA => {
                        self.stage = Stage::Key2;
                        make_zero(&mut output[..output_len.get() as usize]);
                        return;
                    }

                    _ => {}
                }
                // TODO: What value is returned?
                #[cfg(feature = "log")]
                slog::warn!(
                    self.logger,
                    "Unknown ROM command in KEY1 mode: {:016X}",
                    cmd.read_be::<u64>(0)
                );
                make_zero(&mut output[..output_len.get() as usize]);
            }

            Stage::Key2 => {
                #[cfg(feature = "log")]
                slog::trace!(self.logger, "KEY2: {:016X}", cmd.read_be::<u64>(0));
                match cmd[0] {
                    0xB7 => {
                        // if cmd.read_be::<u32>(4) & 0x00FF_FFFF == 0 {
                        let mut addr = cmd.read_be::<u32>(1) & self.rom_mask;
                        if addr < 0x8000 {
                            addr = 0x8000 | (addr & 0x1FF);
                        }
                        let page_start = addr & !0xFFF;
                        let page_end = page_start as u64 + 0x1000;
                        let mut start_i = 0;
                        while start_i < output_len.get() as usize {
                            let len = ((page_end - addr as u64) as usize)
                                .min(output_len.get() as usize - start_i);
                            self.contents
                                .read_slice(addr, &mut output[start_i..start_i + len]);
                            addr = page_start;
                            start_i += len;
                        }
                        return;
                        // }
                    }

                    0xB8 if cmd.read_be::<u64>(0) & 0x00FF_FFFF_FFFF_FFFF == 0 => {
                        let chip_id = self.chip_id;
                        for i in (0..output_len.get() as usize).step_by(4) {
                            output.write_le(i, chip_id);
                        }
                        return;
                    }

                    _ => {}
                }
                #[cfg(feature = "log")]
                slog::warn!(
                    self.logger,
                    "Unknown ROM command in KEY2 mode: {:016X}",
                    cmd.read_be::<u64>(0)
                );
                // self.stage = Stage::Invalid;
                make_zero(&mut output[..output_len.get() as usize]);
            } // Stage::Invalid => {
              //     #[cfg(feature = "log")]
              //     slog::warn!(
              //         self.logger,
              //         "Unknown ROM command after entering invalid state: {:016X}",
              //         cmd.read_be::<u64>(0)
              //     );
              //     make_zero(&mut output[..output_len.get() as usize]);
              // }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{super::RomDevice, Normal};
    use crate::{
        ds_slot::rom::key1,
        utils::{mem_prelude::*, BoxedByteSlice},
        Model,
    };

    fn encrypt_secure_area(contents: &mut BoxedByteSlice, game_code: u32) {
        let key_buf = key1::KeyBuffer::<false>::new_builtin_boxed::<2>(game_code);
        let level_3 = key_buf.level_3::<2>();
        let mut secure = [0u8; 0x800];
        secure[..8].copy_from_slice(b"encryObj");
        for (i, byte) in secure.iter_mut().enumerate().skip(8) {
            *byte = (i as u8).wrapping_mul(7).wrapping_add(3);
        }
        for i in (0..0x800).step_by(8) {
            let plain = [
                u32::from_le_bytes(secure[i..i + 4].try_into().unwrap()),
                u32::from_le_bytes(secure[i + 4..i + 8].try_into().unwrap()),
            ];
            let enc = level_3.encrypt_64_bit(plain);
            secure[i..i + 4].copy_from_slice(&enc[0].to_le_bytes());
            secure[i + 4..i + 8].copy_from_slice(&enc[1].to_le_bytes());
        }
        let first = [
            u32::from_le_bytes(secure[..4].try_into().unwrap()),
            u32::from_le_bytes(secure[4..8].try_into().unwrap()),
        ];
        let enc = key_buf.encrypt_64_bit(first);
        secure[..4].copy_from_slice(&enc[0].to_le_bytes());
        secure[4..8].copy_from_slice(&enc[1].to_le_bytes());
        contents[0x4000..0x4800].copy_from_slice(&secure);
    }

    #[test]
    fn direct_boot_decrypts_with_builtin_key_and_is_idempotent() {
        let game_code = u32::from_le_bytes(*b"IPKE");
        let mut contents = BoxedByteSlice::new_zeroed(0x8000);
        contents[..4].copy_from_slice(b"TEST");
        contents.write_le::<u32>(0x0C, game_code);
        contents.write_le::<u32>(0x20, 0x4000);
        encrypt_secure_area(&mut contents, game_code);

        #[cfg(not(feature = "log"))]
        let mut rom = Normal::new(Box::new(contents), None, Model::Ds).unwrap();
        #[cfg(feature = "log")]
        let mut rom = Normal::new(
            Box::new(contents),
            None,
            Model::Ds,
            slog::Logger::root(slog::Discard, slog::o!()),
        )
        .unwrap();

        RomDevice::setup(&mut rom, true).unwrap();

        let mut secure = [0u8; 0x800];
        rom.contents().read_slice(0x4000, &mut secure);
        assert_eq!(
            &secure[..8],
            &[0xFF, 0xDE, 0xFF, 0xE7, 0xFF, 0xDE, 0xFF, 0xE7]
        );
        for (i, byte) in secure.iter().enumerate().skip(8) {
            assert_eq!(*byte, (i as u8).wrapping_mul(7).wrapping_add(3));
        }

        RomDevice::setup(&mut rom, true).unwrap();
        let mut again = [0u8; 0x800];
        rom.contents().read_slice(0x4000, &mut again);
        assert_eq!(again, secure);
    }
}
