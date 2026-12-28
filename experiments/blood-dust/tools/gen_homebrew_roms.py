#!/usr/bin/env python3
"""Deterministically generate multi-section homebrew-grade test ROMs for Blood vs Rust parity.

Generates three self-contained, synthetic test ROMs (stdlib only, zero third-party assets):
  - homebrew_ds.nds   : Valid NDS header + MODBUS CRC-16, ARM9 ALU/DMA3/VRAM/IRQ-mask setup + loop,
                        ARM7 WRAM counter loop.
  - homebrew_3ds.3dsx : Valid 3DSX header (code_seg_size at 0x10), .code/.rodata/.data segments,
                        SMDH metadata + icon tiles, ARM11 ALU/VFP/branch/VRAM loop + SVC 0x0A.
  - homebrew_nx.nro   : Valid NRO0 header (page-aligned .text/.rodata/.data/.bss), ASET/NACP block,
                        AArch64 ALU/NEON/memory/branch loop + SVC 0x1E + SVC 0x0A.
"""

from __future__ import annotations

import hashlib
import json
import struct
import sys
from pathlib import Path
from typing import List

# ---------------------------------------------------------------------------
# Minimal ARM (A32) and AArch64 (A64) encoding helpers
# ---------------------------------------------------------------------------

AL = 0xE
NE = 0x1
EQ = 0x0


def _arm_ror_imm(val: int) -> int:
    val &= 0xFFFFFFFF
    for rot in range(16):
        shift = rot * 2
        unrot = ((val << shift) | (val >> (32 - shift))) & 0xFFFFFFFF if shift else val
        if unrot <= 0xFF:
            return (rot << 8) | unrot
    raise ValueError(f"cannot encode ARM rotated imm8: {val:#x}")


def arm_dp_imm(op: int, rd: int, rn: int, imm: int, s: int = 0, cond: int = AL) -> int:
    return (cond << 28) | (1 << 25) | (op << 21) | (s << 20) | (rn << 16) | (rd << 12) | _arm_ror_imm(imm)


def arm_dp_reg(
    op: int, rd: int, rn: int, rm: int, shift_type: int = 0, shift_imm: int = 0, s: int = 0, cond: int = AL
) -> int:
    return (
        (cond << 28)
        | (op << 21)
        | (s << 20)
        | (rn << 16)
        | (rd << 12)
        | ((shift_imm & 0x1F) << 7)
        | ((shift_type & 3) << 5)
        | (rm & 0xF)
    )


def arm_mov_imm(rd: int, imm: int, cond: int = AL) -> int:
    return arm_dp_imm(13, rd, 0, imm, 0, cond)


def arm_mvn_reg(rd: int, rm: int, cond: int = AL) -> int:
    return arm_dp_reg(15, rd, 0, rm, 0, 0, 0, cond)


def arm_add_imm(rd: int, rn: int, imm: int, cond: int = AL) -> int:
    return arm_dp_imm(4, rd, rn, imm, 0, cond)


def arm_sub_imm(rd: int, rn: int, imm: int, s: int = 0, cond: int = AL) -> int:
    return arm_dp_imm(2, rd, rn, imm, s, cond)


def arm_and_imm(rd: int, rn: int, imm: int, cond: int = AL) -> int:
    return arm_dp_imm(0, rd, rn, imm, 0, cond)


def arm_orr_imm(rd: int, rn: int, imm: int, cond: int = AL) -> int:
    return arm_dp_imm(12, rd, rn, imm, 0, cond)


def arm_add_reg(rd: int, rn: int, rm: int, shift_type: int = 0, shift_imm: int = 0, cond: int = AL) -> int:
    return arm_dp_reg(4, rd, rn, rm, shift_type, shift_imm, 0, cond)


def arm_sub_reg(rd: int, rn: int, rm: int, cond: int = AL) -> int:
    return arm_dp_reg(2, rd, rn, rm, 0, 0, 0, cond)


def arm_rsb_reg(rd: int, rn: int, rm: int, shift_type: int = 0, shift_imm: int = 0, cond: int = AL) -> int:
    return arm_dp_reg(3, rd, rn, rm, shift_type, shift_imm, 0, cond)


def arm_eor_reg(rd: int, rn: int, rm: int, shift_type: int = 0, shift_imm: int = 0, cond: int = AL) -> int:
    return arm_dp_reg(1, rd, rn, rm, shift_type, shift_imm, 0, cond)


def arm_orr_reg(rd: int, rn: int, rm: int, cond: int = AL) -> int:
    return arm_dp_reg(12, rd, rn, rm, 0, 0, 0, cond)


def arm_and_reg(rd: int, rn: int, rm: int, cond: int = AL) -> int:
    return arm_dp_reg(0, rd, rn, rm, 0, 0, 0, cond)


def arm_mov_reg(rd: int, rm: int, shift_type: int = 0, shift_imm: int = 0, cond: int = AL) -> int:
    return arm_dp_reg(13, rd, 0, rm, shift_type, shift_imm, 0, cond)


def arm_cmp_reg(rn: int, rm: int, cond: int = AL) -> int:
    return arm_dp_reg(10, 0, rn, rm, 0, 0, 1, cond)


def arm_mul(rd: int, rm: int, rs: int, cond: int = AL) -> int:
    return (cond << 28) | (rd << 16) | (rs << 8) | 0x90 | rm


def arm_ldst_imm(
    rd: int, rn: int, offset: int, is_load: bool, is_byte: bool = False, cond: int = AL
) -> int:
    u = 1 if offset >= 0 else 0
    off = abs(offset)
    if off >= 0x1000:
        raise ValueError(f"ARM load/store offset out of range: {offset:#x}")
    return (
        (cond << 28)
        | (1 << 26)
        | (1 << 24)
        | (u << 23)
        | ((1 if is_byte else 0) << 22)
        | ((1 if is_load else 0) << 20)
        | (rn << 16)
        | (rd << 12)
        | off
    )


def arm_strh_imm(rd: int, rn: int, offset: int = 0, cond: int = AL) -> int:
    u = 1 if offset >= 0 else 0
    off = abs(offset)
    if off > 0xFF:
        raise ValueError(f"ARM halfword offset out of range: {offset:#x}")
    return (
        (cond << 28)
        | (1 << 24)
        | (u << 23)
        | (1 << 22)
        | (rn << 16)
        | (rd << 12)
        | (((off >> 4) & 0xF) << 8)
        | 0xB0
        | (off & 0xF)
    )


def arm_stmia(rn: int, reg_mask: int, cond: int = AL) -> int:
    return (cond << 28) | (1 << 27) | (1 << 23) | (rn << 16) | (reg_mask & 0xFFFF)


def arm_branch(src_idx: int, dst_idx: int, link: bool = False, cond: int = AL) -> int:
    imm24 = (dst_idx - (src_idx + 2)) & 0xFFFFFF
    return (cond << 28) | (0x5 << 25) | ((1 if link else 0) << 24) | imm24


def arm_bx(rm: int, cond: int = AL) -> int:
    return (cond << 28) | 0x012FFF10 | (rm & 0xF)


def arm_svc(imm24: int, cond: int = AL) -> int:
    return (cond << 28) | 0x0F000000 | (imm24 & 0xFFFFFF)


def arm_ldr_lit(rd: int, src_idx: int, lit_idx: int, cond: int = AL) -> int:
    off = (lit_idx - (src_idx + 2)) * 4
    return arm_ldst_imm(rd, 15, off, is_load=True, cond=cond)


def a64_movz(rd: int, imm16: int, shift: int = 0) -> int:
    hw = shift // 16
    return 0xD2800000 | (hw << 21) | ((imm16 & 0xFFFF) << 5) | (rd & 0x1F)


def a64_movk(rd: int, imm16: int, shift: int = 0) -> int:
    hw = shift // 16
    return 0xF2800000 | (hw << 21) | ((imm16 & 0xFFFF) << 5) | (rd & 0x1F)


def a64_add_imm(rd: int, rn: int, imm12: int) -> int:
    return 0x91000000 | ((imm12 & 0xFFF) << 10) | ((rn & 0x1F) << 5) | (rd & 0x1F)


def a64_sub_imm(rd: int, rn: int, imm12: int, set_flags: bool = False) -> int:
    base = 0xF1000000 if set_flags else 0xD1000000
    return base | ((imm12 & 0xFFF) << 10) | ((rn & 0x1F) << 5) | (rd & 0x1F)


def a64_add_reg(rd: int, rn: int, rm: int) -> int:
    return 0x8B000000 | ((rm & 0x1F) << 16) | ((rn & 0x1F) << 5) | (rd & 0x1F)


def a64_sub_reg(rd: int, rn: int, rm: int) -> int:
    return 0xCB000000 | ((rm & 0x1F) << 16) | ((rn & 0x1F) << 5) | (rd & 0x1F)


def a64_eor_reg(rd: int, rn: int, rm: int) -> int:
    return 0xCA000000 | ((rm & 0x1F) << 16) | ((rn & 0x1F) << 5) | (rd & 0x1F)


def a64_orr_reg(rd: int, rn: int, rm: int) -> int:
    return 0xAA000000 | ((rm & 0x1F) << 16) | ((rn & 0x1F) << 5) | (rd & 0x1F)


def a64_and_reg(rd: int, rn: int, rm: int) -> int:
    return 0x8A000000 | ((rm & 0x1F) << 16) | ((rn & 0x1F) << 5) | (rd & 0x1F)


