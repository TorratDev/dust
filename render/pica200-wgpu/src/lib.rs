pub mod cmdlist;
pub mod regs;
pub mod renderer;
pub mod shader;
pub mod tev;

pub use cmdlist::{process_command_list, DrawCall};
pub use regs::{
    decode_texture_pixel, float24_to_f32, morton_index, AlphaTest, BlendConfig, ColorFormat,
    CompareFunc, DepthStencilConfig, FramebufferConfig, PicaRegs, PrimitiveMode, TevAlphaOp,
    TevColorOp, TevCombinerOp, TevSource, TevStage, TextureFormat, TextureUnit, VertexAttrConfig,
    Viewport,
};
pub use renderer::{DisplayTransferParams, Pica200Renderer};
pub use shader::ShaderUnit;
pub use tev::{evaluate_tev_soft, generate_tev_fragment_wgsl, TevPipelineKey};

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn float24_conversion() {
        // 1.0 in float24: sign=0, exp=63 (0x3F), mant=0 -> 0x3F0000
        assert!((float24_to_f32(0x3F_0000) - 1.0).abs() < 1e-6);
        // -2.0 in float24: sign=1, exp=64 (0x40), mant=0 -> 0xC00000
        assert!((float24_to_f32(0xC0_0000) + 2.0).abs() < 1e-6);
        assert_eq!(float24_to_f32(0), 0.0);
    }

    #[test]
    fn command_list_parser_writes_masked_regs_and_fires_draw_finalize() {
        let mut regs = PicaRegs::new();
        let mut shader = ShaderUnit::new();
        let mut draws = Vec::new();
        let mut finalized = false;

        // Packet 1: write 0x0000_0003 to reg 0x0228 (num_vertices = 3), mask=0xF
        // Packet 2: write 0x0000_0001 to reg 0x022E (DRAWARRAYS)
        // Packet 3: write 0x0000_0001 to reg 0x023D (FINALIZE)
        let cmds = [
            3,
            (0xF << 16) | 0x0228,
            1,
            (0xF << 16) | 0x022E,
            1,
            (0xF << 16) | 0x023D,
        ];
        process_command_list(
            &cmds,
            &mut regs,
            &mut shader,
            |d| draws.push(d),
            || finalized = true,
        );

        assert_eq!(draws.len(), 1);
        assert_eq!(draws[0].num_vertices, 3);
        assert!(!draws[0].indexed);
        assert!(finalized);
    }

    #[test]
    fn vertex_shader_interpreter_and_wgsl_translation() {
        let mut shader = ShaderUnit::new();
        // Swizzle 0: identity xyzw = 0b00_01_10_11 = 0x1B in bits 5..12, mask=0xF -> 0x0000_036F
        shader.swizzles[0] = (0x1B << 5) | 0xF;
        // MOV o[0], v[0] (opcode 0x13, dst=0, src1=0, desc=0)
        shader.program[0] = 0x13 << 26;
        // MOV o[1], v[1] (opcode 0x13, dst=1, src1=1, desc=0)
        shader.program[1] = (0x13 << 26) | (1 << 21) | (1 << 12);
        // END (opcode 0x22)
        shader.program[2] = 0x22 << 26;

        let mut inputs = [[0.0f32; 4]; 16];
        inputs[0] = [0.5, -0.5, 0.25, 1.0];
        inputs[1] = [1.0, 0.0, 0.0, 1.0];
        let out = shader.run_vertex_shader(&inputs);
        assert_eq!(out[0], inputs[0]);
        assert_eq!(out[1], inputs[1]);

        let wgsl = shader.translate_vs_to_wgsl();
        assert!(wgsl.contains("@vertex fn vs_main"));
        assert!(wgsl.contains("o[0]"));
        assert!(wgsl.contains("o[1]"));
    }

    #[test]
    fn tev_six_stage_combiner_and_wgsl() {
        let mut regs = PicaRegs::new();
        // Stage 0: Modulate PrimaryColor * Constant
        regs.write_masked(0x0C0, (14 << 4) | (14 << 20), 0xF);
        regs.write_masked(0x0C2, 1 | (1 << 16), 0xF); // Modulate
        regs.write_masked(0x0C3, 0xFFFF_80FF, 0xF); // const_color: R=1.0, G=0.5, B=1.0, A=1.0

        // Stages 1..5: Replace with Previous (src0 = 15)
        for s in 1..6 {
            let base = if s < 4 { 0x0C0 + s * 8 } else { 0x0F0 + (s - 4) * 8 } as u32;
            regs.write_masked(base, 15 | (15 << 16), 0xF);
            regs.write_masked(base + 2, 0, 0xF);
        }

        let res = evaluate_tev_soft(&regs, [1.0, 1.0, 0.5, 1.0], [[1.0; 4]; 3]).unwrap();
        assert!((res[0] - 1.0).abs() < 0.01);
        assert!((res[1] - 0.502).abs() < 0.01);
        assert!((res[2] - 0.5).abs() < 0.01);

        let wgsl = generate_tev_fragment_wgsl(&regs);
        assert!(wgsl.contains("@fragment fn fs_main"));
        assert!(wgsl.contains("next_rgb_5"));
    }

    #[test]
    fn renderer_draws_triangle_and_display_transfer_converts() {
        let mut renderer = Pica200Renderer::new_headless();
        let mut mem: HashMap<u32, u8> = HashMap::new();

        // Write 3 vertices (pos + color) at 0x2000_0000
        let v_base = 0x2000_0000u32;
        let verts: [[[f32; 4]; 2]; 3] = [
            [[0.0, 0.8, 0.0, 1.0], [1.0, 0.0, 0.0, 1.0]],
            [[-0.8, -0.8, 0.0, 1.0], [1.0, 0.0, 0.0, 1.0]],
            [[0.8, -0.8, 0.0, 1.0], [1.0, 0.0, 0.0, 1.0]],
        ];
        for (vi, v) in verts.iter().enumerate() {
            for (ai, attr) in v.iter().enumerate() {
                for (ci, &f) in attr.iter().enumerate() {
                    let addr = v_base + (vi * 32 + ai * 16 + ci * 4) as u32;
                    for (bi, &b) in f.to_le_bytes().iter().enumerate() {
                        mem.insert(addr + bi as u32, b);
                    }
                }
            }
        }

        // Upload passthrough VS (o[0]=v[0], o[1]=v[1])
        let swiz_id = (0x1Bu32 << 5) | 0xF;
        let cmds = [
            // FB size 64x64: width=64, height=63 (height-1) -> (63<<12)|64
            (63 << 12) | 64,
            (0xF << 16) | 0x011E,
            // Color addr 0x1F00_0000 >> 3
            0x1F00_0000 >> 3,
            (0xF << 16) | 0x011D,
            // Viewport: x=0,y=0; half_width=32, half_height=32 (float24: exp=63+5=68 -> 0x440000)
            0x44_0000,
            (0xF << 16) | 0x0041,
            0x44_0000,
            (0xF << 16) | 0x0043,
            // Vertex attr base & count (2 attrs -> reg 0x0202 bit 28 = 1)
            v_base >> 3,
            (0xF << 16) | 0x0200,
            1 << 28,
            (0xF << 16) | 0x0202,
            // Swizzle 0
            0,
            (0xF << 16) | 0x02D5,
            swiz_id,
            (0xF << 16) | 0x02D6,
            // Code: MOV o0,v0; MOV o1,v1; END
            0,
            (0xF << 16) | 0x02CB,
            (0x13 << 26),
            (0xF << 16) | 0x02CC,
            (0x13 << 26) | (1 << 21) | (1 << 12),
            (0xF << 16) | 0x02CC,
            0x22 << 26,
            (0xF << 16) | 0x02CC,
            // TEV stage 0: Replace PrimaryColor
            0,
            (0xF << 16) | 0x0C0,
            0,
            (0xF << 16) | 0x0C2,
            // Stages 1..5: Replace Previous (15)
            15 | (15 << 16),
            (0xF << 16) | 0x0C8,
            15 | (15 << 16),
            (0xF << 16) | 0x0D0,
            15 | (15 << 16),
            (0xF << 16) | 0x0D8,
            15 | (15 << 16),
            (0xF << 16) | 0x0F0,
            15 | (15 << 16),
            (0xF << 16) | 0x0F8,
            // Draw 3 vertices & finalize
            3,
            (0xF << 16) | 0x0228,
            1,
            (0xF << 16) | 0x022E,
            1,
            (0xF << 16) | 0x023D,
        ];

        let mem = std::cell::RefCell::new(mem);
        renderer.execute_command_list(
            &cmds,
            &mut |addr, dst| {
                let m = mem.borrow();
                for (i, b) in dst.iter_mut().enumerate() {
                    *b = m.get(&(addr + i as u32)).copied().unwrap_or(0);
                }
            },
            &mut |addr, src| {
                let mut m = mem.borrow_mut();
                for (i, &b) in src.iter().enumerate() {
                    m.insert(addr + i as u32, b);
                }
            },
        );

        // Center pixel (32, 32) should be red (R=255, G=0, B=0, A=255)
        let center_px = renderer.color_target[32 * 64 + 32];
        assert_eq!(center_px, 0xFF00_00FF);

        // DisplayTransfer test: RGBA8 -> RGB565 with vertical flip
        let src = [0xFFu8, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]; // 2x1: red, white
        let mut dst = [0u8; 4];
        Pica200Renderer::display_transfer(
            &src,
            &mut dst,
            DisplayTransferParams {
                src_width: 2,
                src_height: 1,
                dst_width: 2,
                dst_height: 1,
                src_format: ColorFormat::Rgba8,
                dst_format: ColorFormat::Rgb565,
                flip_vertical: false,
                downscale_x: false,
                downscale_y: false,
            },
        );
        assert_eq!(u16::from_le_bytes([dst[0], dst[1]]), 0xF800);
        assert_eq!(u16::from_le_bytes([dst[2], dst[3]]), 0xFFFF);
    }
}
