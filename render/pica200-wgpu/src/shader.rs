//! PICA200 vertex shader unit: upload state, interpreter, and WGSL translator.

use crate::regs::float24_to_f32;
use std::fmt::Write;

/// PICA200 vertex shader program, swizzles, uniforms, and output mapping.
#[derive(Clone, Debug)]
pub struct ShaderUnit {
    pub program: [u32; 1024],
    pub swizzles: [u32; 128],
    pub float_uniforms: [[f32; 4]; 96],
    pub int_uniforms: [[u8; 4]; 4],
    pub bool_uniforms: u16,
    pub entry_point: u16,
    pub outmap: [u32; 7],
    pub outmap_count: u32,
    prog_idx: usize,
    swizzle_idx: usize,
    uniform_idx: usize,
    uniform_is_f32: bool,
    uniform_words: [u32; 4],
    uniform_word_pos: usize,
}

impl Default for ShaderUnit {
    fn default() -> Self {
        Self::new()
    }
}

impl ShaderUnit {
    pub fn new() -> Self {
        ShaderUnit {
            program: [0; 1024],
            swizzles: [0; 128],
            float_uniforms: [[0.0; 4]; 96],
            int_uniforms: [[0; 4]; 4],
            bool_uniforms: 0,
            entry_point: 0,
            outmap: [0; 7],
            outmap_count: 2,
            prog_idx: 0,
            swizzle_idx: 0,
            uniform_idx: 0,
            uniform_is_f32: false,
            uniform_words: [0; 4],
            uniform_word_pos: 0,
        }
    }

    /// Handles writes to PICA200 vertex shader upload/config registers (`0x02BA..=0x02D6`, `0x004F..0x0056`).
    pub fn write_register(&mut self, id: u32, value: u32) {
        match id {
            // GPUREG_VSH_NUM_ATTR / OUTMAP
            0x004F => self.outmap_count = (value & 0xF).max(1),
            0x0050..=0x0056 => {
                self.outmap[(id - 0x0050) as usize] = value;
            }
            // GPUREG_VSH_BOOLUNIFORM
            0x02B0 => self.bool_uniforms = (value & 0xFFFF) as u16,
            // GPUREG_VSH_INTUNIFORM_I0..I3
            0x02B1..=0x02B4 => {
                let idx = (id - 0x02B1) as usize;
                self.int_uniforms[idx] = [
                    (value & 0xFF) as u8,
                    ((value >> 8) & 0xFF) as u8,
                    ((value >> 16) & 0xFF) as u8,
                    ((value >> 24) & 0xFF) as u8,
                ];
            }
            // GPUREG_VSH_ENTRYPOINT
            0x02BA => self.entry_point = (value & 0xFFFF) as u16,
            // GPUREG_VSH_FLOATUNIFORM_CONFIG
            0x02C0 => {
                self.uniform_idx = (value & 0xFF) as usize;
                self.uniform_is_f32 = (value & 0x8000_0000) != 0;
                self.uniform_word_pos = 0;
            }
            // GPUREG_VSH_FLOATUNIFORM_DATA0..DATA7
            0x02C1..=0x02C8 => {
                self.uniform_words[self.uniform_word_pos] = value;
                self.uniform_word_pos += 1;
                if self.uniform_is_f32 {
                    if self.uniform_word_pos == 4 {
                        if self.uniform_idx < 96 {
                            // Uploaded in w, z, y, x order on PICA200.
                            self.float_uniforms[self.uniform_idx] = [
                                f32::from_bits(self.uniform_words[3]),
                                f32::from_bits(self.uniform_words[2]),
                                f32::from_bits(self.uniform_words[1]),
                                f32::from_bits(self.uniform_words[0]),
                            ];
                        }
                        self.uniform_idx = self.uniform_idx.wrapping_add(1);
                        self.uniform_word_pos = 0;
                    }
                } else if self.uniform_word_pos == 3 {
                    // 3 words = 4x float24 packed (w, z, y, x).
                    let w0 = self.uniform_words[0];
                    let w1 = self.uniform_words[1];
                    let w2 = self.uniform_words[2];
                    let f_w = float24_to_f32(w0 & 0x00FF_FFFF);
                    let f_z = float24_to_f32(((w0 >> 24) & 0xFF) | ((w1 & 0xFFFF) << 8));
                    let f_y = float24_to_f32(((w1 >> 16) & 0xFFFF) | ((w2 & 0xFF) << 16));
                    let f_x = float24_to_f32((w2 >> 8) & 0x00FF_FFFF);
                    if self.uniform_idx < 96 {
                        self.float_uniforms[self.uniform_idx] = [f_x, f_y, f_z, f_w];
                    }
                    self.uniform_idx = self.uniform_idx.wrapping_add(1);
                    self.uniform_word_pos = 0;
                }
            }
            // GPUREG_VSH_CODETRANSFER_CONFIG
            0x02CB => self.prog_idx = (value & 0x3FF) as usize,
            // GPUREG_VSH_CODETRANSFER_DATA0..DATA7
            0x02CC..=0x02D3 => {
                if self.prog_idx < self.program.len() {
                    self.program[self.prog_idx] = value;
                    self.prog_idx += 1;
                }
            }
            // GPUREG_VSH_OPDESCS_CONFIG
            0x02D5 => self.swizzle_idx = (value & 0x7F) as usize,
            // GPUREG_VSH_OPDESCS_DATA0..DATA7
            0x02D6..=0x02DD if self.swizzle_idx < self.swizzles.len() => {
                self.swizzles[self.swizzle_idx] = value;
                self.swizzle_idx += 1;
            }
            _ => {}
        }
    }

