//! Maxwell SASS 64-bit instruction decoder -> IR -> WGSL translator.

use crate::regs::ShaderStage;
use ahash::AHasher;
use std::fmt::Write as _;
use std::hash::{Hash, Hasher};

/// Typed shader IR operation decoded from Maxwell SASS instructions.
#[derive(Clone, Debug, PartialEq)]
pub enum IrOp {
    Mov { dst: u8, src: u8 },
    MovImm { dst: u8, imm_bits: u32 },
    FAdd { dst: u8, a: u8, b: u8 },
    FMul { dst: u8, a: u8, b: u8 },
    FFma { dst: u8, a: u8, b: u8, c: u8 },
    IAdd { dst: u8, a: u8, b: u8 },
    /// Load from constant buffer `c[slot][offset]`.
    Ldc { dst: u8, slot: u8, offset: u16 },
    /// Attribute load (vertex input or fragment varying).
    Ald { dst: u8, attr_offset: u16 },
    /// Attribute store (vertex output).
    Ast { attr_offset: u16, src: u8 },
    /// Texture sample.
    Tex { dst: u8, coord: u8, tex_idx: u8 },
    /// Predicate select.
    Sel { dst: u8, a: u8, b: u8, pred: u8 },
    /// Return / Exit shader.
    Exit,
    /// Unrecognized / NOP instruction.
    Nop,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ShaderIr {
    pub stage: ShaderStage,
    pub ops: Vec<IrOp>,
}

#[derive(Clone, Debug)]
pub struct ShaderProgram {
    pub stage: ShaderStage,
    pub hash: u64,
    pub ir: ShaderIr,
    pub wgsl: String,
}

/// Decodes a slice of 64-bit Maxwell SASS instruction words into [`ShaderIr`].
///
/// Maxwell SASS packs 3 scheduling control words + 3 instruction words per 32-byte group,
/// or raw 64-bit instruction words in simplified/synthetic streams. We skip scheduling words
/// when an instruction matches the control-word pattern or decode each 64-bit word directly.
pub fn decode_sass_to_ir(stage: ShaderStage, words: &[u64]) -> ShaderIr {
    let mut ops = Vec::with_capacity(words.len());
    for &insn in words {
        if insn == 0 || insn == 0x50B0_0000_0000_70F0 {
            ops.push(IrOp::Nop);
            continue;
        }
        let op = decode_single_sass(insn);
        let is_exit = matches!(op, IrOp::Exit);
        ops.push(op);
        if is_exit {
            break;
        }
    }
    ShaderIr { stage, ops }
}

fn decode_single_sass(insn: u64) -> IrOp {
    let top16 = ((insn >> 48) & 0xFFFF) as u16;
    let dst = (insn & 0xFF) as u8;
    let src_a = ((insn >> 8) & 0xFF) as u8;
    let src_b = ((insn >> 20) & 0xFF) as u8;
    let src_c = ((insn >> 39) & 0xFF) as u8;

    // Maxwell SASS opcode families (bits 63:48)
    match top16 & 0xFFF0 {
        0xE300 => IrOp::Exit,                                   // EXIT
        0x5C90 | 0x4C90 => IrOp::Mov { dst, src: src_b },       // MOV
        0xF0C0 => IrOp::MovImm {                                // MOV32I
            dst,
            imm_bits: ((insn >> 20) & 0xFFFF_FFFF) as u32,
        },
        0x5C50 | 0x5C60 => IrOp::FAdd { dst, a: src_a, b: src_b }, // FADD
        0x5C70 => IrOp::FMul { dst, a: src_a, b: src_b },          // FMUL
        0x5980 | 0x59A0 => IrOp::FFma {                            // FFMA
            dst,
            a: src_a,
            b: src_b,
            c: src_c,
        },
        0x5C00 | 0x5C10 => IrOp::IAdd { dst, a: src_a, b: src_b }, // IADD
        0xEF90 => IrOp::Ldc {                                      // LDC
            dst,
            slot: ((insn >> 36) & 0x1F) as u8,
            offset: ((insn >> 20) & 0xFFFF) as u16,
        },
        0xEFD0 => IrOp::Ald {                                      // ALD
            dst,
            attr_offset: ((insn >> 20) & 0x3FF) as u16,
        },
        0xEFF0 => IrOp::Ast {                                      // AST
            attr_offset: ((insn >> 20) & 0x3FF) as u16,
            src: dst,
        },
        0xC030 => IrOp::Tex {                                      // TEX
            dst,
            coord: src_a,
            tex_idx: ((insn >> 36) & 0x1F) as u8,
        },
        0x5CA0 => IrOp::Sel {                                      // SEL
            dst,
            a: src_a,
            b: src_b,
            pred: ((insn >> 39) & 0x7) as u8,
        },
        _ => IrOp::Nop,
    }
}

/// Translates [`ShaderIr`] into WGSL source code.
pub fn ir_to_wgsl(ir: &ShaderIr) -> String {
    let mut wgsl = String::with_capacity(2048);
    match ir.stage {
        ShaderStage::Vertex => {
            wgsl.push_str(
                "struct VsIn {\n\
                 \x20 @location(0) pos: vec4<f32>,\n\
                 \x20 @location(1) color: vec4<f32>,\n\
                 };\n\
                 struct VsOut {\n\
                 \x20 @builtin(position) pos: vec4<f32>,\n\
                 \x20 @location(0) color: vec4<f32>,\n\
                 };\n\
                 @vertex\n\
                 fn vs_main(in: VsIn) -> VsOut {\n\
                 \x20 var r: array<u32, 32>;\n\
                 \x20 var out: VsOut;\n\
                 \x20 out.pos = in.pos;\n\
                 \x20 out.color = in.color;\n",
            );
        }
        ShaderStage::Fragment => {
            wgsl.push_str(
                "struct FsIn {\n\
                 \x20 @location(0) color: vec4<f32>,\n\
                 };\n\
                 @fragment\n\
                 fn fs_main(in: FsIn) -> @location(0) vec4<f32> {\n\
                 \x20 var r: array<u32, 32>;\n\
                 \x20 var out_color: vec4<f32> = in.color;\n",
            );
        }
        ShaderStage::Compute => {
            wgsl.push_str(
                "@compute @workgroup_size(1)\n\
                 fn cs_main() {\n\
                 \x20 var r: array<u32, 32>;\n",
            );
        }
    }

    for op in &ir.ops {
        let reg = |idx: u8| -> usize { (idx as usize) & 31 };
        match *op {
            IrOp::Mov { dst, src } => {
                if dst != 255 && src != 255 {
                    let _ = write!(wgsl, "  r[{}] = r[{}];\n", reg(dst), reg(src));
                }
            }
            IrOp::MovImm { dst, imm_bits } => {
                if dst != 255 {
                    let _ = write!(wgsl, "  r[{}] = 0x{imm_bits:08x}u;\n", reg(dst));
                }
            }
            IrOp::FAdd { dst, a, b } => {
                if dst != 255 {
                    let _ = write!(
                        wgsl,
                        "  r[{0}] = bitcast<u32>(bitcast<f32>(r[{1}]) + bitcast<f32>(r[{2}]));\n",
                        reg(dst),
                        reg(a),
                        reg(b)
                    );
                }
            }
            IrOp::FMul { dst, a, b } => {
                if dst != 255 {
                    let _ = write!(
                        wgsl,
                        "  r[{0}] = bitcast<u32>(bitcast<f32>(r[{1}]) * bitcast<f32>(r[{2}]));\n",
                        reg(dst),
                        reg(a),
                        reg(b)
                    );
                }
            }
            IrOp::FFma { dst, a, b, c } => {
                if dst != 255 {
                    let _ = write!(
                        wgsl,
                        "  r[{0}] = bitcast<u32>(fma(bitcast<f32>(r[{1}]), bitcast<f32>(r[{2}]), bitcast<f32>(r[{3}])));\n",
                        reg(dst),
                        reg(a),
                        reg(b),
                        reg(c)
                    );
                }
            }
            IrOp::IAdd { dst, a, b } => {
                if dst != 255 {
                    let _ = write!(
                        wgsl,
                        "  r[{0}] = r[{1}] + r[{2}];\n",
                        reg(dst),
                        reg(a),
                        reg(b)
                    );
                }
            }
            IrOp::Ldc { dst, .. } => {
                if dst != 255 {
                    let _ = write!(wgsl, "  r[{}] = 0u;\n", reg(dst));
                }
            }
            IrOp::Ald { dst, attr_offset } => {
                if dst != 255 {
                    let comp = ((attr_offset / 4) & 3) as usize;
                    match ir.stage {
                        ShaderStage::Vertex => {
                            let _ = write!(
                                wgsl,
                                "  r[{}] = bitcast<u32>(in.pos[{comp}]);\n",
                                reg(dst)
                            );
                        }
                        ShaderStage::Fragment => {
                            let _ = write!(
                                wgsl,
                                "  r[{}] = bitcast<u32>(in.color[{comp}]);\n",
                                reg(dst)
                            );
                        }
                        ShaderStage::Compute => {
                            let _ = write!(wgsl, "  r[{}] = bitcast<u32>(0.0);\n", reg(dst));
                        }
                    }
                }
            }
            IrOp::Ast { attr_offset, src } => {
                if ir.stage == ShaderStage::Vertex && src != 255 {
                    let comp = ((attr_offset / 4) & 3) as usize;
                    if attr_offset < 0x80 {
                        let _ = write!(
                            wgsl,
                            "  out.pos[{comp}] = bitcast<f32>(r[{}]);\n",
                            reg(src)
                        );
                    } else {
                        let _ = write!(
                            wgsl,
                            "  out.color[{comp}] = bitcast<f32>(r[{}]);\n",
                            reg(src)
                        );
                    }
                }
            }
            IrOp::Tex { dst, .. } => {
                if dst != 255 {
                    let _ = write!(wgsl, "  r[{}] = 0x3f800000u;\n", reg(dst));
                }
            }
            IrOp::Sel { dst, a, b, pred } => {
                if dst != 255 {
                    let _ = write!(
                        wgsl,
                        "  r[{}] = select(r[{}], r[{}], {}u != 0u);\n",
                        reg(dst),
                        reg(b),
                        reg(a),
                        pred & 1
                    );
                }
            }
            IrOp::Exit => break,
            IrOp::Nop => {}
        }
    }

    match ir.stage {
        ShaderStage::Vertex => wgsl.push_str("  return out;\n}\n"),
        ShaderStage::Fragment => wgsl.push_str("  return out_color;\n}\n"),
        ShaderStage::Compute => wgsl.push_str("}\n"),
    }
    wgsl
}

/// Decodes Maxwell SASS words and translates them to a WGSL [`ShaderProgram`].
pub fn translate_sass_to_wgsl(
    stage: ShaderStage,
    words: &[u64],
) -> Result<ShaderProgram, String> {
    if words.is_empty() {
        return Err("empty shader word stream".to_string());
    }
    let mut hasher = AHasher::default();
    (stage as u8).hash(&mut hasher);
    words.hash(&mut hasher);
    let hash = hasher.finish();

    let ir = decode_sass_to_ir(stage, words);
    let wgsl = ir_to_wgsl(&ir);
    Ok(ShaderProgram {
        stage,
        hash,
        ir,
        wgsl,
    })
}
