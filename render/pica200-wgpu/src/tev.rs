//! 6-stage PICA200 TEV fragment combiner: pipeline key, WGSL generator, and software evaluator.

use crate::regs::{
    AlphaTest, BlendConfig, CompareFunc, DepthStencilConfig, PicaRegs, TevAlphaOp, TevColorOp,
    TevCombinerOp, TevSource, TevStage,
};
use std::fmt::Write;

/// Hashable pipeline cache key for a 6-stage TEV + blend/depth/shader state.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TevPipelineKey {
    pub tev_words: [u32; 30], // 6 stages * 5 registers
    pub tev_buf_color: u32,
    pub tev_buf_mask: u32,
    pub alpha_test: AlphaTest,
    pub blend: BlendConfig,
    pub depth: DepthStencilConfig,
    pub vs_hash: u64,
}

impl TevPipelineKey {
    pub fn from_regs(regs: &PicaRegs, vs_hash: u64) -> Self {
        let mut tev_words = [0u32; 30];
        for stage in 0..6 {
            let base = if stage < 4 {
                0x0C0 + stage * 8
            } else {
                0x0F0 + (stage - 4) * 8
            } as u32;
            for j in 0..5 {
                tev_words[stage * 5 + j] = regs.read(base + j as u32);
            }
        }
        TevPipelineKey {
            tev_words,
            tev_buf_color: regs.read(0x00FD),
            tev_buf_mask: regs.read(0x00E0),
            alpha_test: regs.alpha_test(),
            blend: regs.blend_config(),
            depth: regs.depth_stencil_config(),
            vs_hash,
        }
    }
}

/// Evaluates all 6 TEV stages + alpha test in software. Returns `None` if discarded by alpha test.
pub fn evaluate_tev_soft(
    regs: &PicaRegs,
    primary: [f32; 4],
    tex: [[f32; 4]; 3],
) -> Option<[f32; 4]> {
    let mut prev = primary;
    let mut prev_buf = regs.tev_buffer_color();

    for i in 0..6 {
        let stage = regs.tev_stage(i);
        let next = eval_stage(&stage, primary, tex, prev, prev_buf);
        if stage.writes_color_buf {
            prev_buf[0] = prev[0];
            prev_buf[1] = prev[1];
            prev_buf[2] = prev[2];
        }
        if stage.writes_alpha_buf {
            prev_buf[3] = prev[3];
        }
        prev = next;
    }

    let alpha_test = regs.alpha_test();
    if alpha_test.enabled {
        let a_u8 = (prev[3].clamp(0.0, 1.0) * 255.0).round() as u8;
        let pass = match alpha_test.func {
            CompareFunc::Never => false,
            CompareFunc::Always => true,
            CompareFunc::Equal => a_u8 == alpha_test.reference,
            CompareFunc::NotEqual => a_u8 != alpha_test.reference,
            CompareFunc::Less => a_u8 < alpha_test.reference,
            CompareFunc::LessOrEqual => a_u8 <= alpha_test.reference,
            CompareFunc::Greater => a_u8 > alpha_test.reference,
            CompareFunc::GreaterOrEqual => a_u8 >= alpha_test.reference,
        };
        if !pass {
            return None;
        }
    }

    Some([
        prev[0].clamp(0.0, 1.0),
        prev[1].clamp(0.0, 1.0),
        prev[2].clamp(0.0, 1.0),
        prev[3].clamp(0.0, 1.0),
    ])
}

fn select_source(
    src: TevSource,
    primary: [f32; 4],
    tex: [[f32; 4]; 3],
    prev: [f32; 4],
    prev_buf: [f32; 4],
    const_col: [f32; 4],
) -> [f32; 4] {
    match src {
        TevSource::PrimaryColor | TevSource::PrimaryFragmentColor => primary,
        TevSource::SecondaryFragmentColor => [0.0, 0.0, 0.0, 1.0],
        TevSource::Texture0 => tex[0],
        TevSource::Texture1 => tex[1],
        TevSource::Texture2 | TevSource::Texture3 => tex[2],
        TevSource::PreviousBuffer => prev_buf,
        TevSource::Constant => const_col,
        TevSource::Previous => prev,
    }
}

