# Nintendo 3DS (`ctr-core`) Architecture & C/C++ Reference Translation Guide

This document defines the architecture, reference repositories, and C/C++-to-Rust translation strategy for **`ctr-core`**, a planned pure-Rust Nintendo 3DS emulator crate for Dust.

Just as `dust-core` uses **GBATEK**, **melonDS**, and **StrikerX3's 3D research** as technical references, `ctr-core` uses **3dbrew**, **Tanuki3DS**, **Panda3DS**, **Azahar**, **Corgi3DS**, and standalone C++ subsystem libraries (**Teakra**, **Nihstro**, **Dynarmic**) as references rather than wrapping external binaries via Libretro.

---

## 1. Specifications & Test Toolchain

* **3dbrew (`https://www.3dbrew.org`)** — The primary hardware and OS specification:
  * Memory map, ARM11 MPCore / ARM9 / DSP architecture.
  * Horizon OS SVCs (System Calls), kernel objects, and IPC service protocols (`srv:`, `gsp::GPU`, `hid:USER`, `apt:U`, `fs:USER`, `dsp::DSP`, `cfg:u`).
  * PICA200 GPU registers, command lists, and vertex/geometry shader ISA.
  * Executable formats: `.3dsx` (homebrew), NCCH / CXI, and NCSD / `.3ds` / `.cci`.
* **`libctru` (`zlib`) & `rust3ds` (`ctru-rs` `zlib`, `cargo-3ds` `MIT/Apache-2.0`)** — Homebrew SDKs:
  * Exact IPC command header word layouts and struct packing sent by real 3DS software.
  * Building tiny deterministic `.3dsx` test ROMs in Rust to unit-test `ctr-core` CPU, SVCs, and GPU.

---

## 2. C/C++ Reference Emulators & Standalone Libraries

Because C and C++ emulator codebases are straightforward to read and translate into safe Rust (`#![forbid(unsafe_code)]` for the Phase 0–2 interpreter and HLE core; any Phase 3 native JIT backend must live in a separate, audited crate that allows `unsafe`), we use a tiered reference set:

| Project | Language | License | Approach | Primary Role for `ctr-core` |
| :--- | :--- | :--- | :--- | :--- |
| **Tanuki3DS** (`burhanr13/Tanuki3DS`) | C (C23) | GPL-3.0 | HLE | **Primary clean-room reference.** Smallest end-to-end 3DS emulator (`src/arm/`, `src/kernel/`, `src/services/`, `src/pica/`). Plain C structs and switch-based IPC dispatch translate cleanly to Rust `struct`/`enum` modules. |
| **Panda3DS** (`wheremyfoodat/Panda3DS`) | C++ | GPL-3.0 | HLE | **Subsystem architecture reference.** Independent from Citra; clean Horizon kernel object model, service abstractions, and PICA200 vertex shader execution. |
| **Azahar** (`azahar-emu/azahar`) | C++ | GPL-3.0+ | HLE | **Completeness & edge-case fallback.** Citra's community successor; consult when commercial titles hit obscure IPC services, timing quirks, or GPU edge cases. |
| **Corgi3DS** (`PSI-Rockin/Corgi3DS`) | C++ | GPL-3.0 | LLE | **Low-level hardware reference.** Useful for verifying raw hardware registers and low-level ARM11/ARM9 boot behavior. |
| **Teakra** (`wwylele/teakra`) | C++ | MIT | LLE DSP | **Standalone DSP library to port to Rust.** Self-contained TeakLite DSP interpreter/disassembler/tester; ideal to translate module-by-module into `ctr-core/src/dsp/`. |
| **Nihstro** (`neobrain/nihstro`) | C++11 | BSD-3-Clause | Shader tools | **Standalone shader parser/disassembler to port to Rust.** Compact `.shbin` (DVLB/DVLE) parser and PICA200 shader ISA decoder; ideal foundation for PICA200 → WGSL translation. |
| **Dynarmic** (`merryhime/dynarmic`, active fork `azahar-emu/dynarmic`) | C++20 | 0BSD | ARM JIT | **Phase 3 JIT reference.** Reference for ARMv6K + VFPv2 IR lowering when moving beyond the Phase 1 safe Rust interpreter. |

---

## 3. Subsystem-to-Reference Translation Matrix

