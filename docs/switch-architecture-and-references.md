# Nintendo Switch Architecture & Reference Analysis

This document captures the feasibility analysis, hardware/OS requirements, legal/DMCA considerations, and open-source reference landscape for **Nintendo Switch** emulation in the context of **Dust**.

---

## 1. Hardware & OS Overview

* **CPU & Memory Model:** Quad-core **ARMv8.0-A 64-bit** (ARM Cortex-A57 @ **1.02 GHz** base / **1.785 GHz** boost, supporting AArch64 + AArch32 userland). Only **3 of the 4** cores are exposed to games (Core 3 is reserved for Horizon OS).
  * **No `FEAT_LSE` Atomics:** All guest atomics use LL/SC exclusives (`LDAXR`/`STLXR`, 128-bit `LDAXP`/`STLXP` + `CLREX`), requiring a software Exclusive Monitor + `CMPXCHG16B` (16-byte alignment trap!) on `x86_64` hosts.
  * **System Registers & Spaces:** `CNTFRQ_EL0` = 19.2 MHz; `TPIDRRO_EL0` points to the `0x200`-byte Thread Local Region (`0x000..0x100` HIPC command buffer); 4 GiB LPDDR4 (~3285 MiB usable by games) across 32/36/39-bit virtual spaces with 4 KB guest pages (16 KB Apple Silicon / 64 KB ARM64 Linux hosts must fall back to slowmem for sub-host-page permissions); `DC CVAU`/`IC IVAU` require JIT block invalidation.
* **GPU (`GM20B` Tegra X1 / Maxwell):** 256 CUDA cores (307.2 MHz handheld / 768 MHz docked). Guest userland APIs (`NVN`, OpenGL, Vulkan) submit raw **GPFIFO / pushbuffer** command streams through `nvdrv` ioctls (`/dev/nvmap`, `/dev/nvhost-as-gpu` 40-bit GMMU, `/dev/nvhost-gpu`, `/dev/nvhost-ctrl-gpu`) targeting Maxwell 3D (`0xB197`), Compute (`0xB1C0`), 2D (`0x902D`), and DMA (`0xB0B5`) engines, **64×8 GOB block-linear** textures, **ASTC** compression (requiring compute decoding), `mprotect`/VEH page-fault write-tracking, and **Maxwell SASS → SPIR-V** shader recompilation (CFG structurization for unstructured jumps + `SSY`/`SYNC` + predicates).
  * **Rust `wgpu` / WGSL Limitation:** WGSL deliberately lacks geometry shaders, tessellation, transform feedback, full bindless descriptor indexing, 64-bit atomics, dual-source blending, and custom border colors. A practical Switch GPU backend in Rust requires raw **Vulkan (`ash`) + SPIR-V** (`rspirv` + `VK_EXT_extended_dynamic_state{1,2,3}` + `VK_EXT_graphics_pipeline_library` to avoid shader stutter).
* **Operating System:** Full **64-bit Horizon OS** (evolved from 3DS Horizon): per-process MMU, preemptive multithreading (`ArbitrateLock` bit-30 wait tag / `WaitProcessWideKeyAtomic` futex semantics), dual **CMIF + TIPC** (HOS 12.0+ `sm:`) IPC protocols, and hundreds of services (`sm:`, `hid`, `fs` [`fsp-srv`], `nvdrv`, `vi` + `nvnflinger`, `audren`/`aud:u`, `am` [`appletOE`/`appletAE`], `set`, `time`, `acc`, etc.).

---

## 2. JIT Options & Decoupled Crypto / Containers

