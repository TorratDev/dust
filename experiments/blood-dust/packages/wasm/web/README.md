# Dust Blood WASM Web Shell

Standalone browser player for `dust_blood.wasm` — a zero-import WebAssembly bundle exposing Dust's Blood-based **DS**, **3DS**, and **Switch** cores without `SharedArrayBuffer` or COOP/COEP headers.

## Features

- **Zero WASM imports** (verified via `WebAssembly.Module.imports(mod).length === 0` before instantiation)
- **No COOP/COEP headers required** (runs on any static HTTP server, including plain `python3 -m http.server`)
- **Console selector** (`Auto` by file extension, `DS`, `3DS`, or `Switch`) + ROM picker (`.nds`, `.3dsx`, `.elf`, `.ncch`, `.nro`, `.nso`)
- **Controls**: Pause/Resume, Reset, Save State / Load State (automatically enabled when `dust_blood.wasm` exports `dust_wasm_save_state` and `dust_wasm_load_state`), and 60-frame self-test (`ds_wasm_60f`, `ctr_wasm_60f`, `nx_wasm_60f`)
- **Live telemetry**: active console, total frame count, and rolling FPS readout
- **Video & audio**: WebGL2 RGBA8 fullscreen quad blitter (with Canvas2D fallback and packed 3DS top/bottom screen staging) + `AudioWorklet` stereo PCM ring buffer (`audio-worklet.js`)

## Build `dust_blood.wasm`

From `experiments/blood-dust`:

```bash
blood build dust_wasm --target wasm32-unknown-unknown --emit cdylib --opt z -o target/dust_blood.wasm
```

(Or run `./bench.sh`, which builds `target/dust_blood.wasm` alongside the native benchmarks.)

You can verify zero imports and the handle lifecycle headlessly in Node.js:

```bash
node packages/wasm/run_e2e_wasm.mjs target/dust_blood.wasm
```

## Serve Locally (No COOP/COEP Headers)

Copy the compiled module next to `index.html` and serve the directory with any plain static server:

```bash
cp experiments/blood-dust/target/dust_blood.wasm experiments/blood-dust/packages/wasm/web/dust_blood.wasm
python3 -m http.server 8080 --directory experiments/blood-dust/packages/wasm/web
```

Then open `http://localhost:8080` in a browser. No `Cross-Origin-Opener-Policy` or `Cross-Origin-Embedder-Policy` headers are needed.

> **Note on Save/Load State:** `app.js` feature-detects `dust_wasm_save_state` and `dust_wasm_load_state` using the same two-phase size-query ABI as `packages/cabi` (`dust_core_save_state` / `dust_core_load_state`). The current `packages/wasm/src/lib.blood` exports core creation, input, frame execution, reset, destroy, and the 60-frame self-tests, so those two buttons stay disabled with an explanatory tooltip until the WASM package exports savestate symbols.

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
