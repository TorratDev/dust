//! ARM11 (ARMv6K + VFPv2) CPU register state, CPSR flags, and MemoryBus trait.

pub const CPSR_N: u32 = 1 << 31;
pub const CPSR_Z: u32 = 1 << 30;
pub const CPSR_C: u32 = 1 << 29;
pub const CPSR_V: u32 = 1 << 28;
pub const CPSR_Q: u32 = 1 << 27;
pub const CPSR_E: u32 = 1 << 9;
pub const CPSR_T: u32 = 1 << 5;
pub const CPSR_MODE_USER: u32 = 0x10;

/// Memory bus interface used by both the ARM11 interpreter and Cranelift JIT.
pub trait MemoryBus {
    fn read8(&mut self, addr: u32) -> u8;
    fn read16(&mut self, addr: u32) -> u16;
    fn read32(&mut self, addr: u32) -> u32;
    fn write8(&mut self, addr: u32, val: u8);
    fn write16(&mut self, addr: u32, val: u16);
    fn write32(&mut self, addr: u32, val: u32);
    fn fetch16(&mut self, addr: u32) -> u16;
    fn fetch32(&mut self, addr: u32) -> u32;
}

/// `#[repr(C)]` ARM11 + VFPv2 register file for direct Cranelift JIT field access.
#[repr(C)]
#[derive(Clone, Debug)]
pub struct Arm11State {
    pub r: [u32; 16],
    pub cpsr: u32,
    pub tls_base: u32,
    pub tpidrurw: u32,
    pub exclusive_valid: u32,
    pub exclusive_addr: u32,
    pub vfp_s: [u32; 32],
    pub fpscr: u32,
    pub fpexc: u32,
    pub cycles: u64,
    pub halted: u32,
    pub pending_svc: u32,
    pub has_pending_svc: u32,
}

impl Default for Arm11State {
    fn default() -> Self {
        Self::new()
    }
}

impl Arm11State {
    pub fn new() -> Self {
        Arm11State {
            r: [0; 16],
            cpsr: CPSR_MODE_USER,
            tls_base: 0,
            tpidrurw: 0,
            exclusive_valid: 0,
            exclusive_addr: 0,
            vfp_s: [0; 32],
            fpscr: 0,
            fpexc: 0x4000_0000, // VFP enabled
            cycles: 0,
            halted: 0,
            pending_svc: 0,
            has_pending_svc: 0,
        }
    }

    #[inline]
    pub fn is_thumb(&self) -> bool {
        (self.cpsr & CPSR_T) != 0
    }

    #[inline]
    pub fn set_thumb(&mut self, thumb: bool) {
        if thumb {
            self.cpsr |= CPSR_T;
        } else {
            self.cpsr &= !CPSR_T;
        }
    }

    #[inline]
    pub fn set_nz(&mut self, val: u32) {
        self.cpsr = (self.cpsr & !(CPSR_N | CPSR_Z))
            | (val & CPSR_N)
            | if val == 0 { CPSR_Z } else { 0 };
    }

    #[inline]
    pub fn set_flag(&mut self, mask: u32, set: bool) {
        if set {
            self.cpsr |= mask;
        } else {
            self.cpsr &= !mask;
        }
    }

    #[inline]
    pub fn flag(&self, mask: u32) -> bool {
        (self.cpsr & mask) != 0
    }

    #[inline]
    pub fn pc(&self) -> u32 {
        self.r[15]
    }

    #[inline]
    pub fn set_pc(&mut self, pc: u32) {
        self.r[15] = pc;
    }

    /// Reads an ARMv6K register; `r[15]` returns `PC + 8` (ARM) or `PC + 4` (Thumb).
    #[inline]
    pub fn read_reg_pc_offset(&self, reg: usize) -> u32 {
        if reg == 15 {
            self.r[15].wrapping_add(if self.is_thumb() { 4 } else { 8 })
        } else {
            self.r[reg]
        }
    }

    #[inline]
    pub fn write_pc_interwork(&mut self, addr: u32) {
        self.set_thumb((addr & 1) != 0);
        self.r[15] = if (addr & 1) != 0 {
            addr & !1
        } else {
            addr & !3
        };
    }

    #[inline]
    pub fn vfp_read_f32(&self, s: usize) -> f32 {
        f32::from_bits(self.vfp_s[s & 31])
    }

    #[inline]
    pub fn vfp_write_f32(&mut self, s: usize, val: f32) {
        self.vfp_s[s & 31] = val.to_bits();
    }

    #[inline]
    pub fn vfp_read_f64(&self, d: usize) -> f64 {
        let base = (d & 15) * 2;
        let lo = self.vfp_s[base] as u64;
        let hi = self.vfp_s[base + 1] as u64;
        f64::from_bits(lo | (hi << 32))
    }

    #[inline]
    pub fn vfp_write_f64(&mut self, d: usize, val: f64) {
        let base = (d & 15) * 2;
        let bits = val.to_bits();
        self.vfp_s[base] = bits as u32;
        self.vfp_s[base + 1] = (bits >> 32) as u32;
    }
}

/// Evaluates an ARM 4-bit condition code against CPSR.
#[inline]
pub fn cond_passed(cpsr: u32, cond: u32) -> bool {
    let n = (cpsr & CPSR_N) != 0;
    let z = (cpsr & CPSR_Z) != 0;
    let c = (cpsr & CPSR_C) != 0;
    let v = (cpsr & CPSR_V) != 0;
    match cond & 0xF {
        0x0 => z,              // EQ
        0x1 => !z,             // NE
        0x2 => c,              // CS / HS
        0x3 => !c,             // CC / LO
        0x4 => n,              // MI
        0x5 => !n,             // PL
        0x6 => v,              // VS
        0x7 => !v,             // VC
        0x8 => c && !z,        // HI
        0x9 => !c || z,        // LS
        0xA => n == v,         // GE
        0xB => n != v,         // LT
        0xC => !z && (n == v), // GT
        0xD => z || (n != v),  // LE
        0xE => true,           // AL
        _ => true,             // NV / unconditional encoding
    }
}
