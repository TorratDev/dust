# Multi-Console Solution Blueprint & Architecture Design

This document consolidates the concrete engineering solutions for every architectural, protocol, JIT, GPU, audio, license, and CI challenge identified in [Dust Integration Realities, Risks & Blind-Spots](dust-integration-and-risks.md), [3DS Architecture](3ds-architecture-and-references.md), and [Switch Architecture](switch-architecture-and-references.md).

---

## 1. Core Abstraction, Desktop Decoupling, WASM & `dust-headless` Safety

### 1.1 Capability-Based `emu-types` & `emu-common` (`MIT OR Apache-2.0`)
Dynamic dispatch occurs **once per frame** at the `step_frame()` boundary—never inside `dust-core`'s inner CPU/GPU loops, preserving 0% performance regression for Nintendo DS:

* **`crates/emu-types`** (`MIT OR Apache-2.0`, zero heavy deps): `ConsoleId` (`Ds`, `Ctr`, `Switch`), `ConsoleDescriptor`, `SurfaceDescriptor`, `SurfaceView<'a>` (zero-copy slice borrow: DS `2× 256×192`, 3DS `400×240` + `320×240`, Switch dynamic `720p`/`1080p`), `InputState` (`buttons: u64`, `axes: [f32; 4]`, `SmallVec<[TouchPoint; 4]>` normalized `[0.0, 1.0]`, optional gyro/accel), `CpuDescriptor`, `MemRegion`.
* **`crates/emu-common`** (`MIT OR Apache-2.0`):
  * **`Core` (required):** `descriptor()`, `reset()`, `set_input(&InputState)`, `step_frame()`, `surfaces() -> SmallVec<[SurfaceView<'_>; 3]>`, `drain_audio()`, plus optional capability downcasts (`as_savestate`, `as_memory`, `as_debug`, `as_gpu_surface`).
  * **`SavestateCore` (optional; `None` on Switch):** streamed `save_state(&mut dyn Write)` / `load_state(&mut dyn Read)` avoiding `Vec<u8>` allocations.
  * **`MemoryCore` (optional):** 64-bit address space (`read_mem`/`write_mem` with `u64` addr), `memory_regions()`, and `module_base(name)` for Horizon OS ASLR.
  * **`DebugCore: MemoryCore` (optional):** named `u64` registers, disassembly, breakpoints/watchpoints.
  * **`GpuSurfaceProvider` (optional):** `NativeSurfaceHandle::WgpuShared(u64)` or `VulkanExternal { fd/handle, width, height, format, modifier }`.
* **DS Adapter (`cores/ds-adapter`):** Wraps `dust_core::emu::Emu<Interpreter>` without modifying `dust-core` internals.

### 1.2 Decoupling `frontend/desktop` & `wgpu 23.0` / `imgui-wgpu` Lock-In
* **Shell vs. Console Backend:** Move the 34 DS-coupled files (including the 14 ImGui views in `debug_views/`) into `backends/ds/` behind `ConsoleUiPlugin` + `feature = "ds"`. Replace `FrameData::fb` with reusable `SmallVec<[SurfaceFrame; 3]>` inside `triple_buffer`.
* **3-Tier `FramePresenter` (UI stays on `wgpu 23.0` + `imgui-wgpu`):**
  * **Tier 0 (CPU staging):** `Core::surfaces()` → `wgpu::Queue::write_texture` (DS soft-2d, early 3DS/Switch).
  * **Tier 1 (Shared `wgpu 23.0`):** DS `wgpu-2d`/`wgpu-3d` and optional `ctr-wgpu`.
  * **Tier 2 (External Vulkan `ash` bridge):** `emu-vk` / `switch-vk` renders on a private `ash::Device`, exports via `VK_KHR_external_memory_fd` (Linux) / `VK_KHR_external_memory_win32` (Windows), and imports into `desktop`'s `wgpu 23.0` via `wgpu-hal` (`create_texture_from_hal`) for ImGui compositing (Tier 0 staging fallback on macOS/MoltenVK).

### 1.3 `frontend/web` (WASM) Isolation
* `dust-web` continues depending **only** on `dust-core`, `dust-soft-2d`, and `dust-soft-3d`.
* `ctr-core` and `switch-core` are gated under `[target.'cfg(not(target_arch = "wasm32"))'.dependencies]` and optional features (`ctr`, `switch`).
* Preserve root `Cargo.toml` `[profile.release]` / `[profile.ci]` structure compatible with `.github/workflows/deploy-web.yml`, and enforce `cargo check --target wasm32-unknown-unknown -p dust-web` in CI.

