use crate::ResultCode;
use std::collections::HashMap;

/// 3DS Horizon IPC command header (`cmdbuf[0]`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CtrCommandHeader(pub u32);

impl CtrCommandHeader {
    pub fn new(command_id: u16, normal_params: u8, translate_params: u8) -> Self {
        let raw = ((command_id as u32) << 16)
            | (((normal_params as u32) & 0x3F) << 6)
            | ((translate_params as u32) & 0x3F);
        CtrCommandHeader(raw)
    }

    #[inline]
    pub const fn command_id(self) -> u16 {
        (self.0 >> 16) as u16
    }

    #[inline]
    pub const fn normal_params(self) -> usize {
        ((self.0 >> 6) & 0x3F) as usize
    }

    #[inline]
    pub const fn translate_params(self) -> usize {
        (self.0 & 0x3F) as usize
    }

    /// Standard 3DS reply header (`command_id`, `1` result word + extra normal words, `translate`).
    pub fn reply(command_id: u16, extra_normal_words: u8, translate_params: u8) -> Self {
        Self::new(command_id, 1 + extra_normal_words, translate_params)
    }
}

/// 3DS 64-word TLS IPC command buffer (`0x100` bytes).
#[derive(Clone, Debug)]
pub struct CtrIpcBuffer {
    pub words: [u32; 64],
}

impl Default for CtrIpcBuffer {
    fn default() -> Self {
        CtrIpcBuffer { words: [0; 64] }
    }
}

impl CtrIpcBuffer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_bytes(bytes: &[u8]) -> Self {
        let mut buf = Self::new();
        for (i, chunk) in bytes.chunks_exact(4).take(64).enumerate() {
            buf.words[i] = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        }
        buf
    }

    pub fn to_bytes(&self) -> [u8; 256] {
        let mut out = [0u8; 256];
        for (i, &w) in self.words.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
        }
        out
    }

    pub fn header(&self) -> CtrCommandHeader {
        CtrCommandHeader(self.words[0])
    }

    pub fn set_header(&mut self, header: CtrCommandHeader) {
        self.words[0] = header.0;
    }

    pub fn write_request(&mut self, command_id: u16, normal: &[u32], translate: &[u32]) {
        self.words.fill(0);
        self.words[0] =
            CtrCommandHeader::new(command_id, normal.len() as u8, translate.len() as u8).0;
        let n_end = (1 + normal.len()).min(64);
        let n_copy = n_end - 1;
        self.words[1..n_end].copy_from_slice(&normal[..n_copy]);
        let t_start = n_end;
        let t_end = (t_start + translate.len()).min(64);
        let t_copy = t_end - t_start;
        self.words[t_start..t_end].copy_from_slice(&translate[..t_copy]);
    }

    pub fn read_normal_params(&self) -> &[u32] {
        let n = self.header().normal_params();
        let end = (1 + n).min(64);
        &self.words[1..end]
    }

    pub fn read_translate_params(&self) -> &[u32] {
        let h = self.header();
        let start = (1 + h.normal_params()).min(64);
        let end = (start + h.translate_params()).min(64);
        &self.words[start..end]
    }

    pub fn write_reply(&mut self, command_id: u16, result: ResultCode, extra_normal: &[u32], translate: &[u32]) {
        self.words.fill(0);
        self.words[0] =
            CtrCommandHeader::reply(command_id, extra_normal.len() as u8, translate.len() as u8).0;
        self.words[1] = result.0;
        let n_end = (2 + extra_normal.len()).min(64);
        let n_copy = n_end - 2;
        self.words[2..n_end].copy_from_slice(&extra_normal[..n_copy]);
        let t_start = n_end;
        let t_end = (t_start + translate.len()).min(64);
        let t_copy = t_end - t_start;
        self.words[t_start..t_end].copy_from_slice(&translate[..t_copy]);
    }

    pub fn result_code(&self) -> ResultCode {
        ResultCode(self.words[1])
    }
}

/// Switch HIPC packet header (first 2 `u32` words of the TLS IPC buffer).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HipcHeader {
    pub ty: u16,
    pub num_send_statics: u8,
    pub num_send_buffers: u8,
    pub num_recv_buffers: u8,
    pub num_exch_buffers: u8,
    pub data_words: u16,
    pub num_recv_statics: u8,
    pub has_special_header: bool,
}

