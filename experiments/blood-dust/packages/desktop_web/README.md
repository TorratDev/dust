# dust_desktop_web (F4 spike)

Pure-Blood host-contract probe for the web/Android F4 plan in
[`docs/blood-desktop-web-android.md`](../../../../docs/blood-desktop-web-android.md).

No FFI, no capabilities, no external dependencies beyond the pure `dust_common`
package. It compiles and runs in Blood's unit-test VM and is a reference for the
planned JS/Kotlin host boundary, not a live host.

## Contents

- `package.blood`: package `dust_desktop_web` (`caps: []`, dep `dust_common`).
- `src/main.blood`:
  - `ShellState` / `ShellEvent`: `Booting -> Running <-> Paused`, `Failed`
    terminal until `Reset`/`Shutdown` returns to `Booting`.
  - `WebController`: pure web-shell controller covering core handle lifecycle
    (`Absent -> Live -> Destroyed`, ROM-loaded/failed create, pause/resume,
    tick, soft reset/fail), keyboard+gamepad+touch input state, and a single
    in-memory save slot (`SaveSlot`: console kind, size, FNV-1a hash, frame,
    bytes).
  - Keyboard mapping matches `packages/desktop_ui` and `packages/wasm/web/app.js`:
    `X/Z/S/A = A/B/X/Y`, `Q/W = L/R`, arrows = D-pad, `Enter`/`Space` = Start,
    `Tab`/`RightShift` = Select. `WebKey`/`key_from_dom_code` model DOM codes.
  - Gamepad helpers map standard-mapping buttons/aliases, normalize axes with a
    0.25 deadzone/clamp to i16, and fold the left stick into D-pad for DS.
  - Touch helpers map lower-DS-screen canvas coordinates to TSC `0..4095` x
    `0..3071`, reject non-DS/top-screen presses, and gate a single active
    pointer id with clamped drags.
  - Input combine ORs keyboard and gamepad buttons, takes gamepad axes, and
    reports touch only while down on DS.
  - Two-phase savestate state machines: `begin_save -> save_size_queried (-2) ->
    save_allocated -> save_copied (0)` and `begin_load -> load_allocated ->
    load_copied (0)`, with explicit error states (`BadHandle`, `TooSmall`,
    `OutOfMemory`, `CopyFailed`, `InvalidData`, `Empty`, `WrongConsole`,
    `Unsupported`). Pure helpers `wasm_save_state_result`,
    `save_state_alloc_size`, and `wasm_load_state_result` match the
    `dust_wasm_save_state`/`dust_wasm_load_state` ABI so the JS shell can
    delegate buffer sizing and error handling to Blood.
  - 17-byte little-endian input packet encoding/decoding mirroring
    `dust_common.InputState`:
    `buttons:u32 | lx,ly,rx,ry:i16 | touch_down:u8 | touch_x,touch_y:u16`.
- `src/tests.blood`: 19 unit tests covering shell transitions, packet layout,
  controller lifecycle/input mapping/touch, and savestate ABI/flows/errors.

## Relation to the JS shell

`packages/wasm/web/app.js` remains the DOM/canvas/audio/WebAssembly host
(WebGL2 blit, AudioWorklet, fetch, file picker, event listeners, `blood_alloc`).
Its shell logic mirrors this package: `KEY_MAP`/`axisToI16`/`pollGamepad`,
pointer/touch mapping, `paused`/reset/resetTouchInput, `hasSaveState`, and the
two-phase `saveStateBtn`/`loadStateBtn` alloc/copy/free flow. Future host work
can delegate those decisions to `WebController` and its helpers; the JS side
only has to supply raw DOM/gamepad samples and perform WASM memory allocation
and FFI calls.

## Run

From `experiments/blood-dust/` with Blood `0.0.26` local and the sealed store
(`BLOOD_TOOLCHAIN=local`, `BLOOD_STD_STORE` pointing at the `0.0.26` std-store):

```bash
blood check packages/desktop_web
blood test packages/desktop_web
blood lint packages/desktop_web
```

Expected: `ok: check`, `passed=19 failed=0`, and `ok: 0 lint findings`.
