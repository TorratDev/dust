//! PICA200 register file, float24 conversion, and decoded GPU state.

/// Number of 32-bit registers in the PICA200 register file (`0x000..0x300`).
pub const PICA_REG_COUNT: usize = 0x300;

/// Converts a PICA200 24-bit float (`1` sign, `7` exponent bias `63`, `16` mantissa) to IEEE `f32`.
#[inline]
pub fn float24_to_f32(raw: u32) -> f32 {
    let raw = raw & 0x00FF_FFFF;
    let sign = (raw >> 23) & 1;
    let exp = (raw >> 16) & 0x7F;
    let mant = raw & 0xFFFF;
    if exp == 0 && mant == 0 {
        return if sign != 0 { -0.0 } else { 0.0 };
    }
    let f32_bits = if exp == 0 {
        // Subnormal float24 -> normalized f32
        let mut m = mant;
        let mut e = 127i32 - 62;
        while (m & 0x1_0000) == 0 {
            m <<= 1;
            e -= 1;
        }
        m &= 0xFFFF;
        (sign << 31) | ((e as u32) << 23) | (m << 7)
    } else if exp == 0x7F {
        (sign << 31) | (0xFF << 23) | (mant << 7)
    } else {
        let f32_exp = (exp as i32) - 63 + 127;
        (sign << 31) | ((f32_exp as u32) << 23) | (mant << 7)
    };
    f32::from_bits(f32_bits)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PrimitiveMode {
    Triangles = 0,
    TriangleStrip = 1,
    TriangleFan = 2,
    GeometryPrimitive = 3,
}

impl PrimitiveMode {
    pub fn from_raw(val: u32) -> Self {
        match val & 3 {
            0 => Self::Triangles,
            1 => Self::TriangleStrip,
            2 => Self::TriangleFan,
            _ => Self::GeometryPrimitive,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ColorFormat {
    Rgba8 = 0,
    Rgb8 = 1,
    Rgb5551 = 2,
    Rgb565 = 3,
    Rgba4 = 4,
}

impl ColorFormat {
    pub fn from_raw(val: u32) -> Self {
        match val & 7 {
            0 => Self::Rgba8,
            1 => Self::Rgb8,
            2 => Self::Rgb5551,
            3 => Self::Rgb565,
            4 => Self::Rgba4,
            _ => Self::Rgba8,
        }
    }

    pub const fn bytes_per_pixel(self) -> usize {
        match self {
            Self::Rgba8 => 4,
            Self::Rgb8 => 3,
            Self::Rgb5551 | Self::Rgb565 | Self::Rgba4 => 2,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FramebufferConfig {
    pub color_addr: u32,
    pub depth_addr: u32,
    pub width: u32,
    pub height: u32,
    pub color_format: ColorFormat,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    pub x: f32,
    pub y: f32,
    pub half_width: f32,
    pub half_height: f32,
    pub depth_scale: f32,
    pub depth_offset: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TevSource {
    PrimaryColor = 0,
    PrimaryFragmentColor = 1,
    SecondaryFragmentColor = 2,
    Texture0 = 3,
    Texture1 = 4,
    Texture2 = 5,
    Texture3 = 6,
    PreviousBuffer = 13,
    Constant = 14,
    Previous = 15,
}

impl TevSource {
    pub fn from_raw(val: u32) -> Self {
        match val & 0xF {
            0 => Self::PrimaryColor,
            1 => Self::PrimaryFragmentColor,
            2 => Self::SecondaryFragmentColor,
            3 => Self::Texture0,
            4 => Self::Texture1,
            5 => Self::Texture2,
            6 => Self::Texture3,
            13 => Self::PreviousBuffer,
            14 => Self::Constant,
            15 => Self::Previous,
            _ => Self::PrimaryColor,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TevColorOp {
    SrcColor = 0,
    OneMinusSrcColor = 1,
    SrcAlpha = 2,
    OneMinusSrcAlpha = 3,
    SrcR = 4,
    OneMinusSrcR = 5,
    SrcG = 8,
    OneMinusSrcG = 9,
    SrcB = 12,
    OneMinusSrcB = 13,
}

impl TevColorOp {
    pub fn from_raw(val: u32) -> Self {
        match val & 0xF {
            0 => Self::SrcColor,
            1 => Self::OneMinusSrcColor,
            2 => Self::SrcAlpha,
            3 => Self::OneMinusSrcAlpha,
            4 => Self::SrcR,
            5 => Self::OneMinusSrcR,
            8 => Self::SrcG,
            9 => Self::OneMinusSrcG,
            12 => Self::SrcB,
            13 => Self::OneMinusSrcB,
            _ => Self::SrcColor,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TevAlphaOp {
    SrcAlpha = 0,
    OneMinusSrcAlpha = 1,
    SrcR = 2,
    OneMinusSrcR = 3,
    SrcG = 4,
    OneMinusSrcG = 5,
    SrcB = 6,
    OneMinusSrcB = 7,
}

impl TevAlphaOp {
    pub fn from_raw(val: u32) -> Self {
        match val & 0x7 {
            0 => Self::SrcAlpha,
            1 => Self::OneMinusSrcAlpha,
            2 => Self::SrcR,
            3 => Self::OneMinusSrcR,
            4 => Self::SrcG,
            5 => Self::OneMinusSrcG,
            6 => Self::SrcB,
            7 => Self::OneMinusSrcB,
            _ => Self::SrcAlpha,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TevCombinerOp {
    Replace = 0,
    Modulate = 1,
    Add = 2,
    AddSigned = 3,
    Interpolate = 4,
    Subtract = 5,
    Dot3Rgb = 6,
    Dot3Rgba = 7,
    MultiplyThenAdd = 8,
    AddThenMultiply = 9,
}

impl TevCombinerOp {
    pub fn from_raw(val: u32) -> Self {
        match val & 0xF {
            0 => Self::Replace,
            1 => Self::Modulate,
            2 => Self::Add,
            3 => Self::AddSigned,
            4 => Self::Interpolate,
            5 => Self::Subtract,
            6 => Self::Dot3Rgb,
            7 => Self::Dot3Rgba,
            8 => Self::MultiplyThenAdd,
            9 => Self::AddThenMultiply,
            _ => Self::Replace,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TevStage {
    pub color_sources: [TevSource; 3],
    pub alpha_sources: [TevSource; 3],
    pub color_ops: [TevColorOp; 3],
    pub alpha_ops: [TevAlphaOp; 3],
    pub color_combiner: TevCombinerOp,
    pub alpha_combiner: TevCombinerOp,
    pub const_color: [f32; 4],
    pub const_color_raw: u32,
    pub color_scale: f32,
    pub alpha_scale: f32,
    pub color_scale_raw: u8,
    pub alpha_scale_raw: u8,
    pub writes_color_buf: bool,
    pub writes_alpha_buf: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CompareFunc {
    Never = 0,
    Always = 1,
    Equal = 2,
    NotEqual = 3,
    Less = 4,
    LessOrEqual = 5,
    Greater = 6,
    GreaterOrEqual = 7,
}

impl CompareFunc {
    pub fn from_raw(val: u32) -> Self {
        match val & 7 {
            0 => Self::Never,
            1 => Self::Always,
            2 => Self::Equal,
            3 => Self::NotEqual,
            4 => Self::Less,
            5 => Self::LessOrEqual,
            6 => Self::Greater,
            7 => Self::GreaterOrEqual,
            _ => Self::Always,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct AlphaTest {
    pub enabled: bool,
    pub func: CompareFunc,
    pub reference: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BlendConfig {
    pub enabled: bool,
    pub color_eq: u8,
    pub alpha_eq: u8,
    pub src_color: u8,
    pub dst_color: u8,
    pub src_alpha: u8,
    pub dst_alpha: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DepthStencilConfig {
    pub depth_test_enabled: bool,
    pub depth_write_enabled: bool,
    pub depth_func: CompareFunc,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextureFormat {
    Rgba8 = 0,
    Rgb8 = 1,
    Rgb5551 = 2,
    Rgb565 = 3,
    Rgba4 = 4,
    Ia8 = 5,
    Rg8 = 6,
    I8 = 7,
    A8 = 8,
    Ia4 = 9,
    I4 = 10,
    A4 = 11,
    Etc1 = 12,
    Etc1A4 = 13,
}

impl TextureFormat {
    pub fn from_raw(val: u32) -> Self {
        match val & 0xF {
            0 => Self::Rgba8,
            1 => Self::Rgb8,
            2 => Self::Rgb5551,
            3 => Self::Rgb565,
            4 => Self::Rgba4,
            5 => Self::Ia8,
            6 => Self::Rg8,
            7 => Self::I8,
            8 => Self::A8,
            9 => Self::Ia4,
            10 => Self::I4,
            11 => Self::A4,
            12 => Self::Etc1,
            13 => Self::Etc1A4,
            _ => Self::Rgba8,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TextureUnit {
    pub enabled: bool,
    pub addr: u32,
    pub width: u32,
    pub height: u32,
    pub format: TextureFormat,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct VertexAttrConfig {
    pub base_addr: u32,
    pub num_attrs: u8,
}

/// PICA200 3D GPU register file.
#[derive(Clone, Debug)]
pub struct PicaRegs {
    pub regs: [u32; PICA_REG_COUNT],
}

impl Default for PicaRegs {
    fn default() -> Self {
        Self::new()
    }
}

impl PicaRegs {
    pub fn new() -> Self {
        PicaRegs {
            regs: [0; PICA_REG_COUNT],
        }
    }

    #[inline]
    pub fn read(&self, id: u32) -> u32 {
        self.regs.get(id as usize).copied().unwrap_or(0)
    }

    /// Writes `value` into register `id` applying the 4-bit byte-lane `mask`.
    #[inline]
    pub fn write_masked(&mut self, id: u32, value: u32, mask: u32) {
        let Some(slot) = self.regs.get_mut(id as usize) else {
            return;
        };
        let mut bitmask = 0u32;
        if (mask & 0x1) != 0 {
            bitmask |= 0x0000_00FF;
        }
        if (mask & 0x2) != 0 {
            bitmask |= 0x0000_FF00;
        }
        if (mask & 0x4) != 0 {
            bitmask |= 0x00FF_0000;
        }
        if (mask & 0x8) != 0 {
            bitmask |= 0xFF00_0000;
        }
        *slot = (*slot & !bitmask) | (value & bitmask);
    }

    pub fn viewport(&self) -> Viewport {
        let half_width = float24_to_f32(self.read(0x0041));
        let half_height = float24_to_f32(self.read(0x0043));
        let xy = self.read(0x0068);
        let x = (xy & 0x3FF) as f32;
        let y = ((xy >> 16) & 0x3FF) as f32;
        let depth_scale = float24_to_f32(self.read(0x004D));
        let depth_offset = float24_to_f32(self.read(0x004E));
        Viewport {
            x,
            y,
            half_width: if half_width == 0.0 { 200.0 } else { half_width },
            half_height: if half_height == 0.0 { 120.0 } else { half_height },
            depth_scale: if depth_scale == 0.0 { 1.0 } else { depth_scale },
            depth_offset,
        }
    }

    pub fn framebuffer_config(&self) -> FramebufferConfig {
        let dim = self.read(0x011E);
        let width = (dim & 0x7FF).max(1);
        let height = (((dim >> 12) & 0x3FF) + 1).max(1);
        let color_fmt = ColorFormat::from_raw((self.read(0x0117) >> 16) & 0x7);
        let depth_addr = self.read(0x011C) << 3;
        let color_addr = self.read(0x011D) << 3;
        FramebufferConfig {
            color_addr,
            depth_addr,
            width,
            height,
            color_format: color_fmt,
        }
    }

    /// Reads one of the 6 PICA200 TEV stages (`stage` in `0..6`).
    pub fn tev_stage(&self, stage: usize) -> TevStage {
        debug_assert!(stage < 6);
        // Stages 0..3 live at 0x0C0..0x0DF (stride 8), stages 4..5 live at 0x0F0..0x0FF (stride 8).
        let base = if stage < 4 {
            0x0C0 + stage * 8
        } else {
            0x0F0 + (stage - 4) * 8
        } as u32;

        let src_reg = self.read(base);
        let op_reg = self.read(base + 1);
        let comb_reg = self.read(base + 2);
        let const_reg = self.read(base + 3);
        let scale_reg = self.read(base + 4);

        let color_sources = [
            TevSource::from_raw(src_reg & 0xF),
            TevSource::from_raw((src_reg >> 4) & 0xF),
            TevSource::from_raw((src_reg >> 8) & 0xF),
        ];
        let alpha_sources = [
            TevSource::from_raw((src_reg >> 16) & 0xF),
            TevSource::from_raw((src_reg >> 20) & 0xF),
            TevSource::from_raw((src_reg >> 24) & 0xF),
        ];

        let color_ops = [
            TevColorOp::from_raw(op_reg & 0xF),
            TevColorOp::from_raw((op_reg >> 4) & 0xF),
            TevColorOp::from_raw((op_reg >> 8) & 0xF),
        ];
        let alpha_ops = [
            TevAlphaOp::from_raw((op_reg >> 12) & 0x7),
            TevAlphaOp::from_raw((op_reg >> 16) & 0x7),
            TevAlphaOp::from_raw((op_reg >> 20) & 0x7),
        ];

        let color_combiner = TevCombinerOp::from_raw(comb_reg & 0xF);
        let alpha_combiner = TevCombinerOp::from_raw((comb_reg >> 16) & 0xF);

        let const_color = [
            (const_reg & 0xFF) as f32 / 255.0,
            ((const_reg >> 8) & 0xFF) as f32 / 255.0,
            ((const_reg >> 16) & 0xFF) as f32 / 255.0,
            ((const_reg >> 24) & 0xFF) as f32 / 255.0,
        ];

        let color_scale_raw = (scale_reg & 0x3) as u8;
        let alpha_scale_raw = ((scale_reg >> 16) & 0x3) as u8;
        let decode_scale = |s: u8| match s {
            0 => 1.0,
            1 => 2.0,
            2 => 4.0,
            _ => 1.0,
        };

        let buf_mask = (self.read(0x00E0) >> (8 + stage)) & 1;
        let alpha_buf_mask = (self.read(0x00E0) >> (12 + stage)) & 1;

        TevStage {
            color_sources,
            alpha_sources,
            color_ops,
            alpha_ops,
            color_combiner,
            alpha_combiner,
            const_color,
            const_color_raw: const_reg,
            color_scale: decode_scale(color_scale_raw),
            alpha_scale: decode_scale(alpha_scale_raw),
            color_scale_raw,
            alpha_scale_raw,
            writes_color_buf: stage < 4 && buf_mask != 0,
            writes_alpha_buf: stage < 4 && alpha_buf_mask != 0,
        }
    }

    pub fn tev_buffer_color(&self) -> [f32; 4] {
        let raw = self.read(0x00FD);
        [
            (raw & 0xFF) as f32 / 255.0,
            ((raw >> 8) & 0xFF) as f32 / 255.0,
            ((raw >> 16) & 0xFF) as f32 / 255.0,
            ((raw >> 24) & 0xFF) as f32 / 255.0,
        ]
    }

    pub fn alpha_test(&self) -> AlphaTest {
        let raw = self.read(0x0104);
        AlphaTest {
            enabled: (raw & 1) != 0,
            func: CompareFunc::from_raw((raw >> 4) & 7),
            reference: ((raw >> 8) & 0xFF) as u8,
        }
    }

    pub fn blend_config(&self) -> BlendConfig {
        let ctrl = self.read(0x0100);
        let func = self.read(0x0101);
        BlendConfig {
            enabled: ((ctrl >> 8) & 1) != 0,
            color_eq: (func & 0x7) as u8,
            alpha_eq: ((func >> 8) & 0x7) as u8,
            src_color: ((func >> 16) & 0xF) as u8,
            dst_color: ((func >> 20) & 0xF) as u8,
            src_alpha: ((func >> 24) & 0xF) as u8,
            dst_alpha: ((func >> 28) & 0xF) as u8,
        }
    }

    pub fn depth_stencil_config(&self) -> DepthStencilConfig {
        let raw = self.read(0x0107);
        DepthStencilConfig {
            depth_test_enabled: (raw & 1) != 0,
            depth_write_enabled: ((raw >> 12) & 1) != 0,
            depth_func: CompareFunc::from_raw((raw >> 4) & 7),
        }
    }

    pub fn texture_unit(&self, unit: usize) -> TextureUnit {
        let enable_reg = self.read(0x0080);
        let enabled = match unit {
            0 => (enable_reg & 1) != 0,
            1 => (enable_reg & 2) != 0,
            2 => (enable_reg & 4) != 0,
            _ => false,
        };
        let (dim_reg, addr_reg, fmt_reg) = match unit {
            0 => (0x0082, 0x0085, 0x008E),
            1 => (0x0092, 0x0095, 0x0096),
            _ => (0x009A, 0x009D, 0x009E),
        };
        let dim = self.read(dim_reg);
        let height = dim & 0x7FF;
        let width = (dim >> 16) & 0x7FF;
        let addr = self.read(addr_reg) << 3;
        let format = TextureFormat::from_raw(self.read(fmt_reg));
        TextureUnit {
            enabled,
            addr,
            width,
            height,
            format,
        }
    }

    pub fn primitive_mode(&self) -> PrimitiveMode {
        PrimitiveMode::from_raw((self.read(0x025E) >> 8) & 3)
    }

    pub fn vertex_attr_config(&self) -> VertexAttrConfig {
        let base_addr = self.read(0x0200) << 3;
        let num_attrs = ((self.read(0x0202) >> 28) & 0xF) as u8 + 1;
        VertexAttrConfig {
            base_addr,
            num_attrs,
        }
    }
}

/// Computes the Morton (Z-order) index within an 8×8 PICA200 texture tile.
#[inline]
pub const fn morton_index(x: u32, y: u32) -> u32 {
    let x = x & 7;
    let y = y & 7;
    (x & 1)
        | ((y & 1) << 1)
        | ((x & 2) << 1)
        | ((y & 2) << 2)
        | ((x & 4) << 2)
        | ((y & 4) << 3)
}

/// Decodes a single texel at `(x, y)` from a tiled PICA200 texture buffer into normalized `[r, g, b, a]`.
pub fn decode_texture_pixel(
    data: &[u8],
    width: u32,
    height: u32,
    format: TextureFormat,
    x: u32,
    y: u32,
) -> [f32; 4] {
    if width == 0 || height == 0 {
        return [0.0, 0.0, 0.0, 1.0];
    }
    let x = x.min(width - 1);
    let y = y.min(height - 1);
    let tiles_x = (width / 8).max(1);
    let tile_idx = (y / 8) * tiles_x + (x / 8);
    let morton = morton_index(x, y);
    let texel_idx = (tile_idx * 64 + morton) as usize;

    match format {
        TextureFormat::Rgba8 => {
            let off = texel_idx * 4;
            if let Some(s) = data.get(off..off + 4) {
                // PICA200 RGBA8 in memory is ABGR little-endian (A, B, G, R).
                [
                    s[3] as f32 / 255.0,
                    s[2] as f32 / 255.0,
                    s[1] as f32 / 255.0,
                    s[0] as f32 / 255.0,
                ]
            } else {
                [0.0, 0.0, 0.0, 1.0]
            }
        }
        TextureFormat::Rgb8 => {
            let off = texel_idx * 3;
            if let Some(s) = data.get(off..off + 3) {
                [s[2] as f32 / 255.0, s[1] as f32 / 255.0, s[0] as f32 / 255.0, 1.0]
            } else {
                [0.0, 0.0, 0.0, 1.0]
            }
        }
        TextureFormat::Rgb565 => {
            let off = texel_idx * 2;
            if let Some(s) = data.get(off..off + 2) {
                let p = u16::from_le_bytes([s[0], s[1]]);
                let r = ((p >> 11) & 0x1F) as f32 / 31.0;
                let g = ((p >> 5) & 0x3F) as f32 / 63.0;
                let b = (p & 0x1F) as f32 / 31.0;
                [r, g, b, 1.0]
            } else {
                [0.0, 0.0, 0.0, 1.0]
            }
        }
        TextureFormat::Rgb5551 => {
            let off = texel_idx * 2;
            if let Some(s) = data.get(off..off + 2) {
                let p = u16::from_le_bytes([s[0], s[1]]);
                let r = ((p >> 11) & 0x1F) as f32 / 31.0;
                let g = ((p >> 6) & 0x1F) as f32 / 31.0;
                let b = ((p >> 1) & 0x1F) as f32 / 31.0;
                let a = if (p & 1) != 0 { 1.0 } else { 0.0 };
                [r, g, b, a]
            } else {
                [0.0, 0.0, 0.0, 1.0]
            }
        }
        TextureFormat::Rgba4 => {
            let off = texel_idx * 2;
            if let Some(s) = data.get(off..off + 2) {
                let p = u16::from_le_bytes([s[0], s[1]]);
                let r = ((p >> 12) & 0xF) as f32 / 15.0;
                let g = ((p >> 8) & 0xF) as f32 / 15.0;
                let b = ((p >> 4) & 0xF) as f32 / 15.0;
                let a = (p & 0xF) as f32 / 15.0;
                [r, g, b, a]
            } else {
                [0.0, 0.0, 0.0, 1.0]
            }
        }
        TextureFormat::Ia8 => {
            let off = texel_idx * 2;
            if let Some(s) = data.get(off..off + 2) {
                let a = s[0] as f32 / 255.0;
                let i = s[1] as f32 / 255.0;
                [i, i, i, a]
            } else {
                [0.0, 0.0, 0.0, 1.0]
            }
        }
        TextureFormat::I8 => {
            let i = data.get(texel_idx).copied().unwrap_or(0) as f32 / 255.0;
            [i, i, i, 1.0]
        }
        TextureFormat::A8 => {
            let a = data.get(texel_idx).copied().unwrap_or(0) as f32 / 255.0;
            [1.0, 1.0, 1.0, a]
        }
        _ => [1.0, 1.0, 1.0, 1.0],
    }
}
