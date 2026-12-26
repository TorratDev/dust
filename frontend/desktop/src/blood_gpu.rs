#![allow(dead_code)]
//! Decoder and replay descriptor helper for Blood's serialized `"DGPU"` v1 command stream.
//!
//! Keeps host `wgpu` rendering intact without per-frame GPU readback when
//! `dust-desktop` is compiled with `--features blood-core`.

pub const GPU_CMD_MAGIC: &[u8; 4] = b"DGPU";
pub const GPU_CMD_VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq)]
pub struct BloodGpuFrameHeader {
    pub width: u32,
    pub height: u32,
    pub frame_index: u64,
    pub cmd_count: u32,
    pub vertex_bytes_len: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum BloodGpuCmd {
    Clear([f32; 4]),
    SetShader { shader_id: u32, flags: u32 },
    DrawTris { first: u32, count: u32, base_vtx: u32, flags: u32 },
    Present(u32),
    Other(u32),
}

pub fn decode_gpu_cmd_frame(bytes: &[u8]) -> Option<(BloodGpuFrameHeader, Vec<BloodGpuCmd>)> {
    if bytes.len() < 32 || &bytes[0..4] != GPU_CMD_MAGIC {
        return None;
    }
    let ver = u32::from_le_bytes(bytes[4..8].try_into().ok()?);
    if ver != GPU_CMD_VERSION {
        return None;
    }
    let width = u32::from_le_bytes(bytes[8..12].try_into().ok()?);
    let height = u32::from_le_bytes(bytes[12..16].try_into().ok()?);
    let frame_index = u64::from_le_bytes(bytes[16..24].try_into().ok()?);
    let cmd_count = u32::from_le_bytes(bytes[24..28].try_into().ok()?);
    let vertex_bytes_len = u32::from_le_bytes(bytes[28..32].try_into().ok()?);

    let mut off = 32usize;
    let mut cmds = Vec::with_capacity(cmd_count as usize);
    for _ in 0..cmd_count {
        if off + 36 > bytes.len() {
            return None;
        }
        let kind = u32::from_le_bytes(bytes[off..off + 4].try_into().ok()?);
        let a0 = u32::from_le_bytes(bytes[off + 4..off + 8].try_into().ok()?);
        let a1 = u32::from_le_bytes(bytes[off + 8..off + 12].try_into().ok()?);
        let a2 = u32::from_le_bytes(bytes[off + 12..off + 16].try_into().ok()?);
        let a3 = u32::from_le_bytes(bytes[off + 16..off + 20].try_into().ok()?);
        let f0 = f32::from_bits(u32::from_le_bytes(bytes[off + 20..off + 24].try_into().ok()?));
        let f1 = f32::from_bits(u32::from_le_bytes(bytes[off + 24..off + 28].try_into().ok()?));
        let f2 = f32::from_bits(u32::from_le_bytes(bytes[off + 28..off + 32].try_into().ok()?));
        let f3 = f32::from_bits(u32::from_le_bytes(bytes[off + 32..off + 36].try_into().ok()?));
        off += 36;
        let cmd = match kind {
            1 => BloodGpuCmd::Clear([f0, f1, f2, f3]),
            2 => BloodGpuCmd::SetShader { shader_id: a0, flags: a1 },
            3 => BloodGpuCmd::DrawTris { first: a0, count: a1, base_vtx: a2, flags: a3 },
            4 => BloodGpuCmd::Present(a0),
            other => BloodGpuCmd::Other(other),
        };
        cmds.push(cmd);
    }

    Some((
        BloodGpuFrameHeader {
            width,
            height,
            frame_index,
            cmd_count,
            vertex_bytes_len,
        },
        cmds,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_roundtrip_clear_and_present() {
        let mut buf = Vec::new();
        buf.extend_from_slice(GPU_CMD_MAGIC);
        buf.extend_from_slice(&GPU_CMD_VERSION.to_le_bytes());
        buf.extend_from_slice(&1280u32.to_le_bytes());
        buf.extend_from_slice(&720u32.to_le_bytes());
        buf.extend_from_slice(&7u64.to_le_bytes());
        buf.extend_from_slice(&2u32.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes());
        // Cmd 0: Clear
        buf.extend_from_slice(&1u32.to_le_bytes());
        buf.extend_from_slice(&[0u8; 16]);
        for c in [0.0f32, 0.25, 0.5, 1.0] {
            buf.extend_from_slice(&c.to_bits().to_le_bytes());
        }
        // Cmd 1: Present
        buf.extend_from_slice(&4u32.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf.extend_from_slice(&[0u8; 28]);

        let (hdr, cmds) = decode_gpu_cmd_frame(&buf).expect("valid DGPU frame");
        assert_eq!(hdr.width, 1280);
        assert_eq!(hdr.height, 720);
        assert_eq!(hdr.frame_index, 7);
        assert_eq!(cmds.len(), 2);
        assert_eq!(cmds[0], BloodGpuCmd::Clear([0.0, 0.25, 0.5, 1.0]));
        assert_eq!(cmds[1], BloodGpuCmd::Present(0));
        assert!(decode_gpu_cmd_frame(b"BAD!").is_none());
    }
}
