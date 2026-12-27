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
    SetViewport {
        x: u32,
        y: u32,
        width: u32,
        height: u32,
    },
    SetShader {
        shader_id: u32,
        flags: u32,
    },
    DrawTris {
        first: u32,
        count: u32,
        /// `a2` slot (used for `texture_id` in `dust_common::GpuCmd.draw_tris`).
        base_vtx: u32,
        flags: u32,
    },
    Present(u32),
    Other(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BloodGpuViewport {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BloodGpuDrawCall {
    pub shader_id: Option<u32>,
    pub shader_flags: u32,
    pub first_vertex: u32,
    pub vertex_count: u32,
    /// `a2` slot (used for `texture_id` in `dust_common::GpuCmd.draw_tris`).
    pub base_vtx: u32,
    pub flags: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum BloodGpuPassOp {
    Clear([f32; 4]),
    SetViewport(BloodGpuViewport),
    SetShader { shader_id: u32, flags: u32 },
    DrawTris(BloodGpuDrawCall),
    Present { screen_index: u32 },
}

#[derive(Clone, Debug, PartialEq)]
pub struct BloodGpuReplayPass {
    pub width: u32,
    pub height: u32,
    pub frame_index: u64,
    pub vertex_bytes_len: u32,
    pub clear_color: Option<[f32; 4]>,
    pub viewport: BloodGpuViewport,
    pub shader_switches: usize,
    pub draw_calls: Vec<BloodGpuDrawCall>,
    pub present_count: usize,
    pub total_vertices: u64,
    pub ops: Vec<BloodGpuPassOp>,
    pub unknown_cmd_count: usize,
}

impl BloodGpuReplayPass {
    /// Build a `wgpu`-ready replay pass descriptor from a decoded DGPU frame.
    ///
    /// Redundant consecutive `SetShader` commands with matching `(shader_id, flags)`
    /// are kept in `ops` but do not increment `shader_switches`.
    pub fn from_decoded(header: &BloodGpuFrameHeader, cmds: &[BloodGpuCmd]) -> Self {
        let mut clear_color = None;
        let mut viewport = BloodGpuViewport {
            x: 0,
            y: 0,
            width: header.width,
            height: header.height,
        };
        let mut active_shader: Option<(u32, u32)> = None;
        let mut shader_switches = 0usize;
        let mut draw_calls = Vec::new();
        let mut present_count = 0usize;
        let mut total_vertices = 0u64;
        let mut unknown_cmd_count = 0usize;
        let mut ops = Vec::with_capacity(cmds.len());

        for cmd in cmds {
            match *cmd {
                BloodGpuCmd::Clear(color) => {
                    clear_color = Some(color);
                    ops.push(BloodGpuPassOp::Clear(color));
                }
                BloodGpuCmd::SetViewport {
                    x,
                    y,
                    width,
                    height,
                } => {
                    viewport = BloodGpuViewport {
                        x,
                        y,
                        width,
                        height,
                    };
                    ops.push(BloodGpuPassOp::SetViewport(viewport));
                }
                BloodGpuCmd::SetShader { shader_id, flags } => {
                    if active_shader != Some((shader_id, flags)) {
                        shader_switches += 1;
                        active_shader = Some((shader_id, flags));
                    }
                    ops.push(BloodGpuPassOp::SetShader { shader_id, flags });
                }
                BloodGpuCmd::DrawTris {
                    first,
                    count,
                    base_vtx,
                    flags,
                } => {
                    let (shader_id, shader_flags) = match active_shader {
                        Some((id, sf)) => (Some(id), sf),
                        None => (None, 0),
                    };
                    let draw = BloodGpuDrawCall {
                        shader_id,
                        shader_flags,
                        first_vertex: first,
                        vertex_count: count,
                        base_vtx,
                        flags,
                    };
                    total_vertices += u64::from(count);
                    draw_calls.push(draw);
                    ops.push(BloodGpuPassOp::DrawTris(draw));
                }
                BloodGpuCmd::Present(screen_index) => {
                    present_count += 1;
                    ops.push(BloodGpuPassOp::Present { screen_index });
                }
                BloodGpuCmd::Other(_) => {
                    unknown_cmd_count += 1;
                }
            }
        }

        Self {
            width: header.width,
            height: header.height,
            frame_index: header.frame_index,
            vertex_bytes_len: header.vertex_bytes_len,
            clear_color,
            viewport,
            shader_switches,
            draw_calls,
            present_count,
            total_vertices,
            ops,
            unknown_cmd_count,
        }
    }

    pub fn has_present(&self) -> bool {
        self.present_count > 0
    }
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

    let cmd_bytes_len = (cmd_count as usize).checked_mul(36)?;
    let payload_len = cmd_bytes_len.checked_add(vertex_bytes_len as usize)?;
    let total_len = 32usize.checked_add(payload_len)?;
    if bytes.len() < total_len {
        return None;
    }

    let mut off = 32usize;
    let mut cmds = Vec::with_capacity(cmd_count as usize);
    for _ in 0..cmd_count {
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
        // Wire discriminants match `dust_common::GpuCmdKind::to_u32`.
        let cmd = match kind {
            0 => BloodGpuCmd::Clear([f0, f1, f2, f3]),
            1 => BloodGpuCmd::SetViewport {
                x: a0,
                y: a1,
                width: a2,
                height: a3,
            },
            2 => BloodGpuCmd::SetShader {
                shader_id: a0,
                flags: a1,
            },
            3 => BloodGpuCmd::DrawTris {
                first: a0,
                count: a1,
                base_vtx: a2,
                flags: a3,
            },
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

/// Decode a serialized `"DGPU"` v1 frame and summarize it into a `wgpu`-ready replay descriptor.
pub fn replay_frame_summary(bytes: &[u8]) -> Option<BloodGpuReplayPass> {
    let (header, cmds) = decode_gpu_cmd_frame(bytes)?;
    Some(BloodGpuReplayPass::from_decoded(&header, &cmds))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push_cmd(buf: &mut Vec<u8>, kind: u32, args: [u32; 4], floats: [f32; 4]) {
        buf.extend_from_slice(&kind.to_le_bytes());
        for a in args {
            buf.extend_from_slice(&a.to_le_bytes());
        }
        for f in floats {
            buf.extend_from_slice(&f.to_bits().to_le_bytes());
        }
    }

    fn build_frame(
        width: u32,
        height: u32,
        frame_index: u64,
        cmds: &[(u32, [u32; 4], [f32; 4])],
        vertex_bytes: &[u8],
    ) -> Vec<u8> {
        let mut buf = Vec::new();
        buf.extend_from_slice(GPU_CMD_MAGIC);
        buf.extend_from_slice(&GPU_CMD_VERSION.to_le_bytes());
        buf.extend_from_slice(&width.to_le_bytes());
        buf.extend_from_slice(&height.to_le_bytes());
        buf.extend_from_slice(&frame_index.to_le_bytes());
        buf.extend_from_slice(&(cmds.len() as u32).to_le_bytes());
        buf.extend_from_slice(&(vertex_bytes.len() as u32).to_le_bytes());
        for &(kind, args, floats) in cmds {
            push_cmd(&mut buf, kind, args, floats);
        }
        buf.extend_from_slice(vertex_bytes);
        buf
    }

    #[test]
    fn decode_roundtrip_clear_and_present() {
        let buf = build_frame(
            1280,
            720,
            7,
            &[
                (0, [0; 4], [0.0, 0.25, 0.5, 1.0]),
                (4, [0, 0, 0, 0], [0.0; 4]),
            ],
            &[],
        );

        let (hdr, cmds) = decode_gpu_cmd_frame(&buf).expect("valid DGPU frame");
        assert_eq!(hdr.width, 1280);
        assert_eq!(hdr.height, 720);
        assert_eq!(hdr.frame_index, 7);
        assert_eq!(cmds.len(), 2);
        assert_eq!(cmds[0], BloodGpuCmd::Clear([0.0, 0.25, 0.5, 1.0]));
        assert_eq!(cmds[1], BloodGpuCmd::Present(0));
    }

    #[test]
    fn replay_frame_summary_full_pass() {
        let vtx = [0xAAu8; 48];
        let buf = build_frame(
            400,
            240,
            120,
            &[
                (0, [0; 4], [0.1, 0.2, 0.3, 1.0]),
                (1, [0, 0, 400, 240], [0.0; 4]),
                (2, [42, 1, 0, 0], [0.0; 4]),
                (3, [0, 36, 3, 7], [0.0; 4]),
                // Redundant shader bind should not bump shader_switches.
                (2, [42, 1, 0, 0], [0.0; 4]),
                (3, [36, 12, 5, 0], [0.0; 4]),
                (2, [99, 0, 0, 0], [0.0; 4]),
                (3, [0, 6, 0, 2], [0.0; 4]),
                (4, [0, 0, 0, 0], [0.0; 4]),
                (4, [1, 0, 0, 0], [0.0; 4]),
            ],
            &vtx,
        );

        let pass = replay_frame_summary(&buf).expect("valid DGPU replay pass");
        assert_eq!(pass.width, 400);
        assert_eq!(pass.height, 240);
        assert_eq!(pass.frame_index, 120);
        assert_eq!(pass.vertex_bytes_len, 48);
        assert_eq!(pass.clear_color, Some([0.1, 0.2, 0.3, 1.0]));
        assert_eq!(
            pass.viewport,
            BloodGpuViewport {
                x: 0,
                y: 0,
                width: 400,
                height: 240,
            }
        );
        assert_eq!(pass.shader_switches, 2);
        assert_eq!(pass.draw_calls.len(), 3);
        assert_eq!(
            pass.draw_calls[0],
            BloodGpuDrawCall {
                shader_id: Some(42),
                shader_flags: 1,
                first_vertex: 0,
                vertex_count: 36,
                base_vtx: 3,
                flags: 7,
            }
        );
        assert_eq!(
            pass.draw_calls[2],
            BloodGpuDrawCall {
                shader_id: Some(99),
                shader_flags: 0,
                first_vertex: 0,
                vertex_count: 6,
                base_vtx: 0,
                flags: 2,
            }
        );
        assert_eq!(pass.total_vertices, 54);
        assert_eq!(pass.present_count, 2);
        assert!(pass.has_present());
        assert_eq!(pass.unknown_cmd_count, 0);
        assert_eq!(pass.ops.len(), 10);
        assert_eq!(
            pass.ops.last(),
            Some(&BloodGpuPassOp::Present { screen_index: 1 })
        );
    }

    #[test]
    fn replay_frame_summary_draw_without_shader_and_unknown_cmd() {
        let buf = build_frame(
            1280,
            720,
            1,
            &[
                (3, [4, 9, 0, 1], [0.0; 4]),
                (77, [0; 4], [0.0; 4]),
            ],
            &[],
        );

        let pass = replay_frame_summary(&buf).expect("valid DGPU frame");
        assert_eq!(pass.clear_color, None);
        assert_eq!(pass.shader_switches, 0);
        assert_eq!(pass.draw_calls.len(), 1);
        assert_eq!(pass.draw_calls[0].shader_id, None);
        assert_eq!(pass.total_vertices, 9);
        assert_eq!(pass.present_count, 0);
        assert!(!pass.has_present());
        assert_eq!(pass.unknown_cmd_count, 1);
        assert_eq!(pass.ops.len(), 1);
    }

    #[test]
    fn replay_frame_summary_empty_frame() {
        let buf = build_frame(256, 384, 0, &[], &[]);
        let pass = replay_frame_summary(&buf).expect("valid empty DGPU frame");
        assert_eq!(pass.clear_color, None);
        assert_eq!(
            pass.viewport,
            BloodGpuViewport {
                x: 0,
                y: 0,
                width: 256,
                height: 384,
            }
        );
        assert_eq!(pass.shader_switches, 0);
        assert!(pass.draw_calls.is_empty());
        assert_eq!(pass.total_vertices, 0);
        assert_eq!(pass.present_count, 0);
        assert!(!pass.has_present());
        assert!(pass.ops.is_empty());
    }

    #[test]
    fn decode_rejects_invalid_frames() {
        assert!(decode_gpu_cmd_frame(b"").is_none());
        assert!(decode_gpu_cmd_frame(b"BAD!").is_none());
        assert!(replay_frame_summary(&[0u8; 31]).is_none());

        // Wrong version.
        let mut wrong_ver = build_frame(1280, 720, 0, &[], &[]);
        wrong_ver[4..8].copy_from_slice(&2u32.to_le_bytes());
        assert!(replay_frame_summary(&wrong_ver).is_none());

        // Truncated command payload.
        let mut trunc_cmd = build_frame(
            1280,
            720,
            0,
            &[(0, [0; 4], [0.0; 4])],
            &[],
        );
        trunc_cmd.pop();
        assert!(replay_frame_summary(&trunc_cmd).is_none());

        // Truncated trailing vertex payload.
        let mut trunc_vtx = build_frame(1280, 720, 0, &[], &[1u8; 16]);
        trunc_vtx.truncate(trunc_vtx.len() - 4);
        assert!(replay_frame_summary(&trunc_vtx).is_none());

        // Huge cmd_count overflow check.
        let mut overflow = build_frame(1280, 720, 0, &[], &[]);
        overflow[24..28].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(replay_frame_summary(&overflow).is_none());
    }
}