impl HipcHeader {
    pub fn from_words(w0: u32, w1: u32) -> Self {
        HipcHeader {
            ty: (w0 & 0xFFFF) as u16,
            num_send_statics: ((w0 >> 16) & 0xF) as u8,
            num_send_buffers: ((w0 >> 20) & 0xF) as u8,
            num_recv_buffers: ((w0 >> 24) & 0xF) as u8,
            num_exch_buffers: ((w0 >> 28) & 0xF) as u8,
            data_words: (w1 & 0x3FF) as u16,
            num_recv_statics: ((w1 >> 10) & 0xF) as u8,
            has_special_header: ((w1 >> 31) & 1) != 0,
        }
    }

    pub fn to_words(self) -> [u32; 2] {
        let w0 = (self.ty as u32)
            | (((self.num_send_statics as u32) & 0xF) << 16)
            | (((self.num_send_buffers as u32) & 0xF) << 20)
            | (((self.num_recv_buffers as u32) & 0xF) << 24)
            | (((self.num_exch_buffers as u32) & 0xF) << 28);
        let w1 = ((self.data_words as u32) & 0x3FF)
            | (((self.num_recv_statics as u32) & 0xF) << 10)
            | ((self.has_special_header as u32) << 31);
        [w0, w1]
    }
}

pub const CMIF_IN_MAGIC: u32 = u32::from_le_bytes(*b"SFCI");
pub const CMIF_OUT_MAGIC: u32 = u32::from_le_bytes(*b"SFCO");

/// Switch CMIF request header (16 bytes, 16-byte aligned inside HIPC data payload).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CmifInHeader {
    pub magic: u32,
    pub version: u32,
    pub command_id: u32,
    pub token: u32,
}

/// Switch CMIF response header (16 bytes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CmifOutHeader {
    pub magic: u32,
    pub version: u32,
    pub result: ResultCode,
    pub token: u32,
}

/// Switch 256-byte TLS IPC buffer with HIPC + CMIF framing helpers.
#[derive(Clone, Debug)]
pub struct NxIpcBuffer {
    pub bytes: [u8; 256],
}

impl Default for NxIpcBuffer {
    fn default() -> Self {
        NxIpcBuffer { bytes: [0; 256] }
    }
}

