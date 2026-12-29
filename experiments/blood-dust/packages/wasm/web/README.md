# Dust Blood WASM Web Shell

Standalone browser player for `dust_blood.wasm` — a zero-import WebAssembly bundle exposing Dust's Blood-based **DS**, **3DS**, and **Switch** cores without `SharedArrayBuffer` or COOP/COEP headers.

## Features

- **Zero WASM imports** (verified via `WebAssembly.Module.imports(mod).length === 0` before instantiation)
- **No COOP/COEP headers required** (runs on any static HTTP server, including plain `python3 -m http.server`)
- **DS core coverage**: real `VRAMCNT` mappings for all VRAM banks A–I and `WRAMCNT` layouts 0–3, full 2D Engine A/B (BG0–3 text/affine/extended/large, OBJ normal/affine/bitmap, windows, blend/brightness, VRAM capture and 3D layer composition), 3D GX FIFO/registers + geometry + software rasterizer (textures 0–7, fog/toon/edge marking/rear-plane), real 16-channel audio DSP mixer with capture (`step_cycles`), ARM946E-S/ARM7TDMI interpreter (ARMv5TE/Thumb/CP15/MPU/TCM/aborts) with real bus/CPU timings (`timings.blood`), event-driven per-instruction scheduler (VBlank/HBlank, audio, SPI/cartridge, DMA), ARM7/ARM9 BIOS SWI HLE (including decompression) with fast paths, Slot-1 cartridge with built-in KEY1/secure-area decrypt, logical ROM padding, DsSlot DMA and backups, SPI/firmware/PMIC/TSC touch/RTC, IPC and versioned savestates (`DSSV` v8)
- **Console selector** (`Auto` by file extension, `DS`, `3DS`, or `Switch`) + ROM picker (`.nds`, `.3dsx`, `.elf`, `.ncch`, `.nro`, `.nso`)
- **Controls**: Pause/Resume, Reset, Save State / Load State (automatically enabled when `dust_blood.wasm` exports `dust_wasm_save_state` and `dust_wasm_load_state`), and 60-frame self-test (`ds_wasm_60f`, `ctr_wasm_60f`, `nx_wasm_60f`)
- **Live telemetry**: active console, total frame count, rolling FPS, framebuffer size/hash, and audio format/activity (source rate -> AudioContext rate, `active` / `silent`)
- **Video & audio**: WebGL2 RGBA8 fullscreen quad blitter (with Canvas2D fallback and packed 3DS top/bottom screen staging) + `AudioWorklet` stereo PCM ring buffer (`audio-worklet.js`) with linear resampling from the core rate (DS 32768 Hz, 3DS 32728 Hz, Switch 48000 Hz) to the AudioContext rate; silent frames are not posted and underruns emit silence
- **Safe buffers**: `dust_wasm_run_frame` zero-fills unused audio/framebuffer tails in WASM, and `app.js` also zero-fills/clamps the PCM copy before posting

## DS modules (`experiments/blood-dust/packages/ds/src/`)

| Module | Responsibility |
| --- | --- |
| `core.blood` | `DsCore` (`from_bytes`, `run_frame`, `reset`, `save_state`/`load_state`, memory accessors) |
| `memory.blood`, `wram.blood` | DS memory map, VRAMCNT A–I, WRAMCNT layouts, I/O, DMA, timers, IRQ, IPC, Div/Sqrt |
| `peripherals.blood` | `.nds` direct-boot loader, header CRC-16, scanline timing, metadata |
| `arm_cpu.blood`, `arm9_interp.blood` | ARM946E-S/ARM7TDMI interpreter (ARMv5TE/ARMv4T, Thumb, CP15, MPU, TCM, aborts, HLE) and ARM9 benchmark ROM |
| `gpu2d.blood` | 2D Engine A/B: BG0–3 modes 0–6, OBJ, windows, blend/brightness, capture, 3D composition |
| `gpu3d.blood`, `gpu3d_{io,matrix,geom,raster}.blood` | GX FIFO/registers, matrix stacks, geometry/lighting/clipping, software rasterizer |
| `audio.blood`, `spu.blood` | 16-channel DSP mixer (PCM8/PCM16/ADPCM/PSG), capture units, cycle-driven `step_cycles` |
| `bios_hle.blood`, `cartridge.blood`, `spi_firmware.blood` | SWI/IRQ HLE + decompression, Slot-1/KEY1/backups, SPI/firmware/PMIC/TSC touch/RTC |
| `timings.blood` | Real ARM9/ARM7 bus, fetch, data, DMA, TCM and CP15 cycle timings |
| `savestate.blood` | Versioned (`DSSV` v8, adds `div_due`/`sqrt_due` for DIV/SQRT busy deadlines; v7 no longer loads) state serialization for all core subsystems |

There are **208** Blood unit tests in the workspace (`packages/ds`, including the audio-boundary, DMA 16-bit readback/write, transient audio-restart, timed-DMA, DIV/SQRT busy/deadline and GX FIFO IRQ/SWAP_BUFFERS tests; 210/210 passed in the last full `blood test` run, `blood check` OK).

### Current DS limitations