    fn read_src(
        &self,
        reg: u32,
        idx: u32,
        addr_reg: [i32; 2],
        inputs: &[[f32; 4]; 16],
        temps: &[[f32; 4]; 16],
    ) -> [f32; 4] {
        let mut r = reg as usize;
        if idx != 0 {
            let offset = match idx {
                1 => addr_reg[0],
                2 => addr_reg[1],
                _ => 0,
            };
            r = (r as i32 + offset).clamp(0, 127) as usize;
        }
        if r < 0x10 {
            inputs[r]
        } else if r < 0x20 {
            temps[r - 0x10]
        } else if r >= 0x20 && r - 0x20 < 96 {
            self.float_uniforms[r - 0x20]
        } else {
            [0.0; 4]
        }
    }

    fn apply_swizzle(v: [f32; 4], swiz: u32, negate: bool) -> [f32; 4] {
        let mut out = [0.0f32; 4];
        for (i, slot) in out.iter_mut().enumerate() {
            // Component 0 (x) is in bits 6..7, y in 4..5, z in 2..3, w in 0..1.
            let sel = ((swiz >> ((3 - i) * 2)) & 3) as usize;
            *slot = if negate { -v[sel] } else { v[sel] };
        }
        out
    }

    fn write_dst(
        dst_reg: u32,
        mask: u32,
        val: [f32; 4],
        outputs: &mut [[f32; 4]; 16],
        temps: &mut [[f32; 4]; 16],
    ) {
        let target = if (dst_reg as usize) < 0x10 {
            &mut outputs[dst_reg as usize]
        } else if (dst_reg as usize) < 0x20 {
            &mut temps[(dst_reg as usize) - 0x10]
        } else {
            return;
        };
        for i in 0..4 {
            if (mask & (1 << (3 - i))) != 0 {
                target[i] = val[i];
            }
        }
    }

    fn eval_cond(op: u32, refx: bool, refy: bool, cond_flags: [bool; 2]) -> bool {
        let mx = cond_flags[0] == refx;
        let my = cond_flags[1] == refy;
        match op & 3 {
            0 => mx || my,
            1 => mx && my,
            2 => mx,
            _ => my,
        }
    }

