# dust_desktop_web (F4 spike)

Pure-Blood host-contract probe for the web/Android F4 plan in
[`docs/blood-desktop-web-android.md`](../../../../docs/blood-desktop-web-android.md).

No FFI, no capabilities, no external dependencies beyond the pure `dust_common`
package. It compiles and runs in Blood's unit-test VM and is a reference for the
planned JS/Kotlin host boundary, not a live host.

## Contents

- `package.blood`: package `dust_desktop_web` (`caps: []`, dep `dust_common`).
- `src/main.blood`:
  - `ShellState` / `ShellEvent` transitions: `Booting -> Running <-> Paused`,
    `Failed` is terminal until `Reset`/`Shutdown` returns to `Booting`.
  - 17-byte little-endian input packet encoding/decoding that mirrors
    `dust_common.InputState`:
    `buttons:u32 | lx,ly,rx,ry:i16 | touch_down:u8 | touch_x,touch_y:u16`.
  - Three unit tests (state machine, byte layout + round trip, truncated packet).

## Run

From `experiments/blood-dust/` (Blood `0.0.25` local against the `0.0.23` workspace):

```bash
BLOOD_TOOLCHAIN=local "$HOME/.blood/bin/blood" check dust_desktop_web
BLOOD_TOOLCHAIN=local "$HOME/.blood/bin/blood" test dust_desktop_web
```

Expected: `ok: check` and
`ok listed=0 picked=3 executed=3 passed=3 failed=0 skipped=0 refused=0`.

Existing `packages/wasm/web`, `packages/wasm`, `packages/cabi`, and
`frontend/android` are intentionally untouched by this spike.
