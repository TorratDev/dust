//! GPFIFO entry decoding, pushbuffer command header parsing, and engine class binding.

/// Known Tegra X1 / Maxwell GPU engine class IDs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum EngineClass {
    Maxwell3d = 0xB197,
    MaxwellCompute = 0xB1C0,
    KeplerI2m = 0xA140,
    Fermi2d = 0x902D,
    MaxwellDma = 0xB0B5,
}

impl EngineClass {
    pub fn from_u32(val: u32) -> Option<Self> {
        match val & 0xFFFF {
            0xB197 => Some(EngineClass::Maxwell3d),
            0xB1C0 => Some(EngineClass::MaxwellCompute),
            0xA140 => Some(EngineClass::KeplerI2m),
            0x902D => Some(EngineClass::Fermi2d),
            0xB0B5 => Some(EngineClass::MaxwellDma),
            _ => None,
        }
    }
}

/// 64-bit GPFIFO entry submitted to the host1x / nvhost channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpfifoEntry {
    pub gpu_va: u64,
    pub length_words: u32,
    pub is_sync: bool,
}

impl GpfifoEntry {
    /// Decodes a 64-bit GPFIFO entry word pair `(entry0, entry1)` or packed `u64`.
    pub fn decode(raw: u64) -> Self {
        let entry0 = raw as u32;
        let entry1 = (raw >> 32) as u32;
        let gpu_va = ((entry0 as u64) & 0xFFFF_FFFC) | (((entry1 as u64) & 0xFF) << 32);
        let length_words = (entry1 >> 10) & 0x1F_FFFF;
        let is_sync = (entry1 & (1 << 9)) != 0;
        GpfifoEntry {
            gpu_va,
            length_words,
            is_sync,
        }
    }

    /// Encodes a GPFIFO entry into a packed 64-bit value.
    pub fn encode(gpu_va: u64, length_words: u32, is_sync: bool) -> u64 {
        let entry0 = (gpu_va as u32) & 0xFFFF_FFFC;
        let entry1 = (((gpu_va >> 32) as u32) & 0xFF)
            | ((is_sync as u32) << 9)
            | ((length_words & 0x1F_FFFF) << 10);
        (entry0 as u64) | ((entry1 as u64) << 32)
    }
}

/// Pushbuffer command submission mode (bits 31:29 of command header).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandMode {
    /// Mode 1: Method increments by 1 for each data word.
    Increasing,
    /// Mode 3: Method stays constant for all data words.
    NonIncreasing,
    /// Mode 4: Single inline 13-bit data value in bits 28:16 (no trailing words).
    InlineData,
    /// Mode 5: Method increments once after the first word, then stays constant.
    OneInc,
}

/// Decoded pushbuffer command header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommandHeader {
    pub method: u16,
    pub subchannel: u8,
    pub count: u16,
    pub mode: CommandMode,
}

impl CommandHeader {
    pub fn decode(word: u32) -> Option<Self> {
        let sec_op = (word >> 29) & 0x7;
        let mode = match sec_op {
            1 => CommandMode::Increasing,
            3 => CommandMode::NonIncreasing,
            4 => CommandMode::InlineData,
            5 => CommandMode::OneInc,
            _ => return None,
        };
        let count = ((word >> 16) & 0x1FFF) as u16;
        let subchannel = ((word >> 13) & 0x7) as u8;
        let method = (word & 0x1FFF) as u16;
        Some(CommandHeader {
            method,
            subchannel,
            count,
            mode,
        })
    }

    pub fn encode(mode: CommandMode, subchannel: u8, method: u16, count: u16) -> u32 {
        let sec_op = match mode {
            CommandMode::Increasing => 1u32,
            CommandMode::NonIncreasing => 3u32,
            CommandMode::InlineData => 4u32,
            CommandMode::OneInc => 5u32,
        };
        (sec_op << 29)
            | (((count as u32) & 0x1FFF) << 16)
            | (((subchannel as u32) & 0x7) << 13)
            | ((method as u32) & 0x1FFF)
    }
}

/// A single decoded register write `(subchannel, method, value)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MethodWrite {
    pub subchannel: u8,
    pub method: u16,
    pub value: u32,
}

/// Decodes a pushbuffer slice of 32-bit words into a sequence of [`MethodWrite`]s.
pub fn decode_pushbuffer(words: &[u32]) -> Vec<MethodWrite> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < words.len() {
        let word = words[i];
        i += 1;
        if word == 0 {
            continue;
        }
        let Some(hdr) = CommandHeader::decode(word) else {
            continue;
        };
        match hdr.mode {
            CommandMode::InlineData => {
                out.push(MethodWrite {
                    subchannel: hdr.subchannel,
                    method: hdr.method,
                    value: hdr.count as u32,
                });
            }
            CommandMode::Increasing => {
                let n = (hdr.count as usize).min(words.len().saturating_sub(i));
                for k in 0..n {
                    out.push(MethodWrite {
                        subchannel: hdr.subchannel,
                        method: hdr.method.wrapping_add(k as u16),
                        value: words[i + k],
                    });
                }
                i += n;
            }
            CommandMode::NonIncreasing => {
                let n = (hdr.count as usize).min(words.len().saturating_sub(i));
                for k in 0..n {
                    out.push(MethodWrite {
                        subchannel: hdr.subchannel,
                        method: hdr.method,
                        value: words[i + k],
                    });
                }
                i += n;
            }
            CommandMode::OneInc => {
                let n = (hdr.count as usize).min(words.len().saturating_sub(i));
                for k in 0..n {
                    let m = if k == 0 {
                        hdr.method
                    } else {
                        hdr.method.wrapping_add(1)
                    };
                    out.push(MethodWrite {
                        subchannel: hdr.subchannel,
                        method: m,
                        value: words[i + k],
                    });
                }
                i += n;
            }
        }
    }
    out
}