fn apply_color_op(op: TevColorOp, c: [f32; 4]) -> [f32; 3] {
    match op {
        TevColorOp::SrcColor => [c[0], c[1], c[2]],
        TevColorOp::OneMinusSrcColor => [1.0 - c[0], 1.0 - c[1], 1.0 - c[2]],
        TevColorOp::SrcAlpha => [c[3]; 3],
        TevColorOp::OneMinusSrcAlpha => [1.0 - c[3]; 3],
        TevColorOp::SrcR => [c[0]; 3],
        TevColorOp::OneMinusSrcR => [1.0 - c[0]; 3],
        TevColorOp::SrcG => [c[1]; 3],
        TevColorOp::OneMinusSrcG => [1.0 - c[1]; 3],
        TevColorOp::SrcB => [c[2]; 3],
        TevColorOp::OneMinusSrcB => [1.0 - c[2]; 3],
    }
}

fn apply_alpha_op(op: TevAlphaOp, c: [f32; 4]) -> f32 {
    match op {
        TevAlphaOp::SrcAlpha => c[3],
        TevAlphaOp::OneMinusSrcAlpha => 1.0 - c[3],
        TevAlphaOp::SrcR => c[0],
        TevAlphaOp::OneMinusSrcR => 1.0 - c[0],
        TevAlphaOp::SrcG => c[1],
        TevAlphaOp::OneMinusSrcG => 1.0 - c[1],
        TevAlphaOp::SrcB => c[2],
        TevAlphaOp::OneMinusSrcB => 1.0 - c[2],
    }
}

fn eval_stage(
    stage: &TevStage,
    primary: [f32; 4],
    tex: [[f32; 4]; 3],
    prev: [f32; 4],
    prev_buf: [f32; 4],
) -> [f32; 4] {
    let mut c = [[0.0f32; 3]; 3];
    let mut a = [0.0f32; 3];
    for i in 0..3 {
        let cs = select_source(
            stage.color_sources[i],
            primary,
            tex,
            prev,
            prev_buf,
            stage.const_color,
        );
        c[i] = apply_color_op(stage.color_ops[i], cs);

        let asrc = select_source(
            stage.alpha_sources[i],
            primary,
            tex,
            prev,
            prev_buf,
            stage.const_color,
        );
        a[i] = apply_alpha_op(stage.alpha_ops[i], asrc);
    }

    let mut rgb = match stage.color_combiner {
        TevCombinerOp::Replace => c[0],
        TevCombinerOp::Modulate => [c[0][0] * c[1][0], c[0][1] * c[1][1], c[0][2] * c[1][2]],
        TevCombinerOp::Add => [c[0][0] + c[1][0], c[0][1] + c[1][1], c[0][2] + c[1][2]],
        TevCombinerOp::AddSigned => [
            c[0][0] + c[1][0] - 0.5,
            c[0][1] + c[1][1] - 0.5,
            c[0][2] + c[1][2] - 0.5,
        ],
        TevCombinerOp::Interpolate => [
            c[0][0] * c[2][0] + c[1][0] * (1.0 - c[2][0]),
            c[0][1] * c[2][1] + c[1][1] * (1.0 - c[2][1]),
            c[0][2] * c[2][2] + c[1][2] * (1.0 - c[2][2]),
        ],
        TevCombinerOp::Subtract => [c[0][0] - c[1][0], c[0][1] - c[1][1], c[0][2] - c[1][2]],
        TevCombinerOp::Dot3Rgb | TevCombinerOp::Dot3Rgba => {
            let d = 4.0
                * ((c[0][0] - 0.5) * (c[1][0] - 0.5)
                    + (c[0][1] - 0.5) * (c[1][1] - 0.5)
                    + (c[0][2] - 0.5) * (c[1][2] - 0.5));
            [d, d, d]
        }
        TevCombinerOp::MultiplyThenAdd => [
            c[0][0] * c[1][0] + c[2][0],
            c[0][1] * c[1][1] + c[2][1],
            c[0][2] * c[1][2] + c[2][2],
        ],
        TevCombinerOp::AddThenMultiply => [
            (c[0][0] + c[1][0]) * c[2][0],
            (c[0][1] + c[1][1]) * c[2][1],
            (c[0][2] + c[1][2]) * c[2][2],
        ],
    };

    let alpha = match stage.alpha_combiner {
        TevCombinerOp::Replace => a[0],
        TevCombinerOp::Modulate => a[0] * a[1],
        TevCombinerOp::Add => a[0] + a[1],
        TevCombinerOp::AddSigned => a[0] + a[1] - 0.5,
        TevCombinerOp::Interpolate => a[0] * a[2] + a[1] * (1.0 - a[2]),
        TevCombinerOp::Subtract => a[0] - a[1],
        TevCombinerOp::Dot3Rgb | TevCombinerOp::Dot3Rgba => rgb[0],
        TevCombinerOp::MultiplyThenAdd => a[0] * a[1] + a[2],
        TevCombinerOp::AddThenMultiply => (a[0] + a[1]) * a[2],
    };

    for ch in &mut rgb {
        *ch = (*ch * stage.color_scale).clamp(0.0, 1.0);
    }
    let alpha = (alpha * stage.alpha_scale).clamp(0.0, 1.0);
    [rgb[0], rgb[1], rgb[2], alpha]
}

