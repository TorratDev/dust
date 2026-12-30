# desktop_gamepad

Linux `evdev` gamepad polling/hotplug for Dust desktop, exposed to Blood via
`dust_gamepad_*` FFI, with a portable null backend on macOS/Windows. The C shim
owns only device/polling mechanics; Blood maps evdev codes, axes, triggers and
hats to `dust_common.InputState`.

## Files

- `package.blood` — links `c/evdev_gamepad.c` on Linux and
  `c/gamepad_null.c` on macOS/Windows.
- `c/evdev_gamepad.c` — Linux `/dev/input/event*` polling and hotplug shim.
- `c/gamepad_null.c` — portable stub: `open`/`rescan` return 0,
  `connected` returns 0, `poll(NULL)` returns `-22`, and `poll(out)` zeroes the
  16-byte `GamepadState` and returns 0.
- `c/test_gamepad.c` — Linux evdev self-test (uses `-DDUST_GAMEPAD_TEST` test
  hooks and `linux/input.h`).
- `c/test_gamepad_null.c` — portable null-backend test asserting the 16-byte
  ABI layout and null `open`/`close`/`rescan`/`connected`/`poll` semantics.
- `src/gamepad.blood` — FFI wrappers, `GamepadState` helpers and pure button/
  axis/trigger/hat mapping.
- `src/tests.blood` — pure Blood tests for mapping, state packing and host
  smoke.
- `build.sh` — on Linux builds and runs both the evdev self-test and the null
  test; on non-Linux runs only the portable null test, with no Linux/evdev
  headers or pthread.

## Build and test

```bash
# C tests: Linux runs evdev + null; non-Linux runs only the null test.
packages/desktop_gamepad/build.sh
CC=clang packages/desktop_gamepad/build.sh

# Portable null test only (no Linux headers/pthread)
cc -std=c11 -O2 -Wall -Wextra -Werror -Ipackages/desktop_gamepad/c \
  packages/desktop_gamepad/c/gamepad_null.c \
  packages/desktop_gamepad/c/test_gamepad_null.c \
  -o packages/desktop_gamepad/build/test_gamepad_null
packages/desktop_gamepad/build/test_gamepad_null

# Blood package check, tests and lint (0.0.26)
cd experiments/blood-dust
BLOOD_TOOLCHAIN=local /tmp/opencode/bloodtc/.toolchain/0.0.26/blood check desktop_gamepad
BLOOD_TOOLCHAIN=local /tmp/opencode/bloodtc/.toolchain/0.0.26/blood test desktop_gamepad
BLOOD_TOOLCHAIN=local /tmp/opencode/bloodtc/.toolchain/0.0.26/blood lint desktop_gamepad
```

C outputs are `PASS: desktop_gamepad C tests` and
`PASS: desktop_gamepad null C tests`.

## Limits

- Linux `evdev` only; macOS/Windows use `c/gamepad_null.c` (no devices/no
  gamepad) until native `GCController`/XInput/WGI backends exist. `build.sh`
  only runs the evdev test on Linux and always runs the portable null test; real
  macOS/Windows compilation and runtime remain unverified here.
- Physical gamepad hardware/hotplug is untested; the evdev self-test uses
  synthetic test hooks.
