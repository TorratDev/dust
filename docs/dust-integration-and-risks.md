# Dust Integration Realities, Cross-Cutting Risks & Blind-Spots

This document captures the codebase audit and cross-cutting architectural, operational, and legal risks identified when planning multi-console support (`ctr-core` for 3DS and potential `switch-core` for Switch) inside **Dust**.

---

## 1. Current DS Coupling in Dust

There is currently **no core abstraction layer** between `dust-core` and Dust's frontends/clients (34 files in `frontend/desktop` and 17 files in `frontend/agent` import `dust_core` directly):

* **Hardcoded `256×192` Dual-Screen Framebuffer:** `dust_core::gpu::{Framebuffer, SCREEN_WIDTH, SCREEN_HEIGHT}` is baked into `frontend/desktop`, `frontend/agent/src/screen.rs` (`256×384` stacked), and savestate trailing buffers.
  * **3DS** has asymmetric screens (Top `400×240` or `800×240` stereoscopic, Bottom `320×240`).
  * **Switch** has a single dynamic-resolution screen (`1280×720` / `1920×1080`).
* **DS-Only Input Model:** `proto/dust_agent.proto` hardcodes DS `enum Button`, `SetKeypad`, and `256×192` `Touch(x, y)` bounds checks; `frontend/desktop/src/input.rs` uses `dust_core::emu::input::Keys` + `LID_CLOSED`. Missing: analog sticks (Circle Pad, C-Stick, dual Joy-Con sticks), `ZL`/`ZR`, Home, gyro/accel, and multi-touch.
* **32-Bit Dual-ARM CPU & Flat-Bus Assumptions:**
  * `proto/dust_agent.proto` hardcodes `enum Cpu { CPU_ARM9 = 0; CPU_ARM7 = 1; }`, `uint32 addr`, `repeated uint32 gprs`, `bool thumb`, and DS main RAM mirrors.
  * `clients/mcp` hardcodes `CpuArg { Arm9, Arm7 }` and parses addresses as `u32` (rejects 64-bit Switch addresses).
  * `clients/rl` (`scenario.rs`) assumes static `ARM9` physical RAM addresses—Horizon OS (3DS/Switch) uses virtual memory, dynamic heaps, and ASLR (Switch), requiring pointer-chain / module-base-relative addressing.
* **DS-Only Telemetry & Debug Views:** `EmuStats` reports DS 3D polygon/vertex RAM overflow and GXFIFO level; `frontend/desktop/src/debug_views/` has 14 DS-specific ImGui views.
* **No JIT Infrastructure Yet:** `core/src/cpu/jit.rs` is currently a 1-line `// TODO` stub (`dust-core` runs purely on `Emu<Interpreter>`). Both 3DS and Switch require a JIT for playable commercial speeds.

---

## 2. Build, `wgpu` & Runtime Landmines

* **`wgpu` / ImGui Version Lock-In:** `frontend/desktop`, `render/wgpu-2d`, and `render/wgpu-3d` pin `wgpu = "23.0"`, `winit = "0.30"`, `imgui = "0.12"`, and 6 custom `kelpsyberry/*` git forks. Upgrading `wgpu` breaks `imgui-wgpu`, and raw Vulkan (`ash`) for Switch requires decoupled swapchain/external-texture presentation rather than sharing `wgpu` directly.
* **64 MiB gRPC / 2 GiB Protobuf Ceilings:** `MAX_MESSAGE_SIZE` is hardcoded to **64 MiB** in `frontend/agent-grpc/src/lib.rs` and `clients/rust/src/lib.rs`.
  * 3DS savestates (~128–256 MiB FCRAM + VRAM) exceed 64 MiB immediately (`ControlReturned` packs *two* states: `state_before` + `state_after`).
  * Switch savestates (~4 GiB RAM) exceed Protobuf's hard **2 GiB** wire limit.
  * **Fix:** Replace inline `SaveStateBytes` blobs with server-side state handles or gRPC streaming.
* **`panic = "abort"` in `dust-headless`:** Root `Cargo.toml` sets `panic = "abort"` in `[profile.release]`. A single `todo!()` or `unwrap()` panic inside an experimental `ctr-core`/`switch-core` session aborts the entire `dust-headless` process and kills all concurrent sessions.
* **License Boundaries:** Root workspace is **GPL-3.0**; `clients/{rust,mcp,rl}` are standalone **MIT** crates. Shared protocol/console types used by `clients/` must live in an MIT/Apache-2.0 crate, and core crates must strictly avoid **GPL-2.0-only** code contamination.

---

## 3. Memory, Savestates, RL & Cross-Platform Matrix

| Dimension | Nintendo DS (`dust-core`) | Nintendo 3DS (`ctr-core`) | Nintendo Switch (`switch-core`) |
| :--- | :--- | :--- | :--- |
| **Guest RAM** | 4 MiB | 128–256 MiB (O3DS/N3DS) | **4 GiB** |
| **Savestates & Rewind** | Trivial, instant | Slow & fragile (128–256 MiB + Horizon handles + GPU state; rewind needs dirty-page tracking) | **Unsolved** in ecosystem (4 GiB + multithreaded OS + `nvdrv`/GPU state; breaks `ResetEpisode`/`RequestHelp` via savestate) |
| **`VecEnv` Parallel RL** | **S-tier** (16+ sessions ~100 MiB) | **Small-N only** (2–4 sessions; ~2–4 GiB for 16; needs headless GPU / Lavapipe) | **Unviable** (16 sessions = 64+ GiB RAM + VRAM contention); single-session MCP only |
| **WebAssembly (`frontend/web`)** | Supported | **Excluded** (no native W^X JIT) | **Excluded** (no JIT + 4 GiB WASM32 cap) |
| **Apple Silicon macOS** | Supported | Needs `aarch64` JIT + compute/CPU GS | **16 KB host pages** break 4 KB `mprotect` fastmem; MoltenVK lacks GS & transform feedback |

---

## 4. Actionable Architecture Checklist

1. **Capability-Based `emu-common` Traits:** Split a minimal `Core` trait (step frame, dynamic `Vec<Surface>` screen descriptors, audio, unified input) from optional capability traits (`SavestateCore`, `DebugCore` with `u64` addresses, `MemoryCore`, `GpuAcceleratedCore`).
2. **Evolve `dust_agent.proto` (v2):** Add `ConsoleInfo` (screens, axes/buttons, CPU list, address width, `supports_savestates`), `uint64` addresses, analog sticks, server-side savestate handles, and pointer-chain RAM paths in `scenario.rs`.
3. **Deterministic CI Homebrew Test ROMs:** Build tiny self-checking `.3dsx` (`cargo-3ds`/`ctru-rs`) and `.nro` (`cargo-nx`/`libnx`) test binaries in CI—never require retail ROMs, `boot9.bin`, `prod.keys`, or firmware dumps in CI.
4. **Harden `dust-headless`:** Remove `panic = "abort"` (or isolate experimental-core sessions per child process) before running unstable cores alongside DS sessions.
5. **Phase Ruthlessly:** Decouple DS frontends (`emu-common`) → `ctr-core` booting `.3dsx` homebrew → `ctr-core` JIT & commercial 3DS → defer `switch-core` until `ctr-core` and a raw Vulkan + AArch64 JIT path are proven.