    /// Runs the uploaded vertex shader deterministically on a single vertex's 16 input attributes.
    pub fn run_vertex_shader(&self, inputs: &[[f32; 4]; 16]) -> [[f32; 4]; 16] {
        let mut outputs = [[0.0f32; 4]; 16];
        let mut temps = [[0.0f32; 4]; 16];
        let mut addr_reg = [0i32; 2];
        let mut cond_flags = [false; 2];
        let mut call_stack: Vec<(usize, usize)> = Vec::new();
        let mut loop_stack: Vec<(usize, usize, i32, i32)> = Vec::new();

        let mut pc = (self.entry_point as usize).min(1023);
        let mut steps = 0usize;

        while pc < 1024 && steps < 8192 {
            steps += 1;
            let instr = self.program[pc];
            let opcode = (instr >> 26) & 0x3F;
            let mut next_pc = pc + 1;

            if opcode == 0x21 {
                // NOP
            } else if opcode == 0x22 {
                // END
                break;
            } else if opcode >= 0x30 {
                // MAD / MADI
                let desc_idx = (instr & 0x1F) as usize;
                let desc = self.swizzles.get(desc_idx).copied().unwrap_or(0);
                let mask = desc & 0xF;
                let neg1 = ((desc >> 4) & 1) != 0;
                let swiz1 = (desc >> 5) & 0xFF;
                let neg2 = ((desc >> 13) & 1) != 0;
                let swiz2 = (desc >> 14) & 0xFF;
                let neg3 = ((desc >> 22) & 1) != 0;
                let swiz3 = (desc >> 23) & 0xFF;

                let is_madi = ((instr >> 29) & 1) == 0;
                let (src1_reg, src2_reg, src3_reg, idx, dst_reg) = if !is_madi {
                    let s3 = (instr >> 5) & 0x1F;
                    let s2 = (instr >> 10) & 0x7F;
                    let s1 = (instr >> 17) & 0x1F;
                    let idx = (instr >> 22) & 0x3;
                    let dst = (instr >> 24) & 0x1F;
                    (s1, s2, s3, idx, dst)
                } else {
                    let s3 = (instr >> 5) & 0x7F;
                    let s2 = (instr >> 12) & 0x1F;
                    let s1 = (instr >> 17) & 0x1F;
                    let idx = (instr >> 22) & 0x3;
                    let dst = (instr >> 24) & 0x1F;
                    (s1, s2, s3, idx, dst)
                };

                let a = Self::apply_swizzle(
                    self.read_src(src1_reg, 0, addr_reg, inputs, &temps),
                    swiz1,
                    neg1,
                );
                let b = Self::apply_swizzle(
                    self.read_src(src2_reg, if !is_madi { idx } else { 0 }, addr_reg, inputs, &temps),
                    swiz2,
                    neg2,
                );
                let c = Self::apply_swizzle(
                    self.read_src(src3_reg, if is_madi { idx } else { 0 }, addr_reg, inputs, &temps),
                    swiz3,
                    neg3,
                );
                let res = [
                    a[0] * b[0] + c[0],
                    a[1] * b[1] + c[1],
                    a[2] * b[2] + c[2],
                    a[3] * b[3] + c[3],
                ];
                Self::write_dst(dst_reg, mask, res, &mut outputs, &mut temps);
            } else {
                match opcode {
                    // Flow control
                    0x20 => {
                        // BREAKC
                        let op = (instr >> 22) & 3;
                        let refx = ((instr >> 25) & 1) != 0;
                        let refy = ((instr >> 24) & 1) != 0;
                        if Self::eval_cond(op, refx, refy, cond_flags) {
                            if let Some((_, end_pc, _, _)) = loop_stack.pop() {
                                next_pc = end_pc + 1;
                            }
                        }
                    }
                    0x23 => {
                        // CALL
                        let dst = ((instr >> 10) & 0xFFF) as usize;
                        let num = (instr & 0xFF) as usize;
                        call_stack.push((pc + 1, dst + num));
                        next_pc = dst;
                    }
                    0x24 => {
                        // CALLC
                        let op = (instr >> 22) & 3;
                        let refx = ((instr >> 25) & 1) != 0;
                        let refy = ((instr >> 24) & 1) != 0;
                        if Self::eval_cond(op, refx, refy, cond_flags) {
                            let dst = ((instr >> 10) & 0xFFF) as usize;
                            let num = (instr & 0xFF) as usize;
                            call_stack.push((pc + 1, dst + num));
                            next_pc = dst;
                        }
                    }
                    0x25 => {
                        // CALLU
                        let b_idx = ((instr >> 22) & 0xF) as usize;
                        if ((self.bool_uniforms >> b_idx) & 1) != 0 {
                            let dst = ((instr >> 10) & 0xFFF) as usize;
                            let num = (instr & 0xFF) as usize;
                            call_stack.push((pc + 1, dst + num));
                            next_pc = dst;
                        }
                    }
                    0x26 => {
                        // IFU
                        let b_idx = ((instr >> 22) & 0xF) as usize;
                        if ((self.bool_uniforms >> b_idx) & 1) == 0 {
                            next_pc = ((instr >> 10) & 0xFFF) as usize;
                        }
                    }
                    0x27 => {
                        // IFC
                        let op = (instr >> 22) & 3;
                        let refx = ((instr >> 25) & 1) != 0;
                        let refy = ((instr >> 24) & 1) != 0;
                        if !Self::eval_cond(op, refx, refy, cond_flags) {
                            next_pc = ((instr >> 10) & 0xFFF) as usize;
                        }
                    }
                    0x28 => {
                        // LOOP
                        let i_idx = ((instr >> 22) & 0x3) as usize;
                        let int_u = self.int_uniforms[i_idx];
                        let count = int_u[0] as i32;
                        let init = int_u[1] as i32;
                        let step = int_u[2] as i32;
                        let end_pc = ((instr >> 10) & 0xFFF) as usize;
                        addr_reg[1] = init; // aL
                        if count >= 0 {
                            loop_stack.push((pc + 1, end_pc, count, step));
                        } else {
                            next_pc = end_pc + 1;
                        }
                    }
                    0x2A => {
                        // JMPC
                        let op = (instr >> 22) & 3;
                        let refx = ((instr >> 25) & 1) != 0;
                        let refy = ((instr >> 24) & 1) != 0;
                        if Self::eval_cond(op, refx, refy, cond_flags) {
                            next_pc = ((instr >> 10) & 0xFFF) as usize;
                        }
                    }
                    0x2B => {
                        // JMPU
                        let b_idx = ((instr >> 22) & 0xF) as usize;
                        let inv = (instr & 1) != 0;
                        let cond = ((self.bool_uniforms >> b_idx) & 1) != 0;
                        if cond ^ inv {
                            next_pc = ((instr >> 10) & 0xFFF) as usize;
                        }
                    }
                    // Format 1 / 1u / 1c ALU instructions
                    _ => {
                        let desc_idx = (instr & 0x7F) as usize;
                        let desc = self.swizzles.get(desc_idx).copied().unwrap_or(0);
                        let mask = desc & 0xF;
                        let neg1 = ((desc >> 4) & 1) != 0;
                        let swiz1 = (desc >> 5) & 0xFF;
                        let neg2 = ((desc >> 13) & 1) != 0;
                        let swiz2 = (desc >> 14) & 0xFF;

                        let src2_reg = (instr >> 7) & 0x1F;
                        let src1_reg = (instr >> 12) & 0x7F;
                        let idx = (instr >> 19) & 0x3;
                        let dst_reg = (instr >> 21) & 0x1F;

                        let s1 = Self::apply_swizzle(
                            self.read_src(src1_reg, idx, addr_reg, inputs, &temps),
                            swiz1,
                            neg1,
                        );
                        let s2 = Self::apply_swizzle(
                            self.read_src(src2_reg, 0, addr_reg, inputs, &temps),
                            swiz2,
                            neg2,
                        );

                        match opcode {
                            0x00 => {
                                // ADD
                                let r = [s1[0] + s2[0], s1[1] + s2[1], s1[2] + s2[2], s1[3] + s2[3]];
                                Self::write_dst(dst_reg, mask, r, &mut outputs, &mut temps);
                            }
                            0x01 => {
                                // DP3
                                let d = s1[0] * s2[0] + s1[1] * s2[1] + s1[2] * s2[2];
                                Self::write_dst(dst_reg, mask, [d; 4], &mut outputs, &mut temps);
                            }
                            0x02 => {
                                // DP4
                                let d = s1[0] * s2[0] + s1[1] * s2[1] + s1[2] * s2[2] + s1[3] * s2[3];
                                Self::write_dst(dst_reg, mask, [d; 4], &mut outputs, &mut temps);
                            }
                            0x03 => {
                                // DPH
                                let d = s1[0] * s2[0] + s1[1] * s2[1] + s1[2] * s2[2] + s2[3];
                                Self::write_dst(dst_reg, mask, [d; 4], &mut outputs, &mut temps);
                            }
                            0x04 => {
                                // DST
                                let r = [1.0, s1[1] * s2[1], s1[2], s2[3]];
                                Self::write_dst(dst_reg, mask, r, &mut outputs, &mut temps);
                            }
                            0x05 => {
                                // EX2
                                let v = s1[0].exp2();
                                Self::write_dst(dst_reg, mask, [v; 4], &mut outputs, &mut temps);
                            }
                            0x06 => {
                                // LG2
                                let v = s1[0].log2();
                                Self::write_dst(dst_reg, mask, [v; 4], &mut outputs, &mut temps);
                            }
                            0x07 => {
                                // LIT
                                let r = [
                                    1.0,
                                    s1[0].max(0.0),
                                    if s1[0] > 0.0 {
                                        s1[1].max(0.0).powf(s1[3].clamp(-128.0, 128.0))
                                    } else {
                                        0.0
                                    },
                                    1.0,
                                ];
                                Self::write_dst(dst_reg, mask, r, &mut outputs, &mut temps);
                            }
                            0x08 => {
                                // MUL
                                let r = [s1[0] * s2[0], s1[1] * s2[1], s1[2] * s2[2], s1[3] * s2[3]];
                                Self::write_dst(dst_reg, mask, r, &mut outputs, &mut temps);
                            }
                            0x09 => {
                                // SGE
                                let r = [
                                    if s1[0] >= s2[0] { 1.0 } else { 0.0 },
                                    if s1[1] >= s2[1] { 1.0 } else { 0.0 },
                                    if s1[2] >= s2[2] { 1.0 } else { 0.0 },
                                    if s1[3] >= s2[3] { 1.0 } else { 0.0 },
                                ];
                                Self::write_dst(dst_reg, mask, r, &mut outputs, &mut temps);
                            }
                            0x0A => {
                                // SLT
                                let r = [
                                    if s1[0] < s2[0] { 1.0 } else { 0.0 },
                                    if s1[1] < s2[1] { 1.0 } else { 0.0 },
                                    if s1[2] < s2[2] { 1.0 } else { 0.0 },
                                    if s1[3] < s2[3] { 1.0 } else { 0.0 },
                                ];
                                Self::write_dst(dst_reg, mask, r, &mut outputs, &mut temps);
                            }
                            0x0B => {
                                // FLR
                                let r = [s1[0].floor(), s1[1].floor(), s1[2].floor(), s1[3].floor()];
                                Self::write_dst(dst_reg, mask, r, &mut outputs, &mut temps);
                            }
                            0x0C => {
                                // MAX
                                let r = [
                                    s1[0].max(s2[0]),
                                    s1[1].max(s2[1]),
                                    s1[2].max(s2[2]),
                                    s1[3].max(s2[3]),
                                ];
                                Self::write_dst(dst_reg, mask, r, &mut outputs, &mut temps);
                            }
                            0x0D => {
                                // MIN
                                let r = [
                                    s1[0].min(s2[0]),
                                    s1[1].min(s2[1]),
                                    s1[2].min(s2[2]),
                                    s1[3].min(s2[3]),
                                ];
                                Self::write_dst(dst_reg, mask, r, &mut outputs, &mut temps);
                            }
                            0x0E => {
                                // RCP
                                let v = if s1[0] == 0.0 { f32::INFINITY } else { 1.0 / s1[0] };
                                Self::write_dst(dst_reg, mask, [v; 4], &mut outputs, &mut temps);
                            }
                            0x0F => {
                                // RSQ
                                let v = if s1[0] <= 0.0 { 0.0 } else { 1.0 / s1[0].sqrt() };
                                Self::write_dst(dst_reg, mask, [v; 4], &mut outputs, &mut temps);
                            }
                            0x12 => {
                                // MOVA
                                if (mask & 0x8) != 0 {
                                    addr_reg[0] = s1[0] as i32;
                                }
                            }
                            0x13 => {
                                // MOV
                                Self::write_dst(dst_reg, mask, s1, &mut outputs, &mut temps);
                            }
                            0x2E | 0x2F => {
                                // CMP
                                let cmp_x = (instr >> 24) & 7;
                                let cmp_y = (instr >> 21) & 7;
                                let cmp = |op: u32, a: f32, b: f32| match op {
                                    0 => a == b,
                                    1 => a != b,
                                    2 => a < b,
                                    3 => a <= b,
                                    4 => a > b,
                                    5 => a >= b,
                                    _ => true,
                                };
                                cond_flags[0] = cmp(cmp_x, s1[0], s2[0]);
                                cond_flags[1] = cmp(cmp_y, s1[1], s2[1]);
                            }
                            _ => {}
                        }
                    }
                }
            }

            if let Some(&(_, end_pc, rem, step)) = loop_stack.last() {
                if pc == end_pc {
                    if rem > 0 {
                        let top = loop_stack.last_mut().unwrap();
                        top.2 -= 1;
                        addr_reg[1] += step;
                        next_pc = top.0;
                    } else {
                        loop_stack.pop();
                    }
                }
            }

            if let Some(&(_, end_pc)) = call_stack.last() {
                if pc == end_pc {
                    let (ret_pc, _) = call_stack.pop().unwrap();
                    next_pc = ret_pc;
                }
            }

            pc = next_pc;
        }

        outputs
    }

