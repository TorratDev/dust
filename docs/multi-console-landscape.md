# Multi-Console Landscape & Emulation Strategy

This document captures the architectural comparison, HLE/LLE trade-offs, and open-source emulator landscape evaluated when planning multi-console expansion beyond Nintendo DS in **Dust**.

---

## 1. Hardware & OS Comparison vs. Nintendo DS

Extending `dust-core` directly to run 3DS, Wii U, or Switch games is not viable—each console is a distinct hardware and operating system architecture requiring its own core crate. However, frontend infrastructure (windowing, input, audio output, presentation) can be shared behind a common core abstraction.

| Console | CPU | GPU | OS / BIOS / Firmware & Keys | Difficulty vs. DS |
| :--- | :--- | :--- | :--- | :--- |
| **Nintendo DS** *(current)* | ARM9 (67 MHz, ARMv5) + ARM7 (33 MHz, ARMv4) | Fixed-function 2D + simple 3D (software rasterizer or `wgpu`) | Bare-metal + tiny BIOS SWIs (Direct Boot / FreeBIOS HLE works cleanly) | **1× (baseline)** |
| **Nintendo 3DS** | Dual/Quad ARM11 (268–804 MHz, ARMv6K) + ARM9 + TeakLite DSP | **PICA200** (programmable vertex/geometry shaders + 6-stage fixed-function TEV fragment combiners) | **Horizon OS** (microkernel + IPC services: `gsp::GPU`, `hid:USER`, `fs:USER`, `dsp::DSP`, `apt:U`). Retail `.3ds`/`.cia` ROMs are encrypted (`boot9.bin`/`aes_keys.txt` or decrypted `.cci` dumps); `.3dsx` homebrew is unencrypted. | **~10–20×** |
| **Nintendo Wii U** | Tri-core **IBM PowerPC 750 "Espresso"** (1.24 GHz) + Starbuck ARM9 IOSU — *zero ARM overlap with DS* | **AMD Radeon "Latte"** (TeraScale / R700, programmed via **GX2** API) | **Cafe OS** (dynamic RPL loader + ~50 system libraries + GamePad streaming) + Starbuck IOSU (HLE'd by Cemu). `.wud`/`.wux` images need `keys.txt`; `.wua`/Loadiine are decrypted. | **~20–50×** |
| **Nintendo Switch** | Quad-core **ARMv8 64-bit** Cortex-A57 (1.02 GHz base / 1.785 GHz boost; 3 cores for games, 1 reserved for OS) | **Nvidia Tegra X1 / Maxwell** (256 CUDA cores; raw GPFIFO/pushbuffers via `nvdrv` + SASS shader recompiler) | Full **64-bit Horizon OS** (MMU/virtual memory, multithreading, hundreds of IPC services + encrypted `.nsp`/`.xci`/`.nca` titles requiring `prod.keys` & firmware; `.nro` homebrew is unencrypted). | **~50–100×** |

### Key Bottlenecks Beyond Nintendo DS

1. **CPU Speed (JIT Required):** An interpreter in Rust can run a 67 MHz DS at 60 FPS. For 3DS, Wii U, and Switch, a **JIT recompiler** (translating guest instructions to host `x86_64` / `aarch64` machine code at runtime) is required for playable commercial framerates.
2. **Programmable GPUs & `wgpu`/WGSL Limitations:** DS graphics are fixed-function. 3DS, Wii U, and Switch require translating proprietary GPU command buffers and shaders. Importantly, **WGSL/WebGPU deliberately lacks geometry shaders, tessellation, transform feedback, full bindless texture arrays, and 64-bit atomics**:
   - On **3DS**, PICA200 geometry shaders require compute-shader or CPU fallback if targeting `wgpu`/WGSL.
   - On **Wii U** and **Switch**, Maxwell and Latte shaders rely heavily on these features—so a practical Rust GPU backend for Wii U or Switch would almost certainly require raw **Vulkan (`ash`) + SPIR-V** rather than `wgpu`/WGSL alone.
3. **Full Operating Systems (HLE vs. LLE):** DS games talk mostly directly to hardware registers with minimal BIOS SWI calls. 3DS, Wii U, and Switch games run on top of full multitasking OSes, making **High-Level Emulation (HLE)** of system services, filesystems, and kernel objects far more practical than full Low-Level Emulation (LLE) of the OS/BIOS boot chain.

---

## 2. Open-Source Market Landscape (2025–2026)

### Nintendo 3DS
- **Azahar** (`azahar-emu/azahar`, C++, **GPL-3.0+**): Unified community successor to Citra (formed after Citra's 2024 shutdown by merging Lime3DS and PabloMK7's fork). Highest compatibility and broadest edge-case coverage; enforces a decrypted-ROM policy (`.cci`/NCCH/decrypted content).
- **Panda3DS** (`wheremyfoodat/Panda3DS`, C++, **GPL-3.0**): Independent HLE 3DS emulator built from scratch with clean subsystem boundaries.
- **Tanuki3DS** (`burhanr13/Tanuki3DS`, C23, **GPL-3.0**): Minimal, compact HLE 3DS emulator (`src/arm/`, `src/kernel/`, `src/services/`, `src/pica/`), ideal for studying the minimum viable HLE surface.
- **Mikage Developer Edition** (`mikage-emu/mikage-dev`, C++): Released as open source in January 2025 by neobrain; developer-focused (ARM11 interpreter, Vulkan PICA200, Horizon HLE) without end-user builds (sibling repos use GPL-2.0 — avoid direct porting into GPL-3.0 crates).
- **Corgi3DS** (`PSI-Rockin/Corgi3DS`, C++, **GPL-3.0**): Low-Level Emulation (LLE) 3DS emulator, useful for cross-checking raw hardware register and boot behavior.

### Nintendo Wii U
- **Cemu** (`cemu-project/Cemu`, C++, **MPL-2.0**): The undisputed Wii U emulator (open-sourced since v2.0), with mature Vulkan/OpenGL backends and broad compatibility.

### Nintendo Switch
Following the 2024 takedowns of original **Yuzu** and **Ryujinx**, Switch emulation shifted to community-maintained forks:
- **Eden** (C++, **GPL-3.0+**, Yuzu/Sudachi lineage): Active mainstream fork across Windows, Linux, macOS, and Android, hosted on self-hosted Git (`git.eden-emu.dev`).
- **Ryujinx / Ryubing (GreemDev)** (C#, **MIT**, Ryujinx lineage): Active community continuation favored on desktop for accuracy/stability, hosted on Forgejo (`git.ryujinx.app`).
- **Citron / Citron-Neo** (C++, **GPL-3.0+**, Yuzu lineage): Alternative fork, though significantly more volatile after GitHub DMCA takedowns of Citron-Neo repositories.

---

## 3. Architecture Decision for Dust

- **No Libretro Wrapping:** Rather than wrapping external C/C++ binaries via Libretro, Dust keeps its **pure-Rust, per-crate core architecture**.
- **Separate Core Crates Behind `emu-common`:**
  - `dust-core` (`core/`) remains the Nintendo DS core.
  - Future consoles live in dedicated pure-Rust crates (starting with `ctr-core` for 3DS) implementing a shared `emu-common::EmulatorCore` trait (framebuffers, audio, input, reset, console metadata).
- **Clean-Room C/C++ Reference Translation & Licensing:** Just as `dust-core` used **GBATEK**, **melonDS**, and **StrikerX3's 3D research** as technical references, new cores translate documented hardware specs and open-source C/C++ emulators/libraries into idiomatic Rust. Dust (`core/`, `render/`, `frontend/`) is licensed under **GPL-3.0** (while `clients/` are standalone **MIT** crates), which aligns with GPL-3.0 references (Azahar, Panda3DS, Tanuki3DS, Corgi3DS, Eden) and permissive libraries (Teakra `MIT`, Nihstro `BSD-3-Clause`, Dynarmic `0BSD`, Ryujinx `MIT`), while avoiding GPL-2.0-only code contamination.
- **Why 3DS First:** Among 3DS, Wii U, and Switch, **3DS (`ctr-core`)** is the most realistic next pure-Rust core: `.3dsx` homebrew avoids encryption barriers, PICA200 is simpler than Maxwell/Latte, and it introduces **Horizon OS HLE**—the direct predecessor to the Switch's 64-bit Horizon OS.
