use super::key1_table::KEY1_TABLE;
use crate::{cpu::arm7, utils::mem_prelude::*};

#[derive(Clone)]
pub struct KeyBuffer<const LEVEL_3: bool> {
    key_buf: [u32; 0x412],
    key_code: [u32; 3],
}

impl<const LEVEL_3: bool> KeyBuffer<LEVEL_3> {
    pub fn new_boxed<const MODULO: usize>(
        id_code: u32,
        arm7_bios: &Bytes<{ arm7::BIOS_SIZE }>,
    ) -> Box<Self> {
        let mut key_buf = [0; 0x412];
        for (i, word) in key_buf.iter_mut().enumerate() {
            *word = arm7_bios.read_le(0x30 + (i << 2));
        }
        Self::from_key_buf::<MODULO>(id_code, key_buf)
    }

    pub fn new_builtin_boxed<const MODULO: usize>(id_code: u32) -> Box<Self> {
        Self::from_key_buf::<MODULO>(id_code, KEY1_TABLE)
    }

    fn from_key_buf<const MODULO: usize>(id_code: u32, key_buf: [u32; 0x412]) -> Box<Self> {
        let mut result = Box::new(Self {
            key_buf,
            key_code: [id_code, id_code >> 1, id_code << 1],
        });
        result.apply_key_code::<MODULO>();
        result.apply_key_code::<MODULO>();
        result
    }

    pub fn encrypt_64_bit(&self, [mut y, mut x]: [u32; 2]) -> [u32; 2] {
        for i in 0..0x10 {
            let z = x ^ self.key_buf[i];
            x = (self.key_buf[0x12 + (z >> 24) as usize]
                .wrapping_add(self.key_buf[0x112 + (z >> 16 & 0xFF) as usize])
                ^ self.key_buf[0x212 + (z >> 8 & 0xFF) as usize])
                .wrapping_add(self.key_buf[0x312 + (z & 0xFF) as usize])
                ^ y;
            y = z;
        }
        [x ^ self.key_buf[0x10], y ^ self.key_buf[0x11]]
    }

    pub fn decrypt_64_bit(&self, [mut y, mut x]: [u32; 2]) -> [u32; 2] {
        for i in (2..0x12).rev() {
            let z = x ^ self.key_buf[i];
            x = (self.key_buf[0x12 + (z >> 24) as usize]
                .wrapping_add(self.key_buf[0x112 + (z >> 16 & 0xFF) as usize])
                ^ self.key_buf[0x212 + (z >> 8 & 0xFF) as usize])
                .wrapping_add(self.key_buf[0x312 + (z & 0xFF) as usize])
                ^ y;
            y = z;
        }
        [x ^ self.key_buf[1], y ^ self.key_buf[0]]
    }

    fn apply_key_code<const MODULO: usize>(&mut self) {
        let mut scratch = self.encrypt_64_bit([self.key_code[1], self.key_code[2]]);
        self.key_code[1] = scratch[0];
        self.key_code[2] = scratch[1];
        scratch = self.encrypt_64_bit([self.key_code[0], self.key_code[1]]);
        self.key_code[0] = scratch[0];
        self.key_code[1] = scratch[1];
        scratch = [0, 0];
        for i in 0..0x12 {
            self.key_buf[i] ^= self.key_code[i % MODULO].swap_bytes();
        }
        for i in (0..0x412).step_by(2) {
            scratch = self.encrypt_64_bit(scratch);
            self.key_buf[i] = scratch[1];
            self.key_buf[i + 1] = scratch[0];
        }
    }
}

impl KeyBuffer<false> {
    pub fn level_3<const MODULO: usize>(&self) -> KeyBuffer<true> {
        let mut result = KeyBuffer {
            key_buf: self.key_buf,
            key_code: self.key_code,
        };
        result.key_code[1] <<= 1;
        result.key_code[2] >>= 1;
        result.apply_key_code::<MODULO>();
        result
    }
}

#[cfg(test)]
mod tests {
    use super::KeyBuffer;

    #[test]
    fn builtin_key_decrypts_heartgold_secure_id() {
        let key_buf = KeyBuffer::<false>::new_builtin_boxed::<2>(0x454B_5049);
        let level_3 = key_buf.level_3::<2>();
        let first = key_buf.decrypt_64_bit([0x8591_94E5, 0x3B52_20D6]);
        assert_eq!(
            level_3.decrypt_64_bit(first),
            [0x7263_6E65, 0x6A62_4F79] // "encryObj"
        );
    }
}