impl NxIpcBuffer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn read_word(&self, word_idx: usize) -> u32 {
        let off = word_idx * 4;
        u32::from_le_bytes(self.bytes[off..off + 4].try_into().unwrap())
    }

    pub fn write_word(&mut self, word_idx: usize, val: u32) {
        let off = word_idx * 4;
        self.bytes[off..off + 4].copy_from_slice(&val.to_le_bytes());
    }

    pub fn hipc_header(&self) -> HipcHeader {
        HipcHeader::from_words(self.read_word(0), self.read_word(1))
    }

    /// Writes a CMIF request (`SFCI`) with optional raw payload bytes.
    pub fn write_cmif_request(&mut self, command_id: u32, payload: &[u8]) {
        self.bytes.fill(0);
        // 2 words HIPC header -> 8 bytes -> padded to 16 bytes (word 4) for CMIF alignment,
        // plus 4 words CMIF header + payload words, plus 2 words tail padding.
        let payload_words = payload.len().div_ceil(4);
        let data_words = (2 + 4 + payload_words + 2) as u16;
        let hipc = HipcHeader {
            ty: 4, // Request
            data_words,
            ..Default::default()
        };
        let [w0, w1] = hipc.to_words();
        self.write_word(0, w0);
        self.write_word(1, w1);

        // 16-byte aligned CMIF header at byte offset 16 (word 4).
        self.write_word(4, CMIF_IN_MAGIC);
        self.write_word(5, 0);
        self.write_word(6, command_id);
        self.write_word(7, 0);

        let payload_start = 32;
        let copy_len = payload.len().min(256 - payload_start);
        self.bytes[payload_start..payload_start + copy_len].copy_from_slice(&payload[..copy_len]);
    }

    /// Reads the CMIF request header and payload slice from the HIPC buffer.
    pub fn read_cmif_request(&self) -> Option<(CmifInHeader, &[u8])> {
        let hipc = self.hipc_header();
        let mut word_offset = 2usize;
        if hipc.has_special_header {
            let special = self.read_word(word_offset);
            word_offset += 1;
            let copy_handles = ((special >> 1) & 0xF) as usize;
            let move_handles = ((special >> 5) & 0xF) as usize;
            if (special & 1) != 0 {
                word_offset += 2; // PID
            }
            word_offset += copy_handles + move_handles;
        }
        word_offset += hipc.num_send_statics as usize * 2;
        word_offset += (hipc.num_send_buffers as usize
            + hipc.num_recv_buffers as usize
            + hipc.num_exch_buffers as usize)
            * 3;
        // Align to 16 bytes (4 words).
        let cmif_word = (word_offset + 3) & !3;
        if cmif_word + 4 > 64 {
            return None;
        }
        let magic = self.read_word(cmif_word);
        if magic != CMIF_IN_MAGIC {
            return None;
        }
        let header = CmifInHeader {
            magic,
            version: self.read_word(cmif_word + 1),
            command_id: self.read_word(cmif_word + 2),
            token: self.read_word(cmif_word + 3),
        };
        let payload_byte_start = (cmif_word + 4) * 4;
        Some((header, &self.bytes[payload_byte_start..]))
    }

    /// Writes a CMIF response (`SFCO`) with optional raw payload bytes.
    pub fn write_cmif_response(&mut self, result: ResultCode, payload: &[u8]) {
        self.bytes.fill(0);
        let payload_words = payload.len().div_ceil(4);
        let data_words = (2 + 4 + payload_words + 2) as u16;
        let hipc = HipcHeader {
            ty: 0,
            data_words,
            ..Default::default()
        };
        let [w0, w1] = hipc.to_words();
        self.write_word(0, w0);
        self.write_word(1, w1);

        self.write_word(4, CMIF_OUT_MAGIC);
        self.write_word(5, 0);
        self.write_word(6, result.0);
        self.write_word(7, 0);

        let payload_start = 32;
        let copy_len = payload.len().min(256 - payload_start);
        self.bytes[payload_start..payload_start + copy_len].copy_from_slice(&payload[..copy_len]);
    }

    pub fn read_cmif_response(&self) -> Option<(CmifOutHeader, &[u8])> {
        let magic = self.read_word(4);
        if magic != CMIF_OUT_MAGIC {
            return None;
        }
        let header = CmifOutHeader {
            magic,
            version: self.read_word(5),
            result: ResultCode(self.read_word(6)),
            token: self.read_word(7),
        };
        Some((header, &self.bytes[32..]))
    }
}

/// Handler for a single named HLE Horizon service.
pub trait ServiceHandler: Send {
    fn service_name(&self) -> &str;
    fn handle_ctr(&mut self, _buf: &mut CtrIpcBuffer) -> ResultCode {
        ResultCode::ERR_NOT_IMPLEMENTED
    }
    fn handle_nx(&mut self, _buf: &mut NxIpcBuffer) -> ResultCode {
        ResultCode::ERR_NOT_IMPLEMENTED
    }
}

/// Registry mapping Horizon service names (up to 8 bytes) to handlers.
pub trait ServiceRegistry {
    fn register(&mut self, handler: Box<dyn ServiceHandler>);
    fn get_mut(&mut self, name: &str) -> Option<&mut (dyn ServiceHandler + '_)>;
    fn has_service(&self, name: &str) -> bool;
}

/// Default `HashMap`-backed [`ServiceRegistry`] implementation.
#[derive(Default)]
pub struct HashMapServiceRegistry {
    services: HashMap<String, Box<dyn ServiceHandler>>,
}

impl HashMapServiceRegistry {
    pub fn new() -> Self {
        Self::default()
    }
}

impl ServiceRegistry for HashMapServiceRegistry {
    fn register(&mut self, handler: Box<dyn ServiceHandler>) {
        self.services
            .insert(handler.service_name().to_owned(), handler);
    }

    fn get_mut(&mut self, name: &str) -> Option<&mut (dyn ServiceHandler + '_)> {
        match self.services.get_mut(name) {
            Some(b) => Some(&mut **b),
            None => None,
        }
    }

    fn has_service(&self, name: &str) -> bool {
        self.services.contains_key(name)
    }
}
