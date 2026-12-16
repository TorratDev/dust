//! AArch64 + NEON CPU state and 64-bit memory bus trait.

/// Result of executing a single instruction or cycle budget.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepOutcome {
    Continue,
    Svc(u16),
    Halted,
}

/// 64-bit memory bus used by the AArch64 interpreter.
pub trait MemoryBus64 {
    fn read8(&mut self, addr: u64) -> u8;
    fn read16(&mut self, addr: u64) -> u16;
    fn read32(&mut self, addr: u64) -> u32;
    fn read64(&mut self, addr: u64) -> u64;
    fn read128(&mut self, addr: u64) -> u128 {
        let lo = self.read64(addr) as u128;
        let hi = self.read64(addr.wrapping_add(8)) as u128;
        lo | (hi << 64)
    }

    fn write8(&mut self, addr: u64, val: u8);
    fn write16(&mut self, addr: u64, val: u16);
    fn write32(&mut self, addr: u64, val: u32);
    fn write64(&mut self, addr: u64, val: u64);
    fn write128(&mut self, addr: u64, val: u128) {
        self.write64(addr, val as u64);
        self.write64(addr.wrapping_add(8), (val >> 64) as u64);
    }

    fn fetch32(&mut self, addr: u64) -> u32;
}

/// Architectural state of a single AArch64 Cortex-A57 core.
#[repr(C)]
#[derive(Clone, Debug)]
pub struct Arm64State {
    /// General-purpose registers X0..X30.
    pub x: [u64; 31],
    /// Stack pointer (SP_EL0).
    pub sp: u64,
    /// Program counter.
    pub pc: u64,
    /// PSTATE NZCV flags in bits 31..28 (N=31, Z=30, C=29, V=28).
    pub nzcv: u32,
    /// Thread-local storage pointer (RW).
    pub tpidr_el0: u64,
    /// Thread-local storage pointer (RO, points to TLS / ThreadInfo).
    pub tpidrro_el0: u64,
    /// 32x 128-bit NEON/FP registers V0..V31.
    pub v: [u128; 32],
    pub fpcr: u32,
    pub fpsr: u32,
    /// Exclusive monitor address for LDXR/STXR.
    pub exclusive_addr: Option<u64>,
    pub halted: bool,
    pub cycles: u64,
}

impl Default for Arm64State {
    fn default() -> Self {
        Self::new()
    }
}

impl Arm64State {
    pub const FLAG_N: u32 = 1 << 31;
    pub const FLAG_Z: u32 = 1 << 30;
    pub const FLAG_C: u32 = 1 << 29;
    pub const FLAG_V: u32 = 1 << 28;

    pub fn new() -> Self {
        Arm64State {
            x: [0; 31],
            sp: 0,
            pc: 0,
            nzcv: 0,
            tpidr_el0: 0,
            tpidrro_el0: 0,
            v: [0; 32],
            fpcr: 0,
            fpsr: 0,
            exclusive_addr: None,
            halted: false,
            cycles: 0,
        }
    }

    #[inline]
    pub fn get_x(&self, reg: u32) -> u64 {
        if reg < 31 {
            self.x[reg as usize]
        } else {
            0
        }
    }

    #[inline]
    pub fn set_x(&mut self, reg: u32, val: u64) {
        if reg < 31 {
            self.x[reg as usize] = val;
        }
    }

    #[inline]
    pub fn get_x_or_sp(&self, reg: u32) -> u64 {
        if reg < 31 {
            self.x[reg as usize]
        } else {
            self.sp
        }
    }

    #[inline]
    pub fn set_x_or_sp(&mut self, reg: u32, val: u64) {
        if reg < 31 {
            self.x[reg as usize] = val;
        } else {
            self.sp = val;
        }
    }

    #[inline]
    pub fn n(&self) -> bool {
        (self.nzcv & Self::FLAG_N) != 0
    }
    #[inline]
    pub fn z(&self) -> bool {
        (self.nzcv & Self::FLAG_Z) != 0
    }
    #[inline]
    pub fn c(&self) -> bool {
        (self.nzcv & Self::FLAG_C) != 0
    }
    #[inline]
    pub fn v(&self) -> bool {
        (self.nzcv & Self::FLAG_V) != 0
    }

    #[inline]
    pub fn set_nzcv(&mut self, n: bool, z: bool, c: bool, v: bool) {
        self.nzcv = ((n as u32) << 31)
            | ((z as u32) << 30)
            | ((c as u32) << 29)
            | ((v as u32) << 28);
    }

    #[inline]
    pub fn eval_cond(&self, cond: u32) -> bool {
        let res = match cond & 0xE {
            0x0 => self.z(),                        // EQ / NE
            0x2 => self.c(),                        // CS / CC
            0x4 => self.n(),                        // MI / PL
            0x6 => self.v(),                        // VS / VC
            0x8 => self.c() && !self.z(),           // HI / LS
            0xA => self.n() == self.v(),            // GE / LT
            0xC => !self.z() && (self.n() == self.v()), // GT / LE
            0xE => true,                            // AL
            _ => false,
        };
        if (cond & 1) != 0 && (cond & 0xF) != 0xE {
            !res
        } else {
            res
        }
    }

    pub fn serialize(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(31 * 8 + 32 * 16 + 64);
        for &r in &self.x {
            out.extend_from_slice(&r.to_le_bytes());
        }
        out.extend_from_slice(&self.sp.to_le_bytes());
        out.extend_from_slice(&self.pc.to_le_bytes());
        out.extend_from_slice(&self.nzcv.to_le_bytes());
        out.extend_from_slice(&self.tpidr_el0.to_le_bytes());
        out.extend_from_slice(&self.tpidrro_el0.to_le_bytes());
        for &vec in &self.v {
            out.extend_from_slice(&vec.to_le_bytes());
        }
        out.extend_from_slice(&self.fpcr.to_le_bytes());
        out.extend_from_slice(&self.fpsr.to_le_bytes());
        out.push(self.halted as u8);
        out.extend_from_slice(&self.cycles.to_le_bytes());
        out
    }

    pub fn deserialize(&mut self, data: &[u8]) -> Result<(), String> {
        let expected = 31 * 8 + 8 + 8 + 4 + 8 + 8 + 32 * 16 + 4 + 4 + 1 + 8;
        if data.len() < expected {
            return Err("Arm64State buffer too small".to_string());
        }
        let mut off = 0usize;
        let rd_u64 = |o: &mut usize| -> u64 {
            let v = u64::from_le_bytes(data[*o..*o + 8].try_into().unwrap());
            *o += 8;
            v
        };
        let rd_u32 = |o: &mut usize| -> u32 {
            let v = u32::from_le_bytes(data[*o..*o + 4].try_into().unwrap());
            *o += 4;
            v
        };
        for r in &mut self.x {
            *r = rd_u64(&mut off);
        }
        self.sp = rd_u64(&mut off);
        self.pc = rd_u64(&mut off);
        self.nzcv = rd_u32(&mut off);
        self.tpidr_el0 = rd_u64(&mut off);
        self.tpidrro_el0 = rd_u64(&mut off);
        for vec in &mut self.v {
            *vec = u128::from_le_bytes(data[off..off + 16].try_into().unwrap());
            off += 16;
        }
        self.fpcr = rd_u32(&mut off);
        self.fpsr = rd_u32(&mut off);
        self.halted = data[off] != 0;
        off += 1;
        self.cycles = rd_u64(&mut off);
        Ok(())
    }
}
