//! PICA200 GPU command list parser.

use crate::regs::{PicaRegs, PrimitiveMode};
use crate::shader::ShaderUnit;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DrawCall {
    pub indexed: bool,
    pub num_vertices: u32,
    pub first_vertex: u32,
    pub primitive: PrimitiveMode,
}

/// Processes a PICA200 command list (array of 32-bit little-endian words).
pub fn process_command_list(
    words: &[u32],
    regs: &mut PicaRegs,
    shader: &mut ShaderUnit,
    mut on_draw: impl FnMut(DrawCall),
    mut on_finalize: impl FnMut(),
) {
    let mut i = 0usize;
    while i + 1 < words.len() {
        let param0 = words[i];
        let header = words[i + 1];
        i += 2;

        let id = header & 0xFFFF;
        let mask = (header >> 16) & 0xF;
        let extra = ((header >> 20) & 0xFF) as usize;
        let consecutive = (header >> 31) != 0;

        let mut apply_reg = |reg_id: u32, val: u32| {
            regs.write_masked(reg_id, val, mask);
            shader.write_register(reg_id, regs.read(reg_id));

            match reg_id {
                // GPUREG_DRAWARRAYS
                0x022E => {
                    let num_vertices = regs.read(0x0228);
                    let first_vertex = regs.read(0x022A);
                    on_draw(DrawCall {
                        indexed: false,
                        num_vertices,
                        first_vertex,
                        primitive: regs.primitive_mode(),
                    });
                }
                // GPUREG_DRAWELEMENTS
                0x022F => {
                    let num_vertices = regs.read(0x0228);
                    let first_vertex = regs.read(0x022A);
                    on_draw(DrawCall {
                        indexed: true,
                        num_vertices,
                        first_vertex,
                        primitive: regs.primitive_mode(),
                    });
                }
                // GPUREG_FINALIZE
                0x023D => on_finalize(),
                _ => {}
            }
        };

        apply_reg(id, param0);

        for k in 0..extra {
            if i >= words.len() {
                break;
            }
            let val = words[i];
            i += 1;
            let reg_id = if consecutive { id + 1 + k as u32 } else { id };
            apply_reg(reg_id, val);
        }

        // PICA200 command packets are 8-byte (2-word) aligned: if `extra` is odd, skip 1 padding word.
        if (extra & 1) != 0 && i < words.len() {
            i += 1;
        }
    }
}
