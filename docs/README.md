# Dust Research Wiki & Multi-Console Documentation

This directory serves as the persistent knowledge base for **Dust** — documenting hardware research, open-source emulator comparisons, HLE/LLE trade-offs, and multi-console architecture plans.

## Console Support Status

| Console | Status | Core / Crate | Notes |
| :--- | :--- | :--- | :--- |
| **Nintendo DS** | **Implemented** | [`core/`](../core/Cargo.toml) (`dust-core`) | Mature ARM9/ARM7 core with interpreter (JIT stubbed in `core/src/cpu/jit.rs`), software & `wgpu` 2D/3D renderers, Desktop, Web, and Headless/gRPC frontends, plus standalone MIT MCP, RL, and Rust clients. |
| **Nintendo 3DS** | **Researched & Architected** | Planned `ctr-core` | Pure-Rust HLE core design (no Libretro), referencing 3dbrew, Tanuki3DS, Panda3DS, Azahar, Teakra, Nihstro, and Dynarmic. |
| **Nintendo Switch** | **Feasibility Documented** | Long-term | Tegra X1 / ARMv8 / 64-bit Horizon OS HLE, `prod.keys`/firmware requirements, DMCA risks, and open-source landscape (Eden, Ryujinx/Ryubing, Citron) documented. |
| **Nintendo Wii U** | **Feasibility Documented** | Long-term | PowerPC Espresso / Radeon "Latte" (GX2) / Cafe OS + Starbuck ARM9 IOSU analysis and open-source Cemu (`MPL-2.0`) reference documented. |

## Documents

- [Multi-Console Landscape & Strategy](multi-console-landscape.md) — Hardware/OS comparison across DS, 3DS, Wii U, and Switch, HLE vs. LLE trade-offs, open-source market overview, and Dust's pure-Rust per-crate architecture.
- [Nintendo 3DS (`ctr-core`) Architecture & C/C++ References](3ds-architecture-and-references.md) — 3dbrew specs, C/C++ reference emulators and standalone libraries, subsystem translation matrix, and phased roadmap.
- [Nintendo Switch Architecture & References](switch-architecture-and-references.md) — Tegra X1 / ARMv8 / Horizon OS overview, firmware & cryptographic key requirements, open-source references, and long-term path for Dust.
- [Dust Integration Realities, Risks & Blind-Spots](dust-integration-and-risks.md) — Audit of current DS coupling across `frontend/`, `proto/`, and `clients/`, `wgpu`/gRPC/`panic="abort"` landmines, savestate/RL limits, and phased integration checklist.
- [Multi-Console Solution Blueprint & Graphics Comparison](multi-console-solution-blueprint.md) — Concrete engineering blueprint solving core traits, `FramePresenter` (`wgpu 23.0` vs. `vulkano` vs. `ash`/`emu-vk`), `dust_agent.proto` v2, `HybridFastmem`, unified JIT, decoupled crypto, and zero-copyright CI.