/// Generates a WGSL `@fragment` shader implementing all 6 PICA200 TEV stages and alpha test.
pub fn generate_tev_fragment_wgsl(regs: &PicaRegs) -> String {
    let mut wgsl = String::with_capacity(4096);
    let buf_col = regs.tev_buffer_color();
    wgsl.push_str(
        "@group(1) @binding(0) var tex0: texture_2d<f32>;\n\
         @group(1) @binding(1) var samp0: sampler;\n\
         @group(1) @binding(2) var tex1: texture_2d<f32>;\n\
         @group(1) @binding(3) var samp1: sampler;\n\
         @group(1) @binding(4) var tex2: texture_2d<f32>;\n\
         @group(1) @binding(5) var samp2: sampler;\n\
         struct FsInput {\n\
         @location(0) color: vec4<f32>,\n\
         @location(1) uv0: vec2<f32>,\n\
         @location(2) uv1: vec2<f32>,\n\
         @location(3) uv2: vec2<f32>,\n\
         };\n\
         @fragment fn fs_main(inp: FsInput) -> @location(0) vec4<f32> {\n\
         let t0 = textureSample(tex0, samp0, inp.uv0);\n\
         let t1 = textureSample(tex1, samp1, inp.uv1);\n\
         let t2 = textureSample(tex2, samp2, inp.uv2);\n\
         let primary = inp.color;\n\
         var prev = primary;\n",
    );
    let _ = writeln!(
        wgsl,
        "var prev_buf = vec4<f32>({:.6}, {:.6}, {:.6}, {:.6});",
        buf_col[0], buf_col[1], buf_col[2], buf_col[3]
    );

    for i in 0..6 {
        let stage = regs.tev_stage(i);
        let _ = writeln!(
            wgsl,
            "let c_const_{i} = vec4<f32>({:.6}, {:.6}, {:.6}, {:.6});",
            stage.const_color[0], stage.const_color[1], stage.const_color[2], stage.const_color[3]
        );
        for j in 0..3 {
            let _ = write!(wgsl, "let c_{i}_{j} = ");
            write_color_op(&mut wgsl, stage.color_ops[j], stage.color_sources[j], i);
            wgsl.push_str(";\n");

            let _ = write!(wgsl, "let a_{i}_{j} = ");
            write_alpha_op(&mut wgsl, stage.alpha_ops[j], stage.alpha_sources[j], i);
            wgsl.push_str(";\n");
        }
        let _ = write!(wgsl, "let next_rgb_{i} = clamp((");
        write_color_combiner(&mut wgsl, stage.color_combiner, i);
        let _ = writeln!(
            wgsl,
            ") * {:.1}, vec3<f32>(0.0), vec3<f32>(1.0));",
            stage.color_scale
        );
        let _ = write!(wgsl, "let next_a_{i} = clamp((");
        write_alpha_combiner(&mut wgsl, stage.alpha_combiner, i);
        let _ = writeln!(wgsl, ") * {:.1}, 0.0, 1.0);", stage.alpha_scale);
        if stage.writes_color_buf {
            wgsl.push_str("prev_buf = vec4<f32>(prev.rgb, prev_buf.a);\n");
        }
        if stage.writes_alpha_buf {
            wgsl.push_str("prev_buf = vec4<f32>(prev_buf.rgb, prev.a);\n");
        }
        let _ = writeln!(wgsl, "prev = vec4<f32>(next_rgb_{i}, next_a_{i});");
    }

    let alpha_test = regs.alpha_test();
    if alpha_test.enabled {
        let ref_f = alpha_test.reference as f32 / 255.0;
        wgsl.push_str("if (!(");
        let _ = match alpha_test.func {
            CompareFunc::Never => write!(wgsl, "false"),
            CompareFunc::Always => write!(wgsl, "true"),
            CompareFunc::Equal => write!(wgsl, "abs(prev.a - {ref_f:.6}) < 0.002"),
            CompareFunc::NotEqual => write!(wgsl, "abs(prev.a - {ref_f:.6}) >= 0.002"),
            CompareFunc::Less => write!(wgsl, "prev.a < {ref_f:.6}"),
            CompareFunc::LessOrEqual => write!(wgsl, "prev.a <= {ref_f:.6}"),
            CompareFunc::Greater => write!(wgsl, "prev.a > {ref_f:.6}"),
            CompareFunc::GreaterOrEqual => write!(wgsl, "prev.a >= {ref_f:.6}"),
        };
        wgsl.push_str(")) { discard; }\n");
    }

    wgsl.push_str("return prev;\n}\n");
    wgsl
}