### 1.4 Solving `panic = "abort"` in `dust-headless`
* **Stage 1 (Immediate):** Add `[profile.headless]` (`inherits = "release"`, `panic = "unwind"`) in root `Cargo.toml` (after `[profile.ci]`) and wrap the session worker loop in `frontend/agent-grpc/src/worker.rs` with `std::panic::catch_unwind(AssertUnwindSafe(...))` → `CallError::Stopped` without killing peer DS sessions.
* **Stage 2 (Before JIT / Vulkan):** Add `IsolationMode::{InProcess, Subprocess}` to `AgentService`. DS defaults to `InProcess` (preserving 16+ session `VecEnv` throughput); 3DS/Switch default to `Subprocess` (`dust-headless --single-session --uds <path>`), isolating JIT `SIGSEGV`/fastmem handlers, Vulkan driver crashes, and OOM.

---

## 2. Agent Protocol v2, Savestates, Horizon RL & License Boundary

### 2.1 Backwards-Compatible `dust_agent.proto` (v1 → v2)
* **Capability Discovery:** Add `GetConsoleInfo` returning `ConsoleInfo` (`ConsoleKind`, `address_bits` 32/64, `native_fps`, `repeated ScreenDescriptor`, `repeated Button`, `repeated AxisDescriptor`, `repeated CpuDescriptor`, `ConsoleCapabilities { supports_savestates, supports_rewind, ... }`).
* **Additive 64-Bit & Multi-Axis Extensions:**
  * Preserve all v1 tags; append `BUTTON_ZL..BUTTON_R3`, `AxisValue`, `MultiTouchPoint`, and `optional uint32 screen_id`.
  * Add `optional uint64 addr64` (and `len64`/`size64`), `optional string cpu_name`, and `RegisterValue` (64-bit `value` + 128-bit `bytes wide_value`). Server reads `addr64.unwrap_or(addr as u64)` and populates `addr` when `addr64 <= u32::MAX`.
  * Upgrade `clients/mcp` (`Int::parse` `u32` → `u64`, `CpuArg` → `Option<String>`, add `set_axes`).

### 2.2 Solving 64 MiB gRPC / 2 GiB Protobuf Ceilings & Switch No-Savestate Reality
* **Server-Side `StateHandle`:** Add `CreateStateHandle` / `LoadStateHandle` / `ReleaseStateHandle` returning lightweight `state_id`s (in-memory LRU for DS, zstd/`mmap` disk cache for 3DS). `ControlReturned` adds `state_before_id`, `state_after_id`, and `states_captured` (deprecating inline `bytes` blobs).
* **Chunked Streaming:** `ExportStateStream` / `ImportStateStream` using 2 MiB `StateChunk`s—keeping `MAX_MESSAGE_SIZE = 64 MiB` intact.
* **Graceful Degradation (`supports_savestates == false` on Switch):**
  * Explicit savestate RPCs return `FAILED_PRECONDITION`.
  * `RequestHelp` / `WaitForControl` still succeed with `states_captured: false`.
  * `scenario.json` adds `reset_strategy`: `"savestate"` | `"hard_reset_macro"` | `"in_game_macro"` (validated at `LoadScenario`).

### 2.3 Horizon OS ASLR in `clients/rl` (`scenario.rs`) & `VecEnv` Limits
* Extend `data.json` variables with optional `"base"` (`"main"`, `"heap"`, `"alias"`, `"module:<name>"`), `"offsets": [...]`, `"pointer_size": 4|8`, `"on_null": "keep_last" | "zero" | "error"`, and types `<f4`, `<f8`, `<u8`, `<i8`.
* **`VecEnv` Concurrency:** **DS:** 16–64 sessions; **3DS:** 2–4 sessions (hard cap ~8); **Switch:** 1 session only (MCP/interactive; `VecEnv::launch` rejects `n > 1`).

### 2.4 MIT `clients/` vs. GPL-3.0 Root License Boundary
* Extract **`crates/dust-proto`** (`MIT OR Apache-2.0`, stable Rust) containing generated `tonic`/`prost` types and `ScenarioSchema` helpers. Both MIT `clients/*` and GPL-3.0 `frontend/agent*` depend on `dust-proto` one-way.
* Enforce with `cargo-deny` in CI: deny `GPL-*` in `clients/*` + `dust-proto`, and deny `GPL-2.0-only` across the entire root workspace.

---

## 3. Unified JIT, `HybridFastmem`, LL/SC + SMC & Decoupled Crypto