- **Commercial encrypted ROM initial support**: `pokemon-heartfelt-gold.nds` (KEY1, no external BIOS) boots and shows the 2D/3D intro; at frames 500/600/650/700/758 `fb_hash` and `audio_hash` match Rust exactly, while Main RAM still has 5–14 byte differences. Full RAM parity and a complete frame-by-frame sweep of commercial ROMs remain pending.
- `0x04100010` is only peeked by immutable `ds_mem_read32`; full data-port consumption is available via `ds_mem_read_cart_data32`.
- Automatic backup selection from the ROM header is pending; EEPROM/FRAM/FLASH are configured explicitly via `set_backup`/`ds_cart_new_with_save`.
- Display mode 3 (main memory display) is unimplemented and capture source B display FIFO is pending.
- MPU/CP15 and fine timing/audio edge cases still need refinement; `ref660.nds` parity matches Rust **frame by frame at frames 1..1218 with 0 frames differing** in `fb`, RAM, audio and `samples` (including the former transient windows 37–43, 602–618 and 1119–1134, and checkpoint 1041), after fixing DMA HBlank/VBlank (now charges bus cycles and advances services), ARM9 DIV/SQRT busy bit (delays 36/68/26) and DMA 16-bit readback/write plus the audio stop/start edge between samples (`audio_restart_mask`). Frames beyond 1218 are not claimed as covered by this verification.

## Build `dust_blood.wasm`

From `experiments/blood-dust`:

```bash
blood build dust_wasm --target wasm32-unknown-unknown --emit cdylib --opt 3 --lto full -o target/dust_blood.wasm
```

(Or run `./bench.sh`, which builds `target/dust_blood.wasm` alongside the native benchmarks.)

You can verify zero imports and the handle lifecycle headlessly in Node.js:

```bash
node packages/wasm/run_e2e_wasm.mjs target/dust_blood.wasm
```

To validate the five homebrew DS ROMs (`homebrew_ds.nds`, `homebrew_ds_bg4.nds`, `homebrew_ds_obj.nds`, `homebrew_ds_affine.nds`, `homebrew_ds_3d.nds` in the WASM E2E script and native parity suite) and boot this web shell headlessly (Node 22):

```bash
python3 tools/gen_homebrew_roms.py target/roms   # or point DUST_ROMS_DIR at existing ROMs
node packages/wasm/run_e2e_wasm_rom.mjs target/dust_blood.wasm
```

`run_e2e_wasm_rom.mjs` runs 30 input-driven frames per ROM (all 5 homebrew ROMs, 2D + 3D) and checks `fb_hash`, `audio_hash`, `audio_samples` (silent DS audio) and `ram_hash` through the `dust_wasm_main_ram(handle, out)` export (`ram_checked=1`; prints `RAM_CHECK skipped=1` if the export is absent). Per ROM it also saves state at frame 30, advances 8 frames, perturbs the core, loads the saved state, replays the same 8 frames and checks framebuffer/main-RAM/audio/state bytes match (`SAVESTATE_E2E ... ok=1`). `run_e2e_wasm.mjs` checks the savestate ABI's size query, too-small-buffer `-2`, invalid-state/bad-handle errors and full round-trip. It then boots `app.js` in a Node VM with DOM/WebGL stubs on `homebrew_ds_bg4.nds` and checks that the 256×384 texture contains non-uniform pixels.

Other useful commands (from `experiments/blood-dust`):

```bash
tools/verify_all.sh                                   # check + tests + 5-ROM parity + WASM E2E
tools/verify_all.sh --quick                           # 5 frames/ROM, no WASM
./bench.sh --rom-homebrew --rom-frames 30 --runs 1    # interleaved Blood vs Rust on the 5 DS ROMs (4 2D + 3D)
./bench.sh --rom-only --rom /path/game.nds --rom-frames 30 --runs 3
python3 tools/compare_roms.py --require-all --frames 30 target/roms/homebrew_ds.nds
```

Known parity hashes (30 frames, Blood native = Rust; the WASM E2E covers all five ROMs):

| ROM | `fb_hash` | `ram_hash` | `audio_hash` | `audio_samples` |
|---|---|---|---|---|
| `homebrew_ds.nds` | `0xd441745aa1af2325` | `0x9b79f9d4d797d648` | `0x5ed6b8c6a1c4c415` | 32822 |
| `homebrew_ds_bg4.nds` | `0x85b79a202ddf56aa` | `0xea132a7998f7864a` | `0x5ed6b8c6a1c4c415` | 32822 |
| `homebrew_ds_obj.nds` | `0x9a024109e3df4494` | `0xe58ca7d9e4a44d91` | `0x5ed6b8c6a1c4c415` | 32822 |
| `homebrew_ds_affine.nds` | `0x4bb1203367c3b2b8` | `0x4e50d1cf4d6697af` | `0x5ed6b8c6a1c4c415` | 32822 |
| `homebrew_ds_3d.nds` | `0xbc52c854787b4034` | `0x79a86007adf5db9d` | `0x5ed6b8c6a1c4c415` | 32822 |