fn write_tev_src(out: &mut String, src: TevSource, stage_idx: usize) {
    match src {
        TevSource::PrimaryColor | TevSource::PrimaryFragmentColor => out.push_str("primary"),
        TevSource::SecondaryFragmentColor => out.push_str("vec4<f32>(0.0, 0.0, 0.0, 1.0)"),
        TevSource::Texture0 => out.push_str("t0"),
        TevSource::Texture1 => out.push_str("t1"),
        TevSource::Texture2 | TevSource::Texture3 => out.push_str("t2"),
        TevSource::PreviousBuffer => out.push_str("prev_buf"),
        TevSource::Constant => {
            let _ = write!(out, "c_const_{stage_idx}");
        }
        TevSource::Previous => out.push_str("prev"),
    }
}

fn write_color_op(out: &mut String, op: TevColorOp, src: TevSource, stage_idx: usize) {
    match op {
        TevColorOp::SrcColor => {
            write_tev_src(out, src, stage_idx);
            out.push_str(".rgb");
        }
        TevColorOp::OneMinusSrcColor => {
            out.push_str("(vec3<f32>(1.0) - ");
            write_tev_src(out, src, stage_idx);
            out.push_str(".rgb)");
        }
        TevColorOp::SrcAlpha => {
            out.push_str("vec3<f32>(");
            write_tev_src(out, src, stage_idx);
            out.push_str(".a)");
        }
        TevColorOp::OneMinusSrcAlpha => {
            out.push_str("vec3<f32>(1.0 - ");
            write_tev_src(out, src, stage_idx);
            out.push_str(".a)");
        }
        TevColorOp::SrcR => {
            out.push_str("vec3<f32>(");
            write_tev_src(out, src, stage_idx);
            out.push_str(".r)");
        }
        TevColorOp::OneMinusSrcR => {
            out.push_str("vec3<f32>(1.0 - ");
            write_tev_src(out, src, stage_idx);
            out.push_str(".r)");
        }
        TevColorOp::SrcG => {
            out.push_str("vec3<f32>(");
            write_tev_src(out, src, stage_idx);
            out.push_str(".g)");
        }
        TevColorOp::OneMinusSrcG => {
            out.push_str("vec3<f32>(1.0 - ");
            write_tev_src(out, src, stage_idx);
            out.push_str(".g)");
        }
        TevColorOp::SrcB => {
            out.push_str("vec3<f32>(");
            write_tev_src(out, src, stage_idx);
            out.push_str(".b)");
        }
        TevColorOp::OneMinusSrcB => {
            out.push_str("vec3<f32>(1.0 - ");
            write_tev_src(out, src, stage_idx);
            out.push_str(".b)");
        }
    }
}