| `ctr-core` Module | Primary Reference(s) | C/C++ → Rust Translation Notes |
| :--- | :--- | :--- |
| `src/loader/` | 3dbrew (`.3dsx`, NCCH), Tanuki3DS | Replace raw pointer casts and packed C structs with explicit little-endian slice readers (`u32::from_le_bytes`) and `thiserror` validation. |
| `src/arm11/` | `core/src/cpu/`, Tanuki3DS `src/arm/`, Dynarmic (later) | Reuse Dust's build-time 4096-entry decode LUT pattern (`core/build.rs`), `proc_bitfield`, and `alu_utils`; **do not** copy `&mut Emu` coupling, ARM9 pipeline interlocks, MPU, or ARMv5 unaligned `LDR` rotation (ARM11 runs with `SCTLR.U = 1`). Extend to ARMv6K (`LDREX*`/`STREX*`/`CLREX`, `GE[3:0]`), VFPv2 (including short-vector `FPSCR.LEN`/`STRIDE` bank wrapping), and `CP15 c13` TLS. |
| `src/memory/` | 3dbrew Memory Map, Tanuki3DS, Panda3DS | Replace C `void*` page tables / `mmap` with safe paged `Vec<u8>` regions and bounds-checked virtual-to-physical translation. Support dual linear heap ranges (`0x1400_0000` pre-8.0 vs `0x3000_0000` 8.0+), `0x1FF8_1000` Shared Page, and `0x1FF8_2000+` per-thread `0x200`-byte TLS (`+0x80` `[u32; 64]` IPC cmdbuf). |
| `src/kernel/` | Tanuki3DS `src/kernel/`, Panda3DS | Translate C handle tables and `KObject*` unions into typed Rust `enum KernelObject` + slot-map/handle table (`0xFFFF_8000`/`0xFFFF_8001` pseudo-handles) and `SvcId` dispatch. Implement cooperative thread scheduling and `svcArbitrateAddress` (`0x22`) for `libctru`/game light-locks. |
| `src/services/` | Tanuki3DS `src/services/`, `libctru`, Azahar | Model IPC command buffers (`[u32; 64]` TLS command area) as safe slice parsers dispatching on `(service_name, command_id)` with handle copy/move, static buffers, and mapped buffers (`0x0400_0000+`). |
| `src/pica200/` | Tanuki3DS `src/pica/`, Panda3DS, Nihstro | Translate 8-byte `(param, header)` command packets and register bitfields into typed Rust structs; start with software framebuffer blit (`gsp::GPU` + VBlank `PDC0`/`PDC1` relay events). On `wgpu 23.0`: pair a **TEV ubershader** (zero stutter) with an **async canonicalized `TevPipelineKey` WGSL cache**; handle **6-stage TEV combiners**, lighting LUTs, Morton 8×8 / ETC1A4 → `Rgba8Unorm` decode, `float24` (`0.0 * Inf = 0.0` `MUL` quirk) + `[-1, 0]` clip Z remap, and **geometry shaders** (CPU GS in Phase 2 → WGSL compute + `draw_indirect` in Phase 3). |
| `src/dsp/` | Teakra (`wwylele/teakra`) | Port Teakra's decoder, registers, and arithmetic units into safe Rust behind a `DspBackend` trait (double-buffered `0x1FF5_0000`/`0x1FF7_0000` shared RAM, 160-sample frames @ ~32.7 kHz); start with 24-voice HLE `dsp::DSP` in Phase 1–2 before Phase 3 LLE Teakra. |

---

## 4. HLE Scope, Encryption & System Assets

* **ARM9 is Skipped in HLE:** Unlike LLE emulators (such as Corgi3DS), HLE 3DS emulators do **not** emulate the ARM9 security/IO processor; Process9, crypto, NAND, and cartridge I/O are replaced by host-side `fs:USER`, `cfg:u`, and `am` services.
* **ROM Encryption Policy (Decoupled Design):** Retail `.3ds`/`.cia` dumps are encrypted (AES-128-CTR with 7.x+ dual-key keyslots `0x2C` + `0x25`/`0x18`/`0x1B` and optional `SeedCrypto` via `seeddb.bin`, using `boot9.bin` / `aes_keys.txt`). To avoid blocking development while keeping release options open, **`ctr-core` depends only on a `ContentSource` trait** (shipping `PlainNcchSource` + `ThreedsxLoader` with zero crypto deps), while an optional **`ctr-crypto`** crate behind a feature flag handles NCSD/CIA/NCCH decryption. At release time, shipping decrypted-only builds (Azahar's legal-risk model) is a single feature toggle.
* **System Assets & `dspfirm.cdc` Nuance:** Commercial 3DS games embed their own DSP firmware binary and pass it to `dsp::DSP::LoadComponent`, so **LLE Teakra does NOT require an external `dspfirm.cdc` for commercial titles**; only homebrew (`libctru`/`ndsp`) expects `sdmc:/3ds/dspfirm.cdc` (for which **`OpenDSP`** is a clean-room open-source replacement). Commercial titles may still need `shared_font.bin` (or an open-source replacement font).
* **Format Gotchas:** In `.3dsx`, `data_size` includes `bss_size` (file data = `data_size - bss_size`) and relocations are in **32-bit words**; in NCCH, compressed ExeFS `.code` uses **Reverse LZSS (`LZrev`, `disp + 3`)** with an 8-byte EOF footer.

---

## 5. Phased `ctr-core` Roadmap

1. **Phase 0 (Workspace & `.3dsx` Loader)**
   * Extract `emu-common` (`EmulatorCore` trait, `ConsoleKind`, `DualScreenSpec`, `InputState`).
   * Implement `EmulatorCore` for `dust-core`.
   * Scaffold `ctr-core` with modular subsystems and a tested `.3dsx` (standard + extended header) parser.
2. **Phase 1 (ARM11 Interpreter & Minimal Horizon HLE — Homebrew Boot)**
   * ARMv6K + VFPv2 interpreter + TLS (`CP15 c13, c0, 3`).
   * Virtual memory mapper for `.3dsx` `.text`/`.rodata`/`.data`/`.bss` and linear heap.
   * Core Horizon SVCs (`ControlMemory`, `ExitProcess`, `SleepThread`, `CreateThread`, `WaitSynchronization1`, `SendSyncRequest`, `ConnectToPort`, `OutputDebugString`).
   * Minimal HLE services (`srv:`, `gsp::GPU` framebuffer blit, `hid:USER`) to boot `.3dsx` homebrew.
3. **Phase 2 (NCCH/CXI Loader, Core Services & PICA200 `wgpu` Pipeline)**
   * Decrypted NCCH/CXI container parsing and ExeFS/RomFS mounting.
   * `fs:USER`, `apt:U`, `cfg:u`, and HLE `dsp::DSP`.
   * PICA200 command processor + Nihstro-ported `.shbin` → WGSL vertex shader translator + TEV combiner generator + geometry-shader fallback.
4. **Phase 3 (Teakra DSP Port & JIT Recompiler)**
   * Port Teakra's TeakLite DSP core for accurate 3DS audio.
   * Add a separate audited dynamic recompiler crate (referencing Dynarmic) for full-speed commercial 3DS titles.