Savestate-enabled build (`--opt 3 --lto full`): `target/dust_blood.wasm`, **968,576 B**, sha256 `79f6b8011a43b96dced0615594a415ccbada4a8232bfd4f76f385f06112d9622`; E2E result `E2E_OK roms=5 frames=30 ram_checked=1 savestate_checked=1 shell=1`. Copy to `packages/wasm/web/dust_blood.wasm` with the command under Serve Locally to refresh the static shell bundle.

The `homebrew_ds_bg4/obj/affine` ROMs exercise the 2D renderer (4bpp BG tiles, OBJ sprites, affine BG2/BG3), `homebrew_ds_3d.nds` exercises the 3D GX geometry + software rasterizer (textured 4bpp quad rebuilt with `SWAP_BUFFERS` each frame over a BG1 fallback; `rust-bench` wires the real `dust-soft-3d` renderer), while `homebrew_ds.nds` covers the base ALU/DMA/VRAM/audio path. Real-ROM parity is 5/5 (`MATCH` across `fb_hash`, `ram_hash`, `audio_hash`, `audio_samples`, `console`, `name`, `frames`, `state_hash`); the real `ref660.nds` ROM also matches **frame by frame at frames 1..1218 with 0 frames differing** in `fb`, RAM, audio and `samples` (former transient windows 37–43, 602–618 and 1119–1134 and checkpoint 1041 now match; fixes: DMA HBlank/VBlank bus-cycle charging and service advancement, ARM9 DIV/SQRT busy delays 36/68/26, plus DMA 16-bit readback/write and audio restart edge `audio_restart_mask`). Frames beyond 1218 are not claimed as covered by this verification. Final native ROM benchmark (`taskset -c 0,2 ./bench.sh --rom-homebrew --rom-frames 30 --runs 5`, interleaved median, release `--opt 3 --lto full` / `target-cpu=x86-64-v3`, 2026-12-27, desktop load average ≈1.94): 2D **4.421 ms/f Blood vs 1.801 ms/f Rust** (**0.41x** geomean; per-ROM 0.38–0.46x), 3D **4.073 vs 3.348 ms/f** (**0.82x**), all 5 ROMs **0.47x** geomean; `ref660.nds` **120f 19.594 vs 5.758 ms/f (0.29x)** and **1200f 9.750 vs 3.889 ms/f (0.40x)**. See `experiments/blood-dust/README.md` for the parity and `ref660.nds` tables.

## Serve Locally (No COOP/COEP Headers)

Copy the compiled module next to `index.html` and serve the directory with any plain static server:

```bash
cp experiments/blood-dust/target/dust_blood.wasm experiments/blood-dust/packages/wasm/web/dust_blood.wasm
python3 -m http.server 8080 --directory experiments/blood-dust/packages/wasm/web
```

Then open `http://localhost:8080` in a browser. No `Cross-Origin-Opener-Policy` or `Cross-Origin-Embedder-Policy` headers are needed.

> **Note on Save/Load State:** `dust_blood.wasm` exports `dust_wasm_save_state(handle, out_ptr, out_len, needed_ptr, needed_len)` and `dust_wasm_load_state(handle, data_ptr, data_len)` using the same two-phase ABI as `packages/cabi`: saving with an empty/small buffer writes the required byte size as `u64` to `needed_ptr` and returns `-2`; saving into a sufficiently large buffer returns `0`; loading returns `0` on success (transactional validation rejects invalid magic/version/truncation); bad/stale handles return `-1`. `app.js` feature-detects these exports, so the Save State / Load State buttons are enabled for DS, 3DS and Switch cores.

## Keyboard Controls

| Key | Button |
| --- | --- |
| Arrow keys | D-Pad |
| `Z` / `X` | A / B |
| `A` / `S` | X / Y |
| `Q` / `W` | L / R |
| `Enter` | Start |
| `Right Shift` | Select |

## Comparison with `frontend/web` (`deploy-web.yml`)

| Aspect | `experiments/blood-dust/packages/wasm/web` | `frontend/web` (`deploy-web.yml`) |
| --- | --- | --- |
| **Core implementation** | Blood (`dust_wasm`, `caps: []`) | Rust (`dust-core`, `wasm-pack`) |
| **Consoles** | DS, 3DS, Switch | DS only |
| **WASM imports** | **0 imports** | Web/JS glue imports + `wasm-bindgen` |
| **COOP / COEP headers** | **Not required** (single-threaded, no `SharedArrayBuffer`) | **Required** (`same-origin` / `require-corp` in `src/_headers`, `src/index.html`, and `webpack.config.js`) |
| **Toolchain & bundler** | `blood build` + plain static ES modules (no npm/webpack) | Rust `nightly` (`-Zbuild-std=panic_abort,std`) + `wasm-pack` + `webpack` + TypeScript |
| **Runtime architecture** | Direct main-thread module + `AudioWorklet` | Multi-worker (`ui`, `emu`, `renderer_3d` web workers) |
| **CI deployment** | Standalone experimental shell (does not affect `deploy-web.yml`) | Built & deployed to `web-deploy` branch by `.github/workflows/deploy-web.yml` |