### 3.1 Multi-Console JIT & `unsafe` Isolation
* **Crate Split:**
  * `emu-cpu` (`#![forbid(unsafe_code)]`): `CpuBackend`, `GuestBus`, `ExclusiveMonitor`, `DifferentialOracle` (lockstep/block-boundary verification against the safe interpreter).
  * `emu-jit-ir` (`#![forbid(unsafe_code)]`): SSA IR + ARMv6K/VFPv2 (unrolling `FPSCR.LEN`/`STRIDE` short-vector bank wrapping via `BlockKey`) and ARMv8 frontends.
  * `emu-jit-host` (`#![deny(unsafe_op_in_unsafe_fn)]`): sole home for `unsafe`—W^X arenas (`MAP_JIT` + `pthread_jit_write_protect_np` on Apple Silicon; dual-mapped `memfd_create` on Linux), `x86_64` (`iced-x86`) / `aarch64` emitters, and `SIGSEGV`/VEH fastmem handlers.
  * `emu-jit-dynarmic` (optional `--features jit-dynarmic`, `0BSD` C++20): dev/Phase 3a oracle & stopgap.
* **Cranelift Rejected:** Higher per-block compile latency, no native block-linking, and poor fit for NZCV/LL-SC/fastmem.

### 3.2 `HybridFastmem` (4 KB Guest vs. 16 KB Apple Silicon / 64 KB ARM64 Linux)
* Detect `host_page_size` at startup (`subpages_per_host` = 1, 4, or 16).
* Maintain a **4 KB `GuestPageEntry` table** + **`HostPageMeta`** (`tracked_mask`, `code_mask`, `perm_uniform`, `false_faults`).
* Only host pages with uniform permissions and `tracked_mask == 0 && code_mask == 0` get direct `PROT_READ | PROT_WRITE` fastmem mapping.
* When a 16 KB/64 KB host page mixes tracked and untracked 4 KB subpages and exceeds `false_faults >= STORM_THRESHOLD`, **atomically patch the faulting JIT PC site** from `mov [fastmem]` to `call slowmem_write_N` (~5 ns, zero kernel traps).

### 3.3 `ExclusiveMonitor` (LL/SC) & Self-Modifying Code (SMC)
* **`ExclusiveMonitor`:** Per-core granule tracking (32 B on 3DS, 64 B on Switch), cleared on `CLREX`/SVC/context switch. For 128-bit `LDAXP`/`STLXP` on `x86_64`: use `LOCK CMPXCHG16B` when 16-byte aligned, and a **64-way striped ERG mutex** fallback when only 8-byte aligned (avoiding `#GP`).
* **SMC & Cross-Core Reclamation:** Reverse index `4K page → BlockIds` + `JIT_CODE_CACHED` flag; `IC IVAU` invalidates overlapping 64 B cache lines; `svcMapMemory`/`svcSetMemoryPermission` invalidate synchronously. Retired native code is reclaimed via **per-vCPU epoch counters (`AtomicU64`)** so another core executing a linked block never hits freed memory.

### 3.4 Unified Decoupled Crypto (`ContentPackage`)
* Both `ctr-core` and `switch-core` depend only on `emu-common::content` (`ContentPackage` / `VirtualFs`, `#![forbid(unsafe_code)]`, zero crypto deps) and ship built-in plaintext loaders (`.3dsx` / `PlainNcchPackage`; `.nro` / `PlainNsoPackage`).
* Optional feature-gated crates (`ctr-crypto`, `switch-crypto-fs`) implement `ContentPackage` for encrypted containers (`.3ds`/`.cia`, `.nca`/`.nsp`/`.xci`). Enforce zero crypto transitive deps in default builds via `cargo tree` in CI.

---

## 4. Graphics Stack Comparison (`wgpu 23.0` vs. `vulkano` vs. `ash`), Audio & CI

### 4.1 Graphics Backend Comparison for 3DS & Switch

| Option | Safety & Maintenance | Fit for 3DS (PICA200) | Fit for Switch (Maxwell) | Verdict for Dust |
| :--- | :--- | :--- | :--- | :--- |
| **`wgpu 23.0`** *(existing in Dust)* | 100% safe; tied to `imgui-wgpu` in `desktop` | **Good** (requires compute/CPU GS fallback + ETC1A4 decode) | **Insufficient** (WGSL lacks GS, tessellation, transform feedback, bindless, 64-bit atomics, `GPL`/`EDS3`) | Keep for **DS** & `desktop` UI compositor; usable for Phase 2 3DS if avoiding Vulkan |
| **`vulkano`** | Safe Vulkan 1.3 wrapper (runtime state tracking) | **Very Good** (native GS & `logicOp`) | **Fair/Risky** (runtime validation overhead on thousands of draws/frame + lagging `GPL`/`EDS3`/advanced extensions requiring `unsafe` escape hatches) | Viable if targeting 3DS-only safe Vulkan, not ideal as shared Switch stack |
| **`ash` + `gpu-allocator`** *(in `render/emu-vk`)* | `unsafe` **isolated in 1 crate**; exposes safe API to cores | **Optimal** (native GS/`logicOp`/`EDS`, shared `rspirv` pipeline) | **Optimal** (full Vulkan 1.3 + `EDS1–3`, `GPL`, ASTC compute, `VK_KHR_external_memory_*`) | **Recommended unified graphics stack** for `ctr-vk` + `switch-vk` |