fn write_alpha_op(out: &mut String, op: TevAlphaOp, src: TevSource, stage_idx: usize) {
    match op {
        TevAlphaOp::SrcAlpha => {
            write_tev_src(out, src, stage_idx);
            out.push_str(".a");
        }
        TevAlphaOp::OneMinusSrcAlpha => {
            out.push_str("(1.0 - ");
            write_tev_src(out, src, stage_idx);
            out.push_str(".a)");
        }
        TevAlphaOp::SrcR => {
            write_tev_src(out, src, stage_idx);
            out.push_str(".r");
        }
        TevAlphaOp::OneMinusSrcR => {
            out.push_str("(1.0 - ");
            write_tev_src(out, src, stage_idx);
            out.push_str(".r)");
        }
        TevAlphaOp::SrcG => {
            write_tev_src(out, src, stage_idx);
            out.push_str(".g");
        }
        TevAlphaOp::OneMinusSrcG => {
            out.push_str("(1.0 - ");
            write_tev_src(out, src, stage_idx);
            out.push_str(".g)");
        }
        TevAlphaOp::SrcB => {
            write_tev_src(out, src, stage_idx);
            out.push_str(".b");
        }
        TevAlphaOp::OneMinusSrcB => {
            out.push_str("(1.0 - ");
            write_tev_src(out, src, stage_idx);
            out.push_str(".b)");
        }
    }
}

fn write_color_combiner(out: &mut String, op: TevCombinerOp, i: usize) {
    let _ = match op {
        TevCombinerOp::Replace => write!(out, "c_{i}_0"),
        TevCombinerOp::Modulate => write!(out, "(c_{i}_0 * c_{i}_1)"),
        TevCombinerOp::Add => write!(out, "(c_{i}_0 + c_{i}_1)"),
        TevCombinerOp::AddSigned => write!(out, "(c_{i}_0 + c_{i}_1 - vec3<f32>(0.5))"),
        TevCombinerOp::Interpolate => write!(out, "mix(c_{i}_1, c_{i}_0, c_{i}_2)"),
        TevCombinerOp::Subtract => write!(out, "(c_{i}_0 - c_{i}_1)"),
        TevCombinerOp::Dot3Rgb | TevCombinerOp::Dot3Rgba => {
            write!(
                out,
                "vec3<f32>(4.0 * dot(c_{i}_0 - vec3<f32>(0.5), c_{i}_1 - vec3<f32>(0.5)))"
            )
        }
        TevCombinerOp::MultiplyThenAdd => write!(out, "(c_{i}_0 * c_{i}_1 + c_{i}_2)"),
        TevCombinerOp::AddThenMultiply => write!(out, "((c_{i}_0 + c_{i}_1) * c_{i}_2)"),
    };
}

fn write_alpha_combiner(out: &mut String, op: TevCombinerOp, i: usize) {
    let _ = match op {
        TevCombinerOp::Replace => write!(out, "a_{i}_0"),
        TevCombinerOp::Modulate => write!(out, "(a_{i}_0 * a_{i}_1)"),
        TevCombinerOp::Add => write!(out, "(a_{i}_0 + a_{i}_1)"),
        TevCombinerOp::AddSigned => write!(out, "(a_{i}_0 + a_{i}_1 - 0.5)"),
        TevCombinerOp::Interpolate => write!(out, "mix(a_{i}_1, a_{i}_0, a_{i}_2)"),
        TevCombinerOp::Subtract => write!(out, "(a_{i}_0 - a_{i}_1)"),
        TevCombinerOp::Dot3Rgb | TevCombinerOp::Dot3Rgba => write!(out, "next_rgb_{i}.r"),
        TevCombinerOp::MultiplyThenAdd => write!(out, "(a_{i}_0 * a_{i}_1 + a_{i}_2)"),
        TevCombinerOp::AddThenMultiply => write!(out, "((a_{i}_0 + a_{i}_1) * a_{i}_2)"),
    };
}
