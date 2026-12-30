# desktop_gpu_integration — F3 GPU real-frame integration gate

Headless integration gate that runs real homebrew DS ROMs through the C ABI
(`packages/cabi`, `target/libdust_blood_core.so` + `target/dust_core.h`) and
presents the resulting 256x384 framebuffer through the standalone
`packages/desktop_gpu` wgpu-native presentation path
(`dust_gpu_present_framebuffer`). It closes the F3 host-integration seam
between the emulated framebuffer and the offscreen GPU readback path.

## Files

- `tests/test_gpu_integration.c` — single C11 test/headless renderer:
  - Loads the five homebrew DS ROMs (`homebrew_ds.nds`,
    `homebrew_ds_bg4.nds`, `homebrew_ds_obj.nds`, `homebrew_ds_affine.nds`,
    `homebrew_ds_3d.nds`), creates each core with `dust_core_create(0, ...)`,
    verifies the DS screen layout (`256x192` + `256x192`, 2 screens), runs 30
    frames with the deterministic 8-entry input cycle
    (`A,B,SELECT,START,RIGHT,LEFT,UP,DOWN`), and reads the packed framebuffer.
  - Computes FNV-1a 64 over the framebuffer as little-endian `u32` bytes
    (matching `dust_common.fnv1a_u32` / WASM E2E) and checks the five known
    hashes:
    `0xd441745aa1af2325`, `0x85b79a202ddf56aa`, `0x9a024109e3df4494`,
    `0x4bb1203367c3b2b8`, `0xbc52c854787b4034`.
  - Verifies the C ABI packed layout (`0xAABBGGRR` in LE bytes = RGBA8 bytes)
    and that the RGBA byte hash matches the `u32` hash.
  - For every ROM, feeds the framebuffer through `dust_gpu_present_framebuffer`
    for 32 cases per ROM (160 total): rotations 0/90/180/270, scales 1x/2x,
    RGBA8 and BGRA8 source, RGBA8 and BGRA8 targets, and centered letterbox
    (odd margins `+33/+47`). Rotation 90/270 targets swap axes (`384x256` at
    1x, `768x512` at 2x; 0/180 use `256x384` and `512x768`). Readback GPU pixels
    are compared byte-exact against a CPU reference
    (clockwise rotation, nearest integer scaling, opaque black letterbox).
  - Verifies that 1x rotation-0 presentation preserves the framebuffer bytes
    and FNV-1a hash for every ROM.
  - Exercises the `../desktop_gpu` host shim (`dust_gpu_host.h`,
    `dust_gpu_host_present_rgba_u32`) for every ROM: packed u32 framebuffer
    1x rotation-0 (byte/hash exact), 1x rotations 90/180/270, 2x scale, and 2x
    rotation-270 odd-margin centered letterbox, all compared pixel-exact
    against the CPU reference (6 positive checks per ROM, 30 total).
  - Checks host shim rejection paths return negative codes and exact
    per-rejection `dust_gpu_host_last_error` messages: invalid handle, null
    source/destination, short destination, zero source/destination dimensions,
    overflowing and oversized source/destination dimensions, oversized image
    buffers, invalid rotation, zero scale, non-fitting and scale-overflow
    rotated targets (19 rejection checks).
  - Prints one `PASS <rom> ...` line per ROM plus a summary; exits nonzero on
    any hash, layout, API, host-shim, or pixel mismatch.
- `build.sh` — optional C ABI build via Blood 0.0.26 if
  `target/libdust_blood_core.so` / `target/dust_core.h` are missing, generates
  homebrew ROMs with `tools/gen_homebrew_roms.py` if missing, compiles
  `../desktop_gpu/c/dust_gpu.c`, `../desktop_gpu/c/dust_gpu_host.c` (with
  `../desktop_gpu/c` on the include path for `dust_gpu.h`/`dust_gpu_host.h`) +
  the test with `-std=c11 -O2 -Wall -Wextra -Werror`, links the C ABI shared
  library with rpath and wgpu-native static library, and runs the test.
- `.gitignore` — ignores the local `build/` output.

## Build and test

From `experiments/blood-dust`:

```bash
packages/desktop_gpu_integration/build.sh
```

Optional environment overrides:

- `WGPU_NATIVE_PREFIX` (default `/tmp/opencode/wgpu-native`)
- `CC` (default `clang`)
- `DUST_BLOOD_CORE_LIB` (default `target/libdust_blood_core.so`)
- `DUST_ROMS_DIR` (default `target/roms`)
- `BLOOD_BIN` / `BLOOD_TOOLCHAIN` / `BLOOD_STD_STORE` when building the C ABI

Expected output:

```text
PASS homebrew_ds.nds fb_hash=0xd441745aa1af2325 transforms=32 hash_1x=0xd441745aa1af2325
PASS homebrew_ds_bg4.nds fb_hash=0x85b79a202ddf56aa transforms=32 hash_1x=0x85b79a202ddf56aa
PASS homebrew_ds_obj.nds fb_hash=0x9a024109e3df4494 transforms=32 hash_1x=0x9a024109e3df4494
PASS homebrew_ds_affine.nds fb_hash=0x4bb1203367c3b2b8 transforms=32 hash_1x=0x4bb1203367c3b2b8
PASS homebrew_ds_3d.nds fb_hash=0xbc52c854787b4034 transforms=32 hash_1x=0xbc52c854787b4034
GPU host shim PASS: 30 positive + 19 rejection checks (49 total)
GPU integration gate PASS: 5/5 ROMs, 160 pixel-exact present cases + 5 1x hash-preservation checks
```

## Environment dependencies

- Blood 0.0.26 toolchain
  (`/tmp/opencode/bloodtc/.toolchain/0.0.26/blood`, `BLOOD_TOOLCHAIN=local`,
  `BLOOD_STD_STORE=/tmp/opencode/bloodtc/.toolchain/0.0.26/std-store`) only if
  rebuilding the C ABI library/header.
- wgpu-native v29 headers and `lib/libwgpu_native.a`
  (`/tmp/opencode/wgpu-native` by default).
- A headless wgpu adapter (Vulkan/lavapipe or equivalent) available to
  wgpu-native; no window/display is opened.
- clang/cc with C11 and `python3` for ROM generation.

## Limits

- The gate uses the C ABI as the emulation oracle (`libdust_blood_core.so`),
  not the official `packages/desktop_ui` runtime. The GPU code is the
  standalone `packages/desktop_gpu` prototype and is not yet wired into the
  official UI runtime; this package only tests framebuffer presentation.
- Little-endian host assumption: the packed `0xAABBGGRR` `u32` framebuffer
  layout in memory equals RGBA8 bytes only on little-endian; the test and host
  shim enforce this at compile time when compiler endianness macros are
  available and fall back to a runtime check otherwise.
- Only the presentation paths (`dust_gpu_present_framebuffer` and the host shim
  `dust_gpu_host_present_rgba_u32`, which delegates to it) are exercised on
  real ROM frames; the GPU tile/affine/OBJ/3D/scene pipelines have their own
  synthetic pixel-diff gates in `packages/desktop_gpu`.
- Not integrated into workspace/CI/lock or other packages.