* **JIT Evaluation (`CpuBackend` trait, interpreter kept as differential oracle):**
  * **Dynarmic** (`azahar-emu/dynarmic`, C++20, `0BSD`): Battle-tested AArch64+AArch32 JIT, but introduces C++ FFI.
  * **ARMeilleure** (Ryujinx/Ryubing, C#, `MIT`): Cleanest architectural reference for Switch ARM64 JIT, tiered compilation, and fastmem.
  * **Cranelift** (`Apache-2.0`, pure Rust): Poor fit for emulator translation blocks (higher block compile latency, no built-in block-linking, awkward NZCV/exclusive-monitor/fastmem modeling).
  * **Custom Pure-Rust IR/JIT** (e.g., `iced-x86` / custom emitter in a single audited `unsafe` submodule): Matches Dust's pure-Rust architecture, though a multi-quarter investment.
* **Decoupled Crate Split (`ContentPackage` trait):**
  * `switch-core` (zero crypto): Directly loads unencrypted **`.nro`** (`NRO0` + `nx-hbloader` `ConfigEntry` ABI) and decrypted **`.nso`** (`NSO0` LZ4 segments) + ExeFS/RomFS trees via `ContentPackage` / `VirtualFs` traits.
  * `switch-shader` (pure Rust SASS → SPIR-V via `rspirv`) & `switch-vk` (raw `ash` + `gpu-allocator`).
  * `switch-crypto-fs` (optional, feature-gated): Isolates `.nca` (reversed-endian AES-XTS header + AES-CTR/BKTR payload), `.nsp` (PFS0), `.xci` (HFS0), `prod.keys`/`title.keys`, and firmware NCAs outside `switch-core`.
* **CI Test Toolchain:** `aarch64-nintendo-switch-freestanding` (`cargo-nx`/`nx-rs`) or `devkitA64`/`libnx` for deterministic `.nro` test binaries with zero retail keys.

---

## 2. BIOS, Firmware, Keys & DMCA §1201 Risk

Unlike the Nintendo DS—where Direct Boot and FreeBIOS SWI HLE let `dust-core` boot commercial ROMs without proprietary dumps—Nintendo Switch emulation has strict system and legal constraints:

* **Encrypted Containers vs. Homebrew:** Switch `.nro` homebrew is unencrypted (similar to `.3dsx` on 3DS), though emulators still require `prod.keys` and firmware to initialize their Horizon OS environment. Commercial Switch software (`.nsp`, `.xci`, `.nca`) and system archives are encrypted and require user-dumped **`prod.keys`** and Switch firmware (fonts, system applets, system archives).
* **Why HLE is Mandatory for Horizon OS:** Emulating the Tegra X1 TrustZone/BootROM/Horizon kernel from scratch at LLE is impractical for running commercial games at full speed. All major Switch emulators HLE the Horizon OS kernel, SVCs, and IPC services while executing guest userland AArch64 code via JIT.
* **DMCA §1201 Legal & Hosting Risk:** Nintendo's 2024–2026 enforcement (Yuzu settlement, Ryujinx shutdown, GitHub DMCA sweeps targeting Citron-Neo and forks) specifically invokes DMCA anti-circumvention over emulators that use cryptographic keys (`prod.keys`) to decrypt retail Switch software. That is why active forks (Eden, Ryubing) moved to self-hosted Git/Forgejo infrastructure.

---

## 3. Open-Source Reference Landscape (2025–2026)

| Project | Language | License | Lineage / Approach | Primary Reference Value |
| :--- | :--- | :--- | :--- | :--- |
| **Switchbrew** (`https://switchbrew.org`) | Docs / Wiki | — | Hardware & OS Spec | Primary documentation for Tegra X1 memory map, Horizon OS SVCs, IPC services, and NCA/NSP/XCI formats. |
| **Ryujinx / Ryubing (GreemDev)** | C# | MIT | Accuracy-focused HLE | Cleanest architectural reference for Horizon OS kernel, IPC services, `nvdrv`, Maxwell GPU, and **ARMeilleure** (custom MIT ARM64 JIT). Hosted on `git.ryujinx.app`. |
| **Eden** | C++ | GPL-3.0+ | Yuzu/Sudachi lineage HLE | Active mainstream fork (Windows, Linux, macOS, Android) focused on performance and broad compatibility. Hosted on `git.eden-emu.dev`. |
| **Citron / Citron-Neo** | C++ | GPL-3.0+ | Yuzu lineage HLE | Alternative fork, though substantially more volatile due to GitHub DMCA takedowns of Citron-Neo repos. |
| **Dynarmic** (`merryhime/dynarmic`, active fork `azahar-emu/dynarmic`) | C++20 | 0BSD | ARM JIT | Reference for AArch64 IR lowering and dynamic recompilation. |

*(Note: None of the Switch emulators ship as standard Libretro cores; all are standalone applications.)*

---

## 4. Practical Status & Path for Dust

* **Complexity:** Estimated at **~50–100×** the scope of Nintendo DS (`dust-core`), making a from-scratch pure-Rust Switch core a multi-year, team-scale effort.
* **Recommended Sequencing:**
  1. Keep `dust-core` as the primary production Nintendo DS core.
  2. Validate multi-console `emu-common` abstractions and **Horizon OS HLE** patterns on **Nintendo 3DS (`ctr-core`)** first (where `.3dsx` homebrew avoids encryption/key barriers and Horizon OS is simpler).
  3. Only consider a `switch-core` crate after `ctr-core`'s Horizon kernel/IPC model, GPU shader pipeline, and JIT architecture are proven—recognizing that a Switch backend will require raw Vulkan (`ash`) + SPIR-V and keeping any key/decryption handling strictly decoupled behind an optional trait or separate module boundary so distribution policy can be evaluated cleanly before release.