* **3DS (`ctr-vk` or `ctr-wgpu`):** Hybrid **TEV ubershader** (zero stutter) + async background compilation of canonicalized `TevPipelineKey` specialized shaders; explicit `pica_mul` (`0.0 * Inf = 0.0`); `[-1, 0]` → `[0, 1]` clip Z remap; Morton 8×8 & ETC1A4 → `Rgba8Unorm`; native GS on Vulkan (CPU/compute fallback on `wgpu` or MoltenVK).
* **Switch (`switch-shader` + `switch-vk`):** `switch-shader` (`#![forbid(unsafe_code)]`, offline-testable) decodes 64-bit SASS → reconstructs `SSY`/`SYNC` CFG (`OpSelectionMerge`/`OpLoopMerge`) → SSA IR → SPIR-V via `rspirv`. `switch-vk` adds 3-tier ASTC (native / compute RGBA8 / compute BC7) + `EDS1/2/3` + `VK_EXT_graphics_pipeline_library`. Linux/Windows Vulkan 1.3 is **Tier-1**; macOS/MoltenVK is **Tier-2** (*best-effort*, lacking GS/transform feedback/`GPL`).

### 4.2 3DS Audio (`DspBackend`) & System Assets
* `DspBackend` trait decouples `dsp::DSP` IPC and `0x1FF5_0000`/`0x1FF7_0000` shared RAM from the engine: `HleDsp` (24-voice PCM/DSP-ADPCM @ 32,728 Hz) in Phases 1–2 → `TeakraDsp` (safe-Rust `MIT` port of Teakra) in Phase 3.
* Commercial games embed their own DSP binary via `LoadComponent` (no external `dspfirm.cdc` needed); homebrew uses clean-room **`OpenDSP`**; `shared_font.bin` defaults to an open-source BCFNT font.

### 4.3 Zero-Copyright Deterministic CI Testing
* **DS:** Keep `tools/fetch_test_rom.sh` + `agent-tests.yml`.
* **3DS:** Offline `.3dsx` generator + cached `cargo-3ds`/`ctru-rs` test ROMs (`arm11_isa`, `horizon_ipc`, `pica_golden`, `dsp_audio`) running headless on **Mesa Lavapipe** (software Vulkan 1.3, no `Xvfb`).
* **Switch:** Offline `switch-shader` SASS→SPIR-V tests validated with **`spirv-val`** + `proptest` fuzzing on every PR, `switch-vk` tests on Mesa Lavapipe, and `cargo-nx`/`libnx` `.nro` differential tests (interpreter oracle vs. JIT).

---

## 5. Phased Implementation Roadmap

1. **Phase 0 — Safety & Hygiene:** Add `[profile.headless]` (`panic = "unwind"`) + `catch_unwind` in `worker.rs`; add `dust-web` (`wasm32`) and `cargo-deny` CI checks.
2. **Phase 1 — Shared Traits & DS Decoupling:** Introduce `crates/emu-types`, `crates/emu-common`, `crates/dust-proto`, and `cores/ds-adapter`; decouple `frontend/agent` and `frontend/desktop` (`FramePresenter` Tier 0–1, `backends/ds/`) with 0% DS regression.
3. **Phase 2 — `ctr-core` Homebrew (3DS):** Implement `ctr-core` (`#!forbid(unsafe_code)`, `ContentPackage` `.3dsx` + `PlainNcchPackage`, ARM11+VFPv2 interpreter, Horizon HLE, `HleDsp`, software/`emu-vk` PICA200) + deterministic `.3dsx` CI.
4. **Phase 3 — `ctr-core` Commercial & JIT:** Add `emu-cpu`/`emu-jit-ir`/`emu-jit-host` (`DifferentialOracle`, `HybridFastmem`), `TeakraDsp`, `IsolationMode::Subprocess`, and `FramePresenter` Tier 2 Vulkan bridge.
5. **Phase 4 — `switch-core` (Long-Term):** Add AArch64 frontend to `emu-jit-ir`, `switch-core` + `switch-shader` + `switch-vk` (`ash`), and `.nro` CI suite.