    /// Translates the uploaded PICA200 vertex shader into WGSL `@vertex` source.
    pub fn translate_vs_to_wgsl(&self) -> String {
        let mut wgsl = String::with_capacity(4096);
        wgsl.push_str(
            "struct VsInput {\n\
             @location(0) v0: vec4<f32>,\n\
             @location(1) v1: vec4<f32>,\n\
             @location(2) v2: vec4<f32>,\n\
             @location(3) v3: vec4<f32>,\n\
             };\n\
             struct VsUniforms {\n\
             c: array<vec4<f32>, 96>,\n\
             };\n\
             @group(0) @binding(0) var<uniform> u: VsUniforms;\n\
             struct VsOutput {\n\
             @builtin(position) pos: vec4<f32>,\n\
             @location(0) color: vec4<f32>,\n\
             @location(1) uv0: vec2<f32>,\n\
             @location(2) uv1: vec2<f32>,\n\
             @location(3) uv2: vec2<f32>,\n\
             };\n\
             @vertex fn vs_main(inp: VsInput) -> VsOutput {\n\
             var v: array<vec4<f32>, 16>;\n\
             var r: array<vec4<f32>, 16>;\n\
             var o: array<vec4<f32>, 16>;\n\
             v[0] = inp.v0; v[1] = inp.v1; v[2] = inp.v2; v[3] = inp.v3;\n",
        );

        let start = (self.entry_point as usize).min(1023);
        for pc in start..1024 {
            let instr = self.program[pc];
            let opcode = (instr >> 26) & 0x3F;
            if opcode == 0x22 {
                break;
            }
            if opcode == 0x21 || instr == 0 {
                continue;
            }
            if opcode < 0x20 {
                let desc_idx = (instr & 0x7F) as usize;
                let desc = self.swizzles.get(desc_idx).copied().unwrap_or(0);
                let mask = desc & 0xF;
                let neg1 = ((desc >> 4) & 1) != 0;
                let swiz1 = (desc >> 5) & 0xFF;
                let neg2 = ((desc >> 13) & 1) != 0;
                let swiz2 = (desc >> 14) & 0xFF;
                let src2_reg = (instr >> 7) & 0x1F;
                let src1_reg = (instr >> 12) & 0x7F;
                let dst_reg = (instr >> 21) & 0x1F;

                if !matches!(opcode, 0x00 | 0x01 | 0x02 | 0x03 | 0x08 | 0x0C | 0x0D | 0x13) {
                    continue;
                }
                if mask != 0 && write_wgsl_dst(&mut wgsl, dst_reg) {
                    if mask == 0xF {
                        wgsl.push_str(" = ");
                        write_wgsl_expr(
                            &mut wgsl, opcode, src1_reg, swiz1, neg1, src2_reg, swiz2, neg2,
                        );
                        wgsl.push_str(";\n");
                    } else {
                        wgsl.push('.');
                        write_wgsl_mask(&mut wgsl, mask);
                        wgsl.push_str(" = (");
                        write_wgsl_expr(
                            &mut wgsl, opcode, src1_reg, swiz1, neg1, src2_reg, swiz2, neg2,
                        );
                        wgsl.push_str(").");
                        write_wgsl_mask(&mut wgsl, mask);
                        wgsl.push_str(";\n");
                    }
                }
            }
        }

        wgsl.push_str(
            "var out: VsOutput;\n\
             out.pos = o[0];\n\
             out.color = o[1];\n\
             out.uv0 = o[2].xy;\n\
             out.uv1 = o[3].xy;\n\
             out.uv2 = o[4].xy;\n\
             return out;\n\
             }\n",
        );
        wgsl
    }
}