def a64_ldr_uimm(rt: int, rn: int, byte_offset: int) -> int:
    assert byte_offset % 8 == 0
    return 0xF9400000 | (((byte_offset // 8) & 0xFFF) << 10) | ((rn & 0x1F) << 5) | (rt & 0x1F)


def a64_str_uimm(rt: int, rn: int, byte_offset: int) -> int:
    assert byte_offset % 8 == 0
    return 0xF9000000 | (((byte_offset // 8) & 0xFFF) << 10) | ((rn & 0x1F) << 5) | (rt & 0x1F)


def a64_b(src_idx: int, dst_idx: int, link: bool = False) -> int:
    imm26 = (dst_idx - src_idx) & 0x03FFFFFF
    return (0x94000000 if link else 0x14000000) | imm26


def a64_b_cond(src_idx: int, dst_idx: int, cond: int) -> int:
    imm19 = (dst_idx - src_idx) & 0x7FFFF
    return 0x54000000 | (imm19 << 5) | (cond & 0xF)


def a64_br(rn: int) -> int:
    return 0xD61F0000 | ((rn & 0x1F) << 5)


def a64_svc(imm16: int) -> int:
    return 0xD4000001 | ((imm16 & 0xFFFF) << 5)


def a64_dup_4s(vd: int, rn: int) -> int:
    return 0x4E040C00 | ((rn & 0x1F) << 5) | (vd & 0x1F)


def a64_add_4s(vd: int, vn: int, vm: int) -> int:
    return 0x4EA08400 | ((vm & 0x1F) << 16) | ((vn & 0x1F) << 5) | (vd & 0x1F)


# ---------------------------------------------------------------------------
# 1. Nintendo DS (.nds)
# ---------------------------------------------------------------------------


def modbus_crc16(data: bytes) -> int:
    crc = 0xFFFF
    for b in data:
        crc ^= b
        for _ in range(8):
            if crc & 1:
                crc = (crc >> 1) ^ 0xA001
            else:
                crc >>= 1
    return crc & 0xFFFF


def build_homebrew_ds() -> bytes:
    """Build a valid multi-section NDS homebrew ROM with ARM9 & ARM7 code segments.

    ARM9:
      - Configures IRQ mask registers (IME=0 to avoid divergent BIOS IRQ dispatch across cores,
        IE=VBlank, IF ack).
      - Enables LCDC VRAM Bank A (VRAMCNT_A=0x80), POWCNT1=0x8003 (Engine A on top screen),
        and DISPCNT_A=Mode 1 backdrop (palette-driven, guaranteed bit-exact across dust-soft-2d & Blood).
      - Runs a deterministic ALU/multiply/XOR/RAM-buffer loop filling 64 words at 0x0200_1100,
        writes a computed sentinel at 0x0200_1000, copies it to 0x0200_1004 via immediate 32-bit DMA3,
        and writes a deterministic RGB555 pattern into LCDC VRAM Bank A (0x0680_0000) via ARM9 stores.
      - Enters the interactive VBlank-free backdrop loop driven by KEYINPUT (0x0400_0130), updating
        Engine A backdrop color (0x0500_0000) and a frame scratch counter in Main RAM.
    ARM7:
      - Configures IRQ mask registers (IME=0, IE=1, IF=1) and runs a real ALU/WRAM counter loop.
    """
    rom_size = 0x20000  # 128 KiB (device capacity 0)
    arm9_offset = 0x200
    arm9_addr = 0x02000000
    arm7_offset = 0x400
    arm7_addr = 0x02380000

    # ARM9 instruction buffer with symbolic patch points for branches & literal pool
    a9: List[int] = []
    lits: List[int] = []
    lit_patches: List[tuple[int, int, int]] = []  # (insn_idx, rd, lit_slot)

    def add_lit(val: int) -> int:
        slot = len(lits)
        lits.append(val & 0xFFFFFFFF)
        return slot

    def ldr_lit(rd: int, val: int) -> None:
        slot = add_lit(val)
        lit_patches.append((len(a9), rd, slot))
        a9.append(0)

    # Set up I/O base, IRQ masks (IME=0, IE=1, IF=1), VRAMCNT_A=0x80
    a9.append(arm_mov_imm(5, 0x04000000))          # r5 = 0x0400_0000 (IO base)
    a9.append(arm_mov_imm(0, 0))
    a9.append(arm_ldst_imm(0, 5, 0x208, False))    # IME = 0
    a9.append(arm_mov_imm(0, 1))
    a9.append(arm_ldst_imm(0, 5, 0x210, False))    # IE = VBlank
    a9.append(arm_ldst_imm(0, 5, 0x214, False))    # IF ack
    a9.append(arm_mov_imm(0, 0x80))
    a9.append(arm_ldst_imm(0, 5, 0x240, False, is_byte=True))  # VRAMCNT_A = enable LCDC

    # Deterministic ALU/RAM pattern fill: 64 words at 0x0200_1100
    ldr_lit(0, 0x02001100)                         # r0 = RAM buffer dst
    ldr_lit(1, 0x12345678)                         # r1 = seed
    ldr_lit(2, 0x9E3779B1)                         # r2 = multiplier
    a9.append(arm_mov_imm(3, 64))                  # r3 = count
    init_loop_idx = len(a9)
    a9.append(arm_add_reg(1, 1, 3))                # r1 += r3
    a9.append(arm_eor_reg(1, 1, 1, shift_type=1, shift_imm=7))  # r1 ^= r1 >> 7
    a9.append(arm_mul(1, 1, 2))                    # r1 *= 0x9E37_79B1
    a9.append(arm_ldst_imm(1, 0, 0, False))        # STR r1, [r0]
    a9.append(arm_add_imm(0, 0, 4))                # r0 += 4
    a9.append(arm_sub_imm(3, 3, 1, s=1))           # SUBS r3, r3, #1
    a9.append(arm_branch(len(a9), init_loop_idx, cond=NE))

    # Write mixed sentinel at 0x0200_1000 and trigger immediate 32-bit DMA3 -> 0x0200_1004
    ldr_lit(0, 0x02001000)                         # r0 = DMA3 src
    a9.append(arm_and_imm(1, 1, 0xFF))             # r1 = deterministic low byte
    a9.append(arm_orr_imm(1, 1, 0x5A00))           # r1 |= 0x5A00
    a9.append(arm_ldst_imm(1, 0, 0, False))        # STR r1, [0x0200_1000]
    ldr_lit(2, 0x040000D4)                         # r2 = DMA3SAD
    a9.append(arm_add_imm(3, 0, 4))                # r3 = 0x0200_1004 (DMA3DAD)
    ldr_lit(4, 0x84000001)                         # r4 = DMA3CNT (enable, 32-bit, 1 word)
    a9.append(arm_stmia(2, (1 << 0) | (1 << 3) | (1 << 4)))

    # Write 256 words (512 RGB555 pixels) into LCDC VRAM Bank A (0x0680_0000)
    ldr_lit(0, 0x06800000)                         # r0 = VRAM A base
    a9.append(arm_mov_imm(3, 256))                 # r3 = 256 words
    ldr_lit(2, 0x7FFF7FFF)                         # r2 = RGB555 mask
    vram_loop_idx = len(a9)
    a9.append(arm_add_reg(6, 1, 3, shift_type=0, shift_imm=5))
    a9.append(arm_eor_reg(6, 6, 3))
    a9.append(arm_and_reg(6, 6, 2))
    a9.append(arm_ldst_imm(6, 0, 0, False))        # STR r6, [r0]
    a9.append(arm_add_imm(0, 0, 4))
    a9.append(arm_sub_imm(3, 3, 1, s=1))
    a9.append(arm_branch(len(a9), vram_loop_idx, cond=NE))

    # Jump over literal pool to main loop
    b_main_idx = len(a9)
    a9.append(0)
    lit_base = len(a9)
    for val in lits:
        a9.append(val)
    for insn_idx, rd, slot in lit_patches:
        a9[insn_idx] = arm_ldr_lit(rd, insn_idx, lit_base + slot)

    # Main loop: configure DISPCNT_A=Mode 1, POWCNT1=0x8003, update backdrop from KEYINPUT
    main_loop_idx = len(a9)
    a9[b_main_idx] = arm_branch(b_main_idx, main_loop_idx)
    a9.append(arm_mov_imm(6, 0x00010000))          # DISPCNT_A = Mode 1 (no layers, backdrop)
    a9.append(arm_ldst_imm(6, 5, 0x000, False))
    main_lits_patch = len(a9)
    a9.append(0)                                   # ldr r6, =0x8003
    a9.append(arm_ldst_imm(6, 5, 0x304, False))    # POWCNT1 = 0x8003 (Engine A on top)
    a9.append(arm_ldst_imm(6, 5, 0x130, True))     # ldr r6, [KEYINPUT]
    a9.append(arm_mvn_reg(6, 6))                   # pressed = ~KEYINPUT
    a9.append(arm_mov_reg(6, 6, shift_type=0, shift_imm=22))
    a9.append(arm_mov_reg(6, 6, shift_type=1, shift_imm=22))  # & 0x3FF
    a9.append(arm_rsb_reg(6, 6, 6, shift_type=0, shift_imm=5))  # * 31
    a9.append(arm_mov_imm(7, 0x05000000))          # PALETTE A base
    a9.append(arm_strh_imm(6, 7, 0))               # backdrop color
    a9.append(arm_branch(len(a9), main_loop_idx))
    powcnt_lit_idx = len(a9)
    a9.append(0x00008003)
    a9[main_lits_patch] = arm_ldr_lit(6, main_lits_patch, powcnt_lit_idx)

    assert arm9_offset + len(a9) * 4 <= arm7_offset, "ARM9 overlaps ARM7"

    # ARM7 program: IRQ mask setup + real WRAM counter/ALU loop
    a7: List[int] = []
    a7.append(arm_mov_imm(0, 0x04000000))          # r0 = IO7 base
    a7.append(arm_mov_imm(1, 0))
    a7.append(arm_ldst_imm(1, 0, 0x208, False))    # IME7 = 0
    a7.append(arm_mov_imm(1, 1))
    a7.append(arm_ldst_imm(1, 0, 0x210, False))    # IE7 = VBlank
    a7.append(arm_ldst_imm(1, 0, 0x214, False))    # IF7 ack
    a7.append(arm_mov_imm(2, 0x03800000))          # r2 = ARM7 WRAM base
    a7.append(arm_mov_imm(3, 0))                   # r3 = heartbeat counter
    a7_loop_idx = len(a7)
    a7.append(arm_add_imm(3, 3, 1))                # r3 += 1
    a7.append(arm_eor_reg(4, 3, 3, shift_type=0, shift_imm=3))
    a7.append(arm_ldst_imm(4, 2, 0, False))        # STR r4, [0x0380_0000]
    a7.append(arm_branch(len(a7), a7_loop_idx))

    rom = bytearray(rom_size)
    rom[0x000:0x008] = b"DUSTHBDS"
    rom[0x00C:0x010] = b"DHBD"
    rom[0x010:0x012] = b"00"
    rom[0x01E] = 1
    struct.pack_into("<IIII", rom, 0x20, arm9_offset, arm9_addr, arm9_addr, len(a9) * 4)
    struct.pack_into("<IIII", rom, 0x30, arm7_offset, arm7_addr, arm7_addr, len(a7) * 4)
    struct.pack_into("<II", rom, 0x80, arm7_offset + len(a7) * 4, 0x4000)

    for i, w in enumerate(a9):
        struct.pack_into("<I", rom, arm9_offset + i * 4, w & 0xFFFFFFFF)
    for i, w in enumerate(a7):
        struct.pack_into("<I", rom, arm7_offset + i * 4, w & 0xFFFFFFFF)

    crc = modbus_crc16(bytes(rom[:0x15E]))
    struct.pack_into("<H", rom, 0x15E, crc)
    return bytes(rom)


# ---------------------------------------------------------------------------
# 1b. Additional NDS renderer-parity ROMs (BG text 4bpp, OBJ, affine)
# ---------------------------------------------------------------------------


def arm_cmp_imm(rn: int, imm: int, cond: int = AL) -> int:
    return arm_dp_imm(10, 0, rn, imm, s=1, cond=cond)


def arm_tst_imm(rn: int, imm: int, cond: int = AL) -> int:
    return arm_dp_imm(8, 0, rn, imm, s=1, cond=cond)


class _ArmAsm:
    """Tiny symbolic A32 emitter with a trailing literal pool."""

    def __init__(self) -> None:
        self.code: List[int] = []
        self.lits: List[int] = []
        self._lit_fix: List[tuple[int, int, int]] = []
        self._branch_fix: List[tuple[int, str, int, bool]] = []
        self.labels: dict[str, int] = {}
        self._uid = 0

    def new_label(self, prefix: str = "L") -> str:
        self._uid += 1
        return f"{prefix}_{self._uid}"

    def place(self, label: str) -> None:
        self.labels[label] = len(self.code)

    def emit(self, word: int) -> None:
        self.code.append(word & 0xFFFFFFFF)

    def mov_imm(self, rd: int, imm: int) -> None:
        try:
            self.emit(arm_mov_imm(rd, imm))
        except ValueError:
            self.ldr_lit(rd, imm)

    def ldr_lit(self, rd: int, val: int) -> None:
        slot = len(self.lits)
        self.lits.append(val & 0xFFFFFFFF)
        self._lit_fix.append((len(self.code), rd, slot))
        self.code.append(0)

    def b(self, label: str, cond: int = AL, link: bool = False) -> None:
        idx = len(self.code)
        self.code.append(0)
        self._branch_fix.append((idx, label, cond, link))

    def finish(self) -> List[int]:
        lit_base = len(self.code)
        for val in self.lits:
            self.code.append(val)
        for idx, rd, slot in self._lit_fix:
            self.code[idx] = arm_ldr_lit(rd, idx, lit_base + slot)
        for idx, label, cond, link in self._branch_fix:
            self.code[idx] = arm_branch(idx, self.labels[label], link=link, cond=cond)
        return self.code


def _scale_to(asm: _ArmAsm, dst: int, src: int, coef: int) -> None:
    if coef == 1:
        asm.emit(arm_mov_reg(dst, src))
    elif coef == 2:
        asm.emit(arm_mov_reg(dst, src, 0, 1))
    elif coef == 3:
        asm.emit(arm_add_reg(dst, src, src, 0, 1))
    elif coef == 5:
        asm.emit(arm_add_reg(dst, src, src, 0, 2))
    elif coef == 6:
        asm.emit(arm_mov_reg(dst, src, 0, 2))
        asm.emit(arm_add_reg(dst, dst, src, 0, 1))
    elif coef == 7:
        asm.emit(arm_mov_reg(dst, src, 0, 3))
        asm.emit(arm_sub_reg(dst, dst, src))
    else:
        raise ValueError(f"unsupported scale coefficient: {coef}")


def _emit_linear3(
    asm: _ArmAsm,
    dst: int,
    ra: int,
    ca: int,
    rb: int,
    cb: int,
    rc: int,
    cc: int,
    tmp: int,
) -> None:
    _scale_to(asm, dst, ra, ca)
    _scale_to(asm, tmp, rb, cb)
    asm.emit(arm_add_reg(dst, dst, tmp))
    _scale_to(asm, tmp, rc, cc)
    asm.emit(arm_add_reg(dst, dst, tmp))


def _emit_linear2(
    asm: _ArmAsm, dst: int, ra: int, ca: int, rb: int, cb: int, tmp: int
) -> None:
    _scale_to(asm, dst, ra, ca)
    _scale_to(asm, tmp, rb, cb)
    asm.emit(arm_add_reg(dst, dst, tmp))


def _emit_palette(asm: _ArmAsm, base_addr: int, kind: str) -> None:
    asm.mov_imm(0, base_addr)
    asm.ldr_lit(1, 0x2463 if kind == "bg" else 0x0000)
    asm.emit(arm_strh_imm(1, 0, 0))
    asm.emit(arm_add_imm(0, 0, 2))
    asm.mov_imm(1, 1)          # c
    asm.mov_imm(9, 255)        # remaining entries 1..255
    loop = asm.new_label("pal")
    asm.place(loop)
    if kind == "bg":
        # r = (c*7 + 5) & 31
        asm.emit(arm_mov_reg(2, 1, 0, 3))
        asm.emit(arm_sub_reg(2, 2, 1))
        asm.emit(arm_add_imm(2, 2, 5))
        asm.emit(arm_and_imm(2, 2, 31))
        # g = (c*11 + 13) & 31
        asm.emit(arm_mov_reg(3, 1, 0, 3))
        asm.emit(arm_add_reg(3, 3, 1, 0, 1))
        asm.emit(arm_add_reg(3, 3, 1))
        asm.emit(arm_add_imm(3, 3, 13))
        asm.emit(arm_and_imm(3, 3, 31))
        # b = (c*5 + 19) & 31
        asm.emit(arm_add_reg(4, 1, 1, 0, 2))
        asm.emit(arm_add_imm(4, 4, 19))
        asm.emit(arm_and_imm(4, 4, 31))
    else:
        # r = (c*13 + 3) & 31
        asm.emit(arm_mov_reg(2, 1, 0, 3))
        asm.emit(arm_add_reg(2, 2, 1, 0, 2))
        asm.emit(arm_add_reg(2, 2, 1))
        asm.emit(arm_add_imm(2, 2, 3))
        asm.emit(arm_and_imm(2, 2, 31))
        # g = (c*7 + 21) & 31
        asm.emit(arm_mov_reg(3, 1, 0, 3))
        asm.emit(arm_sub_reg(3, 3, 1))
        asm.emit(arm_add_imm(3, 3, 21))
        asm.emit(arm_and_imm(3, 3, 31))
        # b = (c*9 + 11) & 31
        asm.emit(arm_mov_reg(4, 1, 0, 3))
        asm.emit(arm_add_reg(4, 4, 1))
        asm.emit(arm_add_imm(4, 4, 11))
        asm.emit(arm_and_imm(4, 4, 31))
    asm.emit(arm_mov_reg(5, 3, 0, 5))   # g << 5
    asm.emit(arm_mov_reg(6, 4, 0, 10))  # b << 10
    asm.emit(arm_orr_reg(2, 2, 5))
    asm.emit(arm_orr_reg(2, 2, 6))
    asm.emit(arm_orr_imm(2, 2, 0x8000))
    asm.emit(arm_strh_imm(2, 0, 0))
    asm.emit(arm_add_imm(0, 0, 2))
    asm.emit(arm_add_imm(1, 1, 1))
    asm.emit(arm_sub_imm(9, 9, 1, s=1))
    asm.b(loop, cond=NE)


def _emit_tiles4bpp(
    asm: _ArmAsm, base_addr: int, tile_count: int, kind: str
) -> None:
    cfg = {
        "bg0": dict(cond_b=2, cond_delta=1, c0=(5, 3, 2), c1=(7, 2, 3)),
        "bg1": dict(cond_b=1, cond_delta=1, c0=(3, 5, 1), c1=(5, 7, 3)),
        "obj": dict(cond_b=1, cond_delta=2, c0=(3, 5, 7), c1=(7, 2, 3)),
    }[kind]
    asm.mov_imm(0, base_addr)
    asm.mov_imm(8, 0)              # t
    asm.mov_imm(7, tile_count)
    outer = asm.new_label("t4_outer")
    asm.place(outer)
    asm.mov_imm(9, 0)              # y
    asm.mov_imm(11, 8)
    yloop = asm.new_label("t4_y")
    asm.place(yloop)
    asm.mov_imm(10, 0)             # b byte within row (even)
    asm.mov_imm(12, 2)             # 2 halfwords per tile row

    def emit_byte() -> None:
        # r1 = condition base = t + y + cond_b * b
        _scale_to(asm, 1, 10, cfg["cond_b"])
        asm.emit(arm_add_reg(1, 1, 8))
        asm.emit(arm_add_reg(1, 1, 9))
        # r3 = v0
        c0 = cfg["c0"]
        _emit_linear3(asm, 3, 8, c0[0], 9, c0[1], 10, c0[2], 4)
        asm.emit(arm_and_imm(3, 3, 7))
        asm.emit(arm_add_imm(3, 3, 1))
        asm.emit(arm_and_imm(2, 1, 3))
        asm.emit(arm_cmp_imm(2, 0))
        asm.emit(arm_mov_imm(3, 0, cond=EQ))
        # r6 = v1
        c1 = cfg["c1"]
        _emit_linear3(asm, 6, 8, c1[0], 9, c1[1], 10, c1[2], 4)
        asm.emit(arm_and_imm(6, 6, 7))
        asm.emit(arm_add_imm(6, 6, 1))
        asm.emit(arm_add_imm(2, 1, cfg["cond_delta"]))
        asm.emit(arm_and_imm(2, 2, 3))
        asm.emit(arm_cmp_imm(2, 0))
        asm.emit(arm_mov_imm(6, 0, cond=EQ))
        # pack byte into r3
        asm.emit(arm_mov_reg(6, 6, 0, 4))
        asm.emit(arm_orr_reg(3, 3, 6))

    bloop = asm.new_label("t4_b")
    asm.place(bloop)
    # 8-bit writes to VRAM are dropped by the core, so pair bytes into STRH.
    emit_byte()
    asm.emit(arm_mov_reg(5, 3))
    asm.emit(arm_add_imm(10, 10, 1))
    emit_byte()
    asm.emit(arm_mov_reg(3, 3, 0, 8))
    asm.emit(arm_orr_reg(5, 3, 5))
    asm.emit(arm_strh_imm(5, 0, 0))
    asm.emit(arm_add_imm(0, 0, 2))
    asm.emit(arm_add_imm(10, 10, 1))
    asm.emit(arm_sub_imm(12, 12, 1, s=1))
    asm.b(bloop, cond=NE)
    asm.emit(arm_add_imm(9, 9, 1))
    asm.emit(arm_sub_imm(11, 11, 1, s=1))
    asm.b(yloop, cond=NE)
    asm.emit(arm_add_imm(8, 8, 1))
    asm.emit(arm_sub_imm(7, 7, 1, s=1))
    asm.b(outer, cond=NE)


def _emit_bg4_map(asm: _ArmAsm, base_addr: int, variant: int) -> None:
    asm.mov_imm(0, base_addr)
    asm.mov_imm(8, 0)              # ty
    asm.mov_imm(7, 32)
    outer = asm.new_label("map_outer")
    asm.place(outer)
    asm.mov_imm(9, 0)              # tx
    asm.mov_imm(11, 32)
    inner = asm.new_label("map_inner")
    asm.place(inner)
    if variant == 0:
        # cond = (tx + 2*ty) & 7
        asm.emit(arm_mov_reg(2, 8, 0, 1))
        asm.emit(arm_add_reg(2, 2, 9))
        asm.emit(arm_and_imm(2, 2, 7))
        asm.emit(arm_cmp_imm(2, 0))
        # tile = (3*tx + 5*ty) & 31, zero on cond
        _emit_linear2(asm, 4, 9, 3, 8, 5, 5)
        asm.emit(arm_and_imm(4, 4, 31))
        asm.emit(arm_mov_imm(4, 0, cond=EQ))
        # hflip/vflip/palette bank
        asm.emit(arm_and_imm(5, 9, 1))
        asm.emit(arm_mov_reg(5, 5, 0, 10))
        asm.emit(arm_and_imm(6, 8, 1))
        asm.emit(arm_mov_reg(6, 6, 0, 11))
        asm.emit(arm_add_reg(12, 9, 8))
        asm.emit(arm_and_imm(12, 12, 15))
        asm.emit(arm_mov_reg(12, 12, 0, 12))
    else:
        # cond = (tx + ty) & 7
        asm.emit(arm_add_reg(2, 9, 8))
        asm.emit(arm_and_imm(2, 2, 7))
        asm.emit(arm_cmp_imm(2, 0))
        # tile = (7*tx + 3*ty) & 31
        _emit_linear2(asm, 4, 9, 7, 8, 3, 5)
        asm.emit(arm_and_imm(4, 4, 31))
        asm.emit(arm_mov_imm(4, 0, cond=EQ))
        # hflip/vflip from high bits, palette bank from tx + 2*ty
        asm.emit(arm_mov_reg(5, 9, 1, 1))
        asm.emit(arm_and_imm(5, 5, 1))
        asm.emit(arm_mov_reg(5, 5, 0, 10))
        asm.emit(arm_mov_reg(6, 8, 1, 1))
        asm.emit(arm_and_imm(6, 6, 1))
        asm.emit(arm_mov_reg(6, 6, 0, 11))
        asm.emit(arm_mov_reg(12, 8, 0, 1))
        asm.emit(arm_add_reg(12, 12, 9))
        asm.emit(arm_and_imm(12, 12, 15))
        asm.emit(arm_mov_reg(12, 12, 0, 12))
    asm.emit(arm_orr_reg(4, 4, 5))
    asm.emit(arm_orr_reg(4, 4, 6))
    asm.emit(arm_orr_reg(4, 4, 12))
    asm.emit(arm_strh_imm(4, 0, 0))
    asm.emit(arm_add_imm(0, 0, 2))
    asm.emit(arm_add_imm(9, 9, 1))
    asm.emit(arm_sub_imm(11, 11, 1, s=1))
    asm.b(inner, cond=NE)
    asm.emit(arm_add_imm(8, 8, 1))
    asm.emit(arm_sub_imm(7, 7, 1, s=1))
    asm.b(outer, cond=NE)


def _emit_affine_tiles(asm: _ArmAsm, base_addr: int, tile_count: int) -> None:
    asm.mov_imm(0, base_addr)
    asm.mov_imm(8, 0)              # t
    asm.mov_imm(7, tile_count)
    outer = asm.new_label("af_outer")
    asm.place(outer)
    asm.mov_imm(9, 0)              # y
    asm.mov_imm(11, 8)
    yloop = asm.new_label("af_y")
    asm.place(yloop)
    asm.mov_imm(10, 0)             # x (even)
    asm.mov_imm(12, 4)             # 4 halfword pairs per tile row

    def emit_pixel() -> None:
        asm.emit(arm_add_reg(2, 8, 9))
        asm.emit(arm_add_reg(2, 2, 10))
        asm.emit(arm_and_imm(2, 2, 7))
        asm.emit(arm_cmp_imm(2, 0))
        _emit_linear3(asm, 3, 8, 3, 9, 7, 10, 5, 4)
        asm.emit(arm_and_imm(3, 3, 0x3F))
        asm.emit(arm_add_imm(3, 3, 1))
        asm.emit(arm_mov_imm(3, 0, cond=EQ))

    xloop = asm.new_label("af_x")
    asm.place(xloop)
    emit_pixel()
    asm.emit(arm_mov_reg(5, 3))
    asm.emit(arm_add_imm(10, 10, 1))
    emit_pixel()
    asm.emit(arm_mov_reg(3, 3, 0, 8))
    asm.emit(arm_orr_reg(5, 3, 5))
    asm.emit(arm_strh_imm(5, 0, 0))
    asm.emit(arm_add_imm(0, 0, 2))
    asm.emit(arm_add_imm(10, 10, 1))
    asm.emit(arm_sub_imm(12, 12, 1, s=1))
    asm.b(xloop, cond=NE)
    asm.emit(arm_add_imm(9, 9, 1))
    asm.emit(arm_sub_imm(11, 11, 1, s=1))
    asm.b(yloop, cond=NE)
    asm.emit(arm_add_imm(8, 8, 1))
    asm.emit(arm_sub_imm(7, 7, 1, s=1))
    asm.b(outer, cond=NE)


def _emit_affine_map(asm: _ArmAsm, base_addr: int, variant: int) -> None:
    asm.mov_imm(0, base_addr)
    asm.mov_imm(8, 0)              # ty
    asm.mov_imm(7, 32)
    outer = asm.new_label("amap_outer")
    asm.place(outer)
    asm.mov_imm(9, 0)              # tx (even)
    asm.mov_imm(11, 16)            # 16 halfword pairs per map row

    def emit_entry() -> None:
        if variant == 0:
            _emit_linear2(asm, 2, 9, 3, 8, 5, 4)
        else:
            _emit_linear2(asm, 2, 9, 6, 8, 3, 4)
            asm.emit(arm_add_imm(2, 2, 5))
        asm.emit(arm_and_imm(2, 2, 31))

    inner = asm.new_label("amap_inner")
    asm.place(inner)
    emit_entry()
    asm.emit(arm_mov_reg(5, 2))
    asm.emit(arm_add_imm(9, 9, 1))
    emit_entry()
    asm.emit(arm_mov_reg(2, 2, 0, 8))
    asm.emit(arm_orr_reg(5, 2, 5))
    asm.emit(arm_strh_imm(5, 0, 0))
    asm.emit(arm_add_imm(0, 0, 2))
    asm.emit(arm_add_imm(9, 9, 1))
    asm.emit(arm_sub_imm(11, 11, 1, s=1))
    asm.b(inner, cond=NE)
    asm.emit(arm_add_imm(8, 8, 1))
    asm.emit(arm_sub_imm(7, 7, 1, s=1))
    asm.b(outer, cond=NE)


def _sprite_attr(
    x: int,
    y: int,
    tile: int,
    prio: int,
    pal: int,
    size: int = 0,
    xflip: bool = False,
    yflip: bool = False,
    shape: int = 0,
    mode: int = 0,
) -> tuple[int, int, int]:
    attr0 = (y & 0xFF) | ((mode & 3) << 10) | ((shape & 3) << 14)
    attr1 = (
        (x & 0x1FF)
        | ((1 if xflip else 0) << 12)
        | ((1 if yflip else 0) << 13)
        | ((size & 3) << 14)
    )
    attr2 = (tile & 0x3FF) | ((prio & 3) << 10) | ((pal & 15) << 12)
    return attr0, attr1, attr2


def _emit_oam(asm: _ArmAsm, sprites: List[tuple[int, int, int]]) -> None:
    # Disable all 128 OBJs first (normal-OBJ disable bit = attr0 bit 9).
    asm.mov_imm(0, 0x07000000)
    asm.mov_imm(1, 0x0200)
    asm.mov_imm(2, 0)
    asm.mov_imm(3, 128)
    loop = asm.new_label("oam_clear")
    asm.place(loop)
    asm.emit(arm_strh_imm(1, 0, 0))
    asm.emit(arm_strh_imm(2, 0, 2))
    asm.emit(arm_strh_imm(2, 0, 4))
    asm.emit(arm_add_imm(0, 0, 8))
    asm.emit(arm_sub_imm(3, 3, 1, s=1))
    asm.b(loop, cond=NE)
    # Active sprites at OAM entries 0..N-1.
    asm.mov_imm(0, 0x07000000)
    for attr0, attr1, attr2 in sprites:
        asm.ldr_lit(1, (attr0 & 0xFFFF) | ((attr1 & 0xFFFF) << 16))
        asm.ldr_lit(2, attr2 & 0xFFFF)
        asm.emit(arm_ldst_imm(1, 0, 0, False))
        asm.emit(arm_strh_imm(2, 0, 4))
        asm.emit(arm_add_imm(0, 0, 8))


def _make_bg4_sprites() -> List[tuple[int, int, int]]:
    sprites = []
    for i in range(16):
        x = (i * 15 + 13) % 244
        y = (i * 11 + 7) % 180
        large = i in (3, 9, 14)
        tile = ((i & 3) * 4) if large else (i & 15)
        sprites.append(
            _sprite_attr(
                x,
                y,
                tile,
                prio=i % 3,
                pal=(i * 3) & 15,
                size=1 if large else 0,
                xflip=bool(i & 2),
                yflip=bool(i & 4),
            )
        )
    return sprites


def _make_obj_sprites() -> List[tuple[int, int, int]]:
    sprites = []
    for i in range(24):
        x = (i * 23 + 9) % 220
        y = (i * 19 + 5) % 170
        kind = i % 6
        if kind == 0:
            shape, size, tilesz = 0, 1, 4
        elif kind == 1:
            shape, size, tilesz = 1, 0, 2
        elif kind == 2:
            shape, size, tilesz = 2, 0, 2
        else:
            shape, size, tilesz = 0, 0, 1
        if tilesz == 4:
            tile = (i % 4) * 4
        elif tilesz == 2:
            tile = (i % 8) * 2
        else:
            tile = i % 16
        sprites.append(
            _sprite_attr(
                x,
                y,
                tile,
                prio=i % 4,
                pal=(i * 5 + 1) & 15,
                size=size,
                xflip=bool(i & 1),
                yflip=bool(i & 2),
                shape=shape,
            )
        )
    return sprites


def _make_affine_sprites() -> List[tuple[int, int, int]]:
    sprites = []
    for i in range(8):
        x = (i * 29 + 15) % 220
        y = (i * 17 + 11) % 160
        large = i in (2, 6)
        tile = ((i & 3) * 4) if large else (i & 15)
        sprites.append(
            _sprite_attr(
                x,
                y,
                tile,
                prio=i % 3,
                pal=(i * 7 + 2) & 15,
                size=1 if large else 0,
                xflip=bool(i & 1),
                yflip=bool(i & 2),
            )
        )
    return sprites


def _build_arm7_render_loop() -> List[int]:
    a7: List[int] = []
    a7.append(arm_mov_imm(0, 0x04000000))
    a7.append(arm_mov_imm(1, 0))
    a7.append(arm_ldst_imm(1, 0, 0x208, False))    # IME7 = 0
    a7.append(arm_mov_imm(1, 1))
    a7.append(arm_ldst_imm(1, 0, 0x210, False))    # IE7 = VBlank
    a7.append(arm_ldst_imm(1, 0, 0x214, False))    # IF7 ack
    a7.append(arm_mov_imm(2, 0x03800000))          # ARM7 WRAM base
    a7.append(arm_mov_imm(3, 0))
    loop_idx = len(a7)
    a7.append(arm_add_imm(3, 3, 1))
    a7.append(arm_eor_reg(4, 3, 3, shift_type=0, shift_imm=3))
    a7.append(arm_ldst_imm(4, 2, 0, False))
    a7.append(arm_branch(len(a7), loop_idx))
    return a7


def _build_homebrew_ds_render(scene: str) -> bytes:
    asm = _ArmAsm()

    # Common engine setup: IRQs masked, Engine A BG/OBJ VRAM banks mapped, power on.
    asm.mov_imm(4, 0x04000000)
    asm.mov_imm(0, 0)
    asm.emit(arm_ldst_imm(0, 4, 0x208, False))                  # IME = 0
    asm.emit(arm_ldst_imm(0, 4, 0x210, False))                  # IE = 0
    asm.mov_imm(0, 1)
    asm.emit(arm_ldst_imm(0, 4, 0x214, False))                  # IF ack
    asm.mov_imm(0, 0x81)                                        # VRAMCNT_A: A BG
    asm.emit(arm_ldst_imm(0, 4, 0x240, False, is_byte=True))
    asm.mov_imm(0, 0x82)                                        # VRAMCNT_B: A OBJ
    asm.emit(arm_ldst_imm(0, 4, 0x241, False, is_byte=True))
    asm.mov_imm(0, 0x8003)                                      # POWCNT1
    asm.emit(arm_ldst_imm(0, 4, 0x304, False))

    bg_cnts: List[tuple[int, int]] = []
    scrolls: List[tuple[int, int]] = []
    affine_writes: List[tuple[int, int]] = []

    if scene == "bg4":
        _emit_palette(asm, 0x05000000, "bg")
        _emit_palette(asm, 0x05000200, "obj")
        _emit_tiles4bpp(asm, 0x06000000, 32, "bg0")
        _emit_tiles4bpp(asm, 0x06004000, 32, "bg1")
        _emit_bg4_map(asm, 0x06008000, 0)
        _emit_bg4_map(asm, 0x06008800, 1)
        _emit_tiles4bpp(asm, 0x06400000, 16, "obj")
        _emit_oam(asm, _make_bg4_sprites())
        bg_cnts = [(0x08, 0x1001), (0x0A, 0x1106)]  # BG0 prio1, BG1 prio2
        scrolls = [(0x10, 0x00050003), (0x14, 0x0002000B)]
        dispcnt = 0x00011310  # mode0, 1D OBJ, BG0+BG1+OBJ, display mode 1
        title, game_code = b"DUSTHBBG4", b"DBG4"
    elif scene == "obj":
        _emit_palette(asm, 0x05000000, "bg")
        _emit_palette(asm, 0x05000200, "obj")
        _emit_tiles4bpp(asm, 0x06000000, 32, "bg1")
        _emit_bg4_map(asm, 0x06008000, 1)
        _emit_tiles4bpp(asm, 0x06400000, 16, "obj")
        _emit_oam(asm, _make_obj_sprites())
        bg_cnts = [(0x08, 0x1002)]                  # BG0 prio2
        scrolls = [(0x10, 0x00030005)]
        dispcnt = 0x00011110  # mode0, 1D OBJ, BG0+OBJ, display mode 1
        title, game_code = b"DUSTHBOBJ", b"DOBJ"
    elif scene == "affine":
        _emit_palette(asm, 0x05000000, "bg")
        _emit_palette(asm, 0x05000200, "obj")
        _emit_affine_tiles(asm, 0x06000000, 32)
        _emit_affine_map(asm, 0x06008000, 0)
        _emit_affine_map(asm, 0x06008800, 1)
        _emit_tiles4bpp(asm, 0x06400000, 16, "obj")
        _emit_oam(asm, _make_affine_sprites())
        bg_cnts = [
            (0x0C, 0x5001),  # BG2: prio1, char 0, map 0x8000, 256x256 affine
            (0x0E, 0x7102),  # BG3: prio2, char 0, map 0x8800, overflow wrap
        ]
        affine_writes = [
            (0x20, 0xFF8000E0),  # BG2 PA=224, PB=-128
            (0x24, 0x00E00060),  # BG2 PC=96, PD=224
            (0x28, 0x00002000),  # BG2X = 32 px
            (0x2C, 0x00001800),  # BG2Y = 24 px
            (0x30, 0x00000180),  # BG3 PA=384, PB=0
            (0x34, 0x01800000),  # BG3 PC=0, PD=384
            (0x38, 0x00000A00),  # BG3X = 10 px
            (0x3C, 0x00001400),  # BG3Y = 20 px
        ]
        dispcnt = 0x00011C12  # mode2, 1D OBJ, BG2+BG3+OBJ, display mode 1
        title, game_code = b"DUSTHBAFF", b"DAFF"
    else:
        raise ValueError(f"unknown DS render scene: {scene}")

    # Display configuration (reload IO base because data loops clobbered registers).
    asm.mov_imm(4, 0x04000000)
    for offset, value in bg_cnts:
        asm.ldr_lit(1, value)
        asm.emit(arm_strh_imm(1, 4, offset))
    for offset, value in scrolls:
        asm.ldr_lit(1, value)
        asm.emit(arm_ldst_imm(1, 4, offset, False))
    for offset, value in affine_writes:
        asm.ldr_lit(1, value)
        asm.emit(arm_ldst_imm(1, 4, offset, False))
    asm.ldr_lit(1, dispcnt)
    asm.emit(arm_ldst_imm(1, 4, 0x000, False))

    main_loop = asm.new_label("main")
    asm.place(main_loop)
    asm.b(main_loop)

    a9 = asm.finish()
    a7 = _build_arm7_render_loop()

    rom_size = 0x40000
    arm9_offset = 0x200
    arm7_offset = 0x8000
    arm9_addr = 0x02000000
    arm7_addr = 0x02380000
    assert arm9_offset + len(a9) * 4 <= arm7_offset, "ARM9 overlaps ARM7"

    rom = bytearray(rom_size)
    rom[0x000 : 0x000 + len(title)] = title
    rom[0x00C:0x010] = game_code
    rom[0x010:0x012] = b"00"
    rom[0x01E] = 1
    struct.pack_into("<IIII", rom, 0x20, arm9_offset, arm9_addr, arm9_addr, len(a9) * 4)
    struct.pack_into("<IIII", rom, 0x30, arm7_offset, arm7_addr, arm7_addr, len(a7) * 4)
    struct.pack_into("<II", rom, 0x80, arm7_offset + len(a7) * 4, 0x4000)

    for i, w in enumerate(a9):
        struct.pack_into("<I", rom, arm9_offset + i * 4, w & 0xFFFFFFFF)
    for i, w in enumerate(a7):
        struct.pack_into("<I", rom, arm7_offset + i * 4, w & 0xFFFFFFFF)

    crc = modbus_crc16(bytes(rom[:0x15E]))
    struct.pack_into("<H", rom, 0x15E, crc)
    return bytes(rom)


def build_homebrew_ds_bg4() -> bytes:
    return _build_homebrew_ds_render("bg4")


def build_homebrew_ds_obj() -> bytes:
    return _build_homebrew_ds_render("obj")


def build_homebrew_ds_affine() -> bytes:
    return _build_homebrew_ds_render("affine")


# ---------------------------------------------------------------------------
# 1c. NDS 3D renderer-parity ROM (GX geometry + textured quad + soft raster)
# ---------------------------------------------------------------------------


def _ds_3d_tex_color(c: int) -> int:
    r = (c * 3 + 1) & 31
    g = (c * 5 + 3) & 31
    b = (c * 7 + 5) & 31
    return 0x8000 | r | (g << 5) | (b << 10)


def _ds_3d_texture_words() -> List[int]:
    # 16x16 4bpp (16-color palette) texture, 2 texels per byte, 8 bytes/row.
    data = bytearray(128)
    for ty in range(16):
        for tx in range(16):
            idx = (tx * 3 + ty * 5 + ((tx * ty) >> 1) + 1) & 15
            byte_i = ty * 8 + (tx >> 1)
            data[byte_i] |= idx << (4 if (tx & 1) else 0)
    return [int.from_bytes(data[i : i + 4], "little") for i in range(0, len(data), 4)]


def _ds_3d_tex_palette_words() -> List[int]:
    words = []
    for pair in range(8):
        lo = _ds_3d_tex_color(pair * 2)
        hi = _ds_3d_tex_color(pair * 2 + 1)
        words.append(lo | (hi << 16))
    return words


def _emit_store_words(asm: _ArmAsm, addr: int, words: List[int]) -> None:
    asm.mov_imm(0, addr)
    for word in words:
        asm.ldr_lit(1, word)
        asm.emit(arm_ldst_imm(1, 0, 0, False))
        asm.emit(arm_add_imm(0, 0, 4))


def build_homebrew_ds_3d() -> bytes:
    """Build a deterministic NDS 3D parity ROM.

    Maps VRAM bank A (MST=3, offset 0) to 3D texture VRAM and bank E (MST=3) to
    texture palette VRAM after filling them through temporary BG/LCDC CPU
    mappings. Bank B (MST=1, offset 0) holds a deterministic BG1 4bpp pattern
    that sits behind the 3D layer (and keeps the framebuffer non-uniform in
    harnesses without a 3D rasterizer). A full-screen 16x16 4bpp textured quad
    is rebuilt and swapped every frame; the ARM9 polls DISPSTAT9 VBlank edges
    so both event-driven (Rust) and frame-sliced (Blood) schedulers latch one
    identical display list per frame.
    """
    asm = _ArmAsm()

    # IRQ masks + temporary BG mapping of bank A to upload texture bytes.
    asm.mov_imm(4, 0x04000000)
    asm.mov_imm(0, 0)
    asm.emit(arm_ldst_imm(0, 4, 0x208, False))                  # IME = 0
    asm.emit(arm_ldst_imm(0, 4, 0x210, False))                  # IE = 0
    asm.mov_imm(0, 1)
    asm.emit(arm_ldst_imm(0, 4, 0x214, False))                  # IF ack
    asm.mov_imm(0, 0x81)                                        # VRAMCNT_A: BG 0 (temp)
    asm.emit(arm_ldst_imm(0, 4, 0x240, False, is_byte=True))
    _emit_store_words(asm, 0x06000000, _ds_3d_texture_words())
    asm.mov_imm(0, 0x83)                                        # VRAMCNT_A: texture 0
    asm.emit(arm_ldst_imm(0, 4, 0x240, False, is_byte=True))

    # Bank E: temporary LCDC mapping (0x06880000) to upload texture palette.
    asm.mov_imm(0, 0x80)                                        # VRAMCNT_E: LCDC (temp)
    asm.emit(arm_ldst_imm(0, 4, 0x244, False, is_byte=True))
    _emit_store_words(asm, 0x06880000, _ds_3d_tex_palette_words())
    asm.mov_imm(0, 0x83)                                        # VRAMCNT_E: texture palette
    asm.emit(arm_ldst_imm(0, 4, 0x244, False, is_byte=True))

    # Bank B: BG VRAM for the 2D BG1 fallback pattern.
    asm.mov_imm(0, 0x81)                                        # VRAMCNT_B: BG 0
    asm.emit(arm_ldst_imm(0, 4, 0x241, False, is_byte=True))
    _emit_palette(asm, 0x05000000, "bg")
    _emit_tiles4bpp(asm, 0x06000000, 32, "bg1")
    _emit_bg4_map(asm, 0x06008000, 1)

    # Display and 3D rendering-engine setup (data loops clobbered r4).
    asm.mov_imm(4, 0x04000000)
    asm.ldr_lit(0, 0x800F)                                      # POWCNT1: display+2D+3D
    asm.emit(arm_ldst_imm(0, 4, 0x304, False))
    asm.mov_imm(0, 0)                                           # BG0 (3D) prio 0
    asm.emit(arm_strh_imm(0, 4, 0x08))
    asm.ldr_lit(0, 0x1001)                                      # BG1 prio 1, map 0x8000
    asm.emit(arm_strh_imm(0, 4, 0x0A))
    asm.mov_imm(0, 0)                                           # BG1 scroll 0,0
    asm.emit(arm_ldst_imm(0, 4, 0x14, False))
    asm.mov_imm(0, 1)                                           # DISP3DCNT: texture on
    asm.emit(arm_strh_imm(0, 4, 0x060))
    asm.ldr_lit(0, 0x001F2882)                                  # clear RGB5 + alpha 31
    asm.emit(arm_ldst_imm(0, 4, 0x350, False))
    asm.ldr_lit(0, 0x00007FFF)                                  # clear depth far
    asm.emit(arm_ldst_imm(0, 4, 0x354, False))
    asm.ldr_lit(0, 0x00010308)                                  # mode1, BG0 3D, BG1
    asm.emit(arm_ldst_imm(0, 4, 0x000, False))

    def gx(cmd: int, *params: int) -> None:
        asm.ldr_lit(1, cmd)
        asm.emit(arm_ldst_imm(1, 4, 0x400, False))
        for param in params:
            asm.ldr_lit(1, param & 0xFFFFFFFF)
            asm.emit(arm_ldst_imm(1, 4, 0x400, False))

    main_loop = asm.new_label("main")
    asm.place(main_loop)

    gx(0x10, 0)                                                 # MTX_MODE projection
    gx(0x15)                                                    # MTX_IDENTITY
    gx(0x10, 1)                                                 # MTX_MODE position
    gx(0x15)                                                    # MTX_IDENTITY
    gx(0x10, 3)                                                 # MTX_MODE texture
    gx(0x15)                                                    # MTX_IDENTITY
    gx(0x60, 0xBFFF0000)                                        # VIEWPORT 0,0..255,191
    gx(0x20, 0x00007FFF)                                        # COLOR white
    gx(0x29, 0x001F00C0)                                        # alpha 31, front+back
    gx(0x2A, 0x0C900000)                                        # 16x16 16-color (4bpp) tex
    gx(0x2B, 0)                                                 # PLTT_BASE 0
    gx(0x40, 1)                                                 # BEGIN_VTXS QUADS
    for x, y, u, v in (
        (-4096, 4096, 0, 0),                                    # TL
        (4096, 4096, 255, 0),                                   # TR
        (4096, -4096, 255, 255),                                # BR
        (-4096, -4096, 0, 255),                                 # BL
    ):
        gx(0x22, (u & 0xFFFF) | ((v & 0xFFFF) << 16))
        gx(0x23, (x & 0xFFFF) | ((y & 0xFFFF) << 16), 0)
    gx(0x41)                                                    # END_VTXS
    gx(0x50, 0)                                                 # SWAP_BUFFERS

    wait_set = asm.new_label("vbset")
    asm.place(wait_set)
    asm.emit(arm_ldst_imm(6, 4, 0x4, True))                     # DISPSTAT9
    asm.emit(arm_tst_imm(6, 1))
    asm.b(wait_set, cond=EQ)
    wait_clear = asm.new_label("vbclr")
    asm.place(wait_clear)
    asm.emit(arm_ldst_imm(6, 4, 0x4, True))
    asm.emit(arm_tst_imm(6, 1))
    asm.b(wait_clear, cond=NE)
    asm.b(main_loop)

    a9 = asm.finish()
    a7 = _build_arm7_render_loop()

    rom_size = 0x40000
    arm9_offset = 0x200
    arm7_offset = 0x8000
    arm9_addr = 0x02000000
    arm7_addr = 0x02380000
    assert arm9_offset + len(a9) * 4 <= arm7_offset, "ARM9 overlaps ARM7"

    title, game_code = b"DUSTHB3D", b"D3D0"
    rom = bytearray(rom_size)
    rom[0x000 : 0x000 + len(title)] = title
    rom[0x00C:0x010] = game_code
    rom[0x010:0x012] = b"00"
    rom[0x01E] = 1
    struct.pack_into("<IIII", rom, 0x20, arm9_offset, arm9_addr, arm9_addr, len(a9) * 4)
    struct.pack_into("<IIII", rom, 0x30, arm7_offset, arm7_addr, arm7_addr, len(a7) * 4)
    struct.pack_into("<II", rom, 0x80, arm7_offset + len(a7) * 4, 0x4000)
    for i, w in enumerate(a9):
        struct.pack_into("<I", rom, arm9_offset + i * 4, w & 0xFFFFFFFF)
    for i, w in enumerate(a7):
        struct.pack_into("<I", rom, arm7_offset + i * 4, w & 0xFFFFFFFF)
    crc = modbus_crc16(bytes(rom[:0x15E]))
    struct.pack_into("<H", rom, 0x15E, crc)
    return bytes(rom)


# ---------------------------------------------------------------------------
# 2. Nintendo 3DS (.3dsx)
# ---------------------------------------------------------------------------


def build_homebrew_3ds() -> bytes:
    """Build a valid multi-section 3DSX homebrew executable with SMDH metadata."""
    header_size = 0x2C
    reloc_hdr_size = 0x08

    # ARM11 code mapped at 0x0010_0000; rodata at 0x0010_1000; data at 0x0010_2000.
    code: List[int] = []
    # GSP top FB setup
    code.extend([
        arm_mov_imm(4, 0x10000000),                # r4 = HID_SHARED_MEM
        arm_mov_imm(2, 0x1F000000),                # r2 = VRAM_BASE
        arm_mov_imm(12, 0x10000000),
        arm_add_imm(12, 12, 0x4000),
        arm_add_imm(12, 12, 0x0200),               # r12 = GSP_SHARED_MEM + 0x200
        arm_mov_imm(0, 0),
        arm_ldst_imm(0, 12, 0x00, False),
        arm_ldst_imm(0, 12, 0x04, False),
        arm_ldst_imm(2, 12, 0x08, False),          # fb_addr_left = VRAM_BASE
        arm_ldst_imm(0, 12, 0x0C, False),
        arm_mov_imm(1, 0x3C0),                     # stride = 240 * 4 = 960
        arm_ldst_imm(1, 12, 0x10, False),
        arm_ldst_imm(0, 12, 0x14, False),          # RGBA8
        arm_ldst_imm(0, 12, 0x18, False),
        # VFP constants: s0=1.0, s1=0.5, s2=2.0
        arm_mov_imm(0, 0x3F800000),
        0xEE000A10,                                # VMOV s0, r0
        arm_mov_imm(0, 0x3F000000),
        0xEE000A90,                                # VMOV s1, r0
        arm_mov_imm(0, 0x40000000),
        0xEE010A10,                                # VMOV s2, r0
        # Load .rodata (0x0010_1000) and .data (0x0010_2000)
        arm_mov_imm(12, 0x00100000),
        arm_add_imm(12, 12, 0x1000),               # r12 = .rodata base
        arm_ldst_imm(5, 12, 0x00, True),           # r5 = seed from .rodata[0]
        arm_ldst_imm(7, 12, 0x04, True),           # r7 = mult from .rodata[4]
        arm_add_imm(1, 12, 0x1000),                # r1 = .data base (0x0010_2000)
        arm_ldst_imm(9, 1, 0x00, True),            # r9 = initial accumulator from .data[0]
        arm_ldst_imm(9, 13, -4, False),            # store scratch on stack
        arm_mov_imm(8, 0),                         # r8 = iter
        arm_mov_imm(10, 0),                        # r10 = VRAM byte offset
    ])

    # Main loop
    loop_idx = len(code)
    code.extend([
        arm_ldst_imm(3, 4, 0x1C, True),            # r3 = HID pad bits
        arm_add_imm(8, 8, 1),                      # iter += 1
        # Mix from .rodata table entry ((iter & 7) << 2)
        arm_and_imm(0, 8, 7),
        arm_add_reg(0, 12, 0, shift_type=0, shift_imm=2),
        arm_ldst_imm(0, 0, 0, True),               # r0 = rodata[iter & 7]
        arm_eor_reg(5, 5, 0),
        arm_eor_reg(5, 5, 3),
        arm_add_reg(5, 5, 8),
        arm_mul(5, 5, 7),
    ])
    bl_mix_idx = len(code)
    code.append(0)                                 # BL mix_helper
    code.extend([
        # Update .data global and stack scratch
        arm_ldst_imm(9, 13, -4, True),
        arm_add_reg(9, 9, 5),
        arm_ldst_imm(9, 13, -4, False),
        arm_add_imm(1, 12, 0x1000),
        arm_ldst_imm(9, 1, 0x00, False),
        # VFP math
        0xEE302A20,                                # VADD.F32 s4, s0, s1
        0xEE622A01,                                # VMUL.F32 s5, s4, s2
        0xEE320AC0,                                # VSUB.F32 s0, s5, s0
        0xEE120A90,                                # VMOV r0, s5
        # Compose 4 RGBA8 pixels and write to VRAM
        arm_eor_reg(6, 5, 0),
        arm_orr_imm(6, 6, 0xFF),
        arm_mov_reg(10, 10, shift_type=0, shift_imm=16),
        arm_mov_reg(10, 10, shift_type=1, shift_imm=18),
        arm_mov_reg(10, 10, shift_type=0, shift_imm=2),  # r10 &= 0xFFFC
        arm_add_reg(11, 2, 10),
        arm_ldst_imm(6, 11, 0x00, False),
        arm_add_reg(6, 6, 9),
        arm_orr_imm(6, 6, 0xFF),
        arm_ldst_imm(6, 11, 0x04, False),
        arm_eor_reg(6, 6, 3),
        arm_orr_imm(6, 6, 0xFF),
        arm_ldst_imm(6, 11, 0x08, False),
        arm_add_reg(6, 6, 8),
        arm_orr_imm(6, 6, 0xFF),
        arm_ldst_imm(6, 11, 0x0C, False),
        arm_add_imm(10, 10, 16),
        arm_sub_reg(5, 5, 9),
        # SVC 0x0A SleepThread(0)
        arm_mov_imm(0, 0),
        arm_mov_imm(1, 0),
        arm_svc(0x0A),
        arm_branch(len(code), loop_idx),
    ])

    # Subroutine: mix_helper (called via BL / BX LR)
    mix_fn_idx = len(code)
    code[bl_mix_idx] = arm_branch(bl_mix_idx, mix_fn_idx, link=True)
    code.extend([
        arm_add_reg(5, 5, 5, shift_type=0, shift_imm=3),
        arm_eor_reg(5, 5, 8, shift_type=1, shift_imm=1),
        arm_add_imm(5, 5, 0x37),
        arm_bx(14),
    ])

    code_bytes = b"".join(struct.pack("<I", w & 0xFFFFFFFF) for w in code)

    # .rodata segment (256 bytes): mixing table + ASCII tag
    rodata = bytearray(256)
    ro_table = [
        0x12345678,
        0x9E3779B1,
        0x85EBCA6B,
        0xC2B2AE35,
        0x27D4EB2F,
        0x165667B1,
        0xA24BAED5,
        0x9FB21C65,
    ]
    for i, val in enumerate(ro_table):
        struct.pack_into("<I", rodata, i * 4, val)
    banner = b"DUST_HOMEBREW_3DS_RODATA"
    rodata[0x40 : 0x40 + len(banner)] = banner

    # .data segment (256 bytes): initialized writable globals
    data_seg = bytearray(256)
    struct.pack_into("<IIII", data_seg, 0, 0xCAFEBABE, 0x01020304, 0x55AA55AA, 0x00000001)

    seg_start = header_size + 3 * reloc_hdr_size
    smdh_offset = seg_start + len(code_bytes) + len(rodata) + len(data_seg)
    smdh_size = 0x36C0

    out = bytearray(smdh_offset + smdh_size)
    out[0:4] = b"3DSX"
    struct.pack_into("<HHII", out, 0x04, header_size, reloc_hdr_size, 0, 0)
    # code_seg_size MUST be at 0x10 (NOT 0x14!)
    struct.pack_into("<IIII", out, 0x10, len(code_bytes), len(rodata), len(data_seg), 0)
    struct.pack_into("<III", out, 0x20, smdh_offset, smdh_size, 0)

    pos = seg_start
    out[pos : pos + len(code_bytes)] = code_bytes
    pos += len(code_bytes)
    out[pos : pos + len(rodata)] = rodata
    pos += len(rodata)
    out[pos : pos + len(data_seg)] = data_seg

    # SMDH block (0x36C0 bytes)
    smdh = memoryview(out)[smdh_offset : smdh_offset + smdh_size]
    smdh[0:4] = b"SMDH"
    short_title = "DustHomebrew3DS".encode("utf-16-le")
    long_title = "Dust Lab Homebrew 3DS Parity ROM".encode("utf-16-le")
    publisher = "DustLab".encode("utf-16-le")
    for slot_base in (0x008, 0x208):  # JP and EN slots
        smdh[slot_base : slot_base + len(short_title)] = short_title
        smdh[slot_base + 0x80 : slot_base + 0x80 + len(long_title)] = long_title
        smdh[slot_base + 0x180 : slot_base + 0x180 + len(publisher)] = publisher
    # Deterministic small (24x24 RGB565 @ 0x2040) & large (48x48 RGB565 @ 0x24C0) icon tiles
    for i in range(0, 0x480, 2):
        struct.pack_into("<H", smdh, 0x2040 + i, ((i * 17) ^ 0x5A5A) & 0xFFFF)
    for i in range(0, 0x1200, 2):
        struct.pack_into("<H", smdh, 0x24C0 + i, ((i * 31) ^ 0x3C3C) & 0xFFFF)

    return bytes(out)


# ---------------------------------------------------------------------------
# 3. Nintendo Switch (.nro)
# ---------------------------------------------------------------------------


def build_homebrew_nx() -> bytes:
    """Build a valid page-aligned multi-section NRO0 homebrew with ASET/NACP metadata."""
    header_size = 0x80
    text_off = header_size
    text_size = 0x0F80  # ends cleanly on 4 KiB page boundary 0x1000
    ro_off = 0x1000
    ro_size = 0x1000
    data_off = 0x2000
    data_size = 0x1000
    bss_size = 0x1000
    nro_size = data_off + data_size  # 0x3000

    nacp_offset = 0x38
    nacp_size = 0x4000
    total_size = nro_size + nacp_offset + nacp_size

    code: List[int] = [
        # X1 = HID_SHARED_MEM (0x1800_0000)
        a64_movz(1, 0),
        a64_movk(1, 0x1800, 16),
        # X11 = stack scratch (0x0EFF_F000)
        a64_movz(11, 0xF000),
        a64_movk(11, 0x0EFF, 16),
        # X12 = .rodata (0x0800_1000)
        a64_movz(12, 0x1000),
        a64_movk(12, 0x0800, 16),
        # X13 = .data (0x0800_2000)
        a64_movz(13, 0x2000),
        a64_movk(13, 0x0800, 16),
        # Load seed/multiplier from .rodata and initial state from .data
        a64_ldr_uimm(4, 12, 0),                    # X4 = rodata[0]
        a64_ldr_uimm(7, 12, 8),                    # X7 = rodata[1]
        a64_ldr_uimm(8, 13, 0),                    # X8 = data[0]
        a64_str_uimm(8, 11, 0),                    # init stack scratch
        # NEON vector init
        a64_dup_4s(0, 4),                          # DUP V0.4S, W4
        a64_dup_4s(1, 7),                          # DUP V1.4S, W7
        a64_movz(5, 0),                            # X5 = iter
        a64_movz(9, 0),
        a64_movz(10, 0),
        # Outer loop count = 1024 iterations (~418k cycles ≈ 21 frames at 20k cycles/frame before SVC 0x0A)
        a64_movz(14, 1024),
    ]

    loop_idx = len(code)
    code.extend([
        a64_ldr_uimm(2, 1, 8),                     # HID buttons
        a64_ldr_uimm(3, 1, 16),                    # HID left stick
        a64_add_imm(5, 5, 1),
        a64_eor_reg(4, 4, 2),
        a64_add_reg(4, 4, 3),
        a64_add_reg(4, 4, 5),
        a64_sub_reg(8, 4, 7),
        a64_orr_reg(9, 8, 2),
        a64_and_reg(10, 9, 7),
        a64_ldr_uimm(6, 11, 0),
        a64_add_reg(6, 6, 10),
        a64_str_uimm(6, 11, 0),
        a64_str_uimm(6, 13, 0),                    # update .data[0]
        a64_dup_4s(0, 4),                          # NEON broadcast
        a64_add_4s(2, 0, 1),                       # NEON vector add
        a64_svc(0x1E),                             # GetSystemTick -> X0
        a64_add_reg(4, 4, 0),
    ])
    bl_helper_idx = len(code)
    code.append(0)                                 # BL alu_mix_sub
    code.extend([
        a64_sub_imm(14, 14, 1, set_flags=True),    # SUBS X14, X14, #1
        a64_b_cond(len(code), loop_idx, NE),       # B.NE loop
        a64_str_uimm(4, 13, 8),                    # store final result to .data[1]
        a64_svc(0x0A),                             # SleepThread (halts cleanly in both cores)
        a64_b(len(code), len(code)),               # B . (safety trap)
    ])

    # Helper subroutine: deterministic ALU mixing (runs inner loop via SUBS/B.NE)
    helper_idx = len(code)
    code[bl_helper_idx] = a64_b(bl_helper_idx, helper_idx, link=True)
    code.extend([
        a64_movz(15, 24),
    ])
    inner_idx = len(code)
    code.extend([
        a64_add_reg(4, 4, 8),
        a64_eor_reg(4, 4, 9),
        a64_sub_reg(8, 8, 10),
        a64_add_imm(8, 8, 7),
        a64_eor_reg(9, 9, 4),
        a64_add_reg(9, 9, 8),
        a64_orr_reg(10, 10, 9),
        a64_add_imm(10, 10, 13),
        a64_sub_imm(9, 9, 3),
        a64_eor_reg(10, 10, 4),
        a64_add_reg(4, 4, 10),
        a64_sub_imm(4, 4, 1),
        a64_add_reg(8, 8, 4),
        a64_eor_reg(8, 8, 10),
        a64_sub_imm(15, 15, 1, set_flags=True),
        a64_b_cond(len(code), inner_idx, NE),
        a64_br(30),
    ])

    assert len(code) * 4 <= text_size, f"NX .text overflow: {len(code) * 4} > {text_size}"

    out = bytearray(total_size)
    # NRO0 crt0 header: branch to +0x80 at 0x00, magic "NRO0" at 0x10
    struct.pack_into("<II", out, 0x00, a64_b(0, 0x20), 0)
    out[0x10:0x14] = b"NRO0"
    struct.pack_into("<I", out, 0x18, nro_size)
    struct.pack_into(
        "<IIIIIII",
        out,
        0x20,
        text_off,
        text_size,
        ro_off,
        ro_size,
        data_off,
        data_size,
        bss_size,
    )

    for i, w in enumerate(code):
        struct.pack_into("<I", out, text_off + i * 4, w & 0xFFFFFFFF)

    # .rodata (0x1000..0x2000)
    struct.pack_into(
        "<QQQQ",
        out,
        ro_off,
        0x0000000012345678,
        0x000000009E3779B1,
        0xBF58476D1CE4E5B9,
        0x94D049BB133111EB,
    )
    nx_banner = b"DUST_HOMEBREW_NX_RODATA"
    out[ro_off + 0x40 : ro_off + 0x40 + len(nx_banner)] = nx_banner

    # .data (0x2000..0x3000)
    struct.pack_into("<QQ", out, data_off, 0x00000000CAFEBEEF, 0x0123456789ABCDEF)

    # ASET header + NACP block
    aset = nro_size
    out[aset : aset + 4] = b"ASET"
    struct.pack_into("<I", out, aset + 0x04, 0)
    struct.pack_into("<QQ", out, aset + 0x18, nacp_offset, nacp_size)
    nacp = aset + nacp_offset
    title = b"DustHomebrewNX"
    publisher = b"DustLab"
    out[nacp : nacp + len(title)] = title
    out[nacp + 0x200 : nacp + 0x200 + len(publisher)] = publisher

    return bytes(out)


def _sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def main(argv: List[str]) -> int:
    default_out = Path(__file__).resolve().parent.parent / "target" / "roms"
    out_dir = Path(argv[1]) if len(argv) > 1 else default_out
    if len(argv) > 2:
        sys.stderr.write("usage: gen_homebrew_roms.py [out_dir]\n")
        return 1

    out_dir.mkdir(parents=True, exist_ok=True)
    artifacts = [
        ("ds", "homebrew_ds.nds", build_homebrew_ds()),
        ("3ds", "homebrew_3ds.3dsx", build_homebrew_3ds()),
        ("switch", "homebrew_nx.nro", build_homebrew_nx()),
        ("ds", "homebrew_ds_bg4.nds", build_homebrew_ds_bg4()),
        ("ds", "homebrew_ds_obj.nds", build_homebrew_ds_obj()),
        ("ds", "homebrew_ds_affine.nds", build_homebrew_ds_affine()),
        ("ds", "homebrew_ds_3d.nds", build_homebrew_ds_3d()),
    ]
    summary = []
    for console, filename, payload in artifacts:
        path = out_dir / filename
        path.write_bytes(payload)
        summary.append(
            {
                "console": console,
                "path": str(path),
                "size": len(payload),
                "sha256": _sha256(payload),
            }
        )

    print(json.dumps({"out_dir": str(out_dir), "roms": summary}, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