#[allow(clippy::too_many_arguments)]
fn write_wgsl_expr(
    out: &mut String,
    opcode: u32,
    src1_reg: u32,
    swiz1: u32,
    neg1: bool,
    src2_reg: u32,
    swiz2: u32,
    neg2: bool,
) {
    match opcode {
        0x00 => {
            out.push('(');
            write_wgsl_src(out, src1_reg, swiz1, neg1);
            out.push_str(" + ");
            write_wgsl_src(out, src2_reg, swiz2, neg2);
            out.push(')');
        }
        0x01 => {
            out.push_str("vec4<f32>(dot((");
            write_wgsl_src(out, src1_reg, swiz1, neg1);
            out.push_str(").xyz, (");
            write_wgsl_src(out, src2_reg, swiz2, neg2);
            out.push_str(").xyz))");
        }
        0x02 => {
            out.push_str("vec4<f32>(dot(");
            write_wgsl_src(out, src1_reg, swiz1, neg1);
            out.push_str(", ");
            write_wgsl_src(out, src2_reg, swiz2, neg2);
            out.push_str("))");
        }
        0x03 => {
            out.push_str("vec4<f32>(dot((");
            write_wgsl_src(out, src1_reg, swiz1, neg1);
            out.push_str(").xyz, (");
            write_wgsl_src(out, src2_reg, swiz2, neg2);
            out.push_str(").xyz) + (");
            write_wgsl_src(out, src2_reg, swiz2, neg2);
            out.push_str(").w)");
        }
        0x08 => {
            out.push('(');
            write_wgsl_src(out, src1_reg, swiz1, neg1);
            out.push_str(" * ");
            write_wgsl_src(out, src2_reg, swiz2, neg2);
            out.push(')');
        }
        0x0C => {
            out.push_str("max(");
            write_wgsl_src(out, src1_reg, swiz1, neg1);
            out.push_str(", ");
            write_wgsl_src(out, src2_reg, swiz2, neg2);
            out.push(')');
        }
        0x0D => {
            out.push_str("min(");
            write_wgsl_src(out, src1_reg, swiz1, neg1);
            out.push_str(", ");
            write_wgsl_src(out, src2_reg, swiz2, neg2);
            out.push(')');
        }
        0x13 => write_wgsl_src(out, src1_reg, swiz1, neg1),
        _ => unreachable!(),
    }
}

fn write_wgsl_src(out: &mut String, reg: u32, swiz: u32, negate: bool) {
    if negate {
        out.push_str("-(");
    }
    if reg < 0x10 {
        let _ = write!(out, "v[{reg}]");
    } else if reg < 0x20 {
        let _ = write!(out, "r[{}]", reg - 0x10);
    } else if reg >= 0x20 && reg - 0x20 < 96 {
        let _ = write!(out, "u.c[{}]", reg - 0x20);
    } else {
        out.push_str("vec4<f32>(0.0)");
    }
    out.push('.');
    const COMPS: [char; 4] = ['x', 'y', 'z', 'w'];
    for i in 0..4 {
        out.push(COMPS[((swiz >> ((3 - i) * 2)) & 3) as usize]);
    }
    if negate {
        out.push(')');
    }
}

fn write_wgsl_dst(out: &mut String, reg: u32) -> bool {
    if reg < 0x10 {
        let _ = write!(out, "o[{reg}]");
        true
    } else if reg < 0x20 {
        let _ = write!(out, "r[{}]", reg - 0x10);
        true
    } else {
        false
    }
}

fn write_wgsl_mask(out: &mut String, mask: u32) {
    if (mask & 8) != 0 {
        out.push('x');
    }
    if (mask & 4) != 0 {
        out.push('y');
    }
    if (mask & 2) != 0 {
        out.push('z');
    }
    if (mask & 1) != 0 {
        out.push('w');
    }
}
