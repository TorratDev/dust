# desktop_gpu — F3 GPU host API spike

Minimal C11 + Blood spike for a Dust GPU host extension seam using the
wgpu-native v29 C API (`webgpu.h` + `wgpu.h`) and `libwgpu_native.a`.

## Files

- `c/dust_gpu.h` — C API: `dust_gpu_create/destroy`,
  `dust_gpu_render_fullscreen_quad`, `dust_gpu_last_error`.
- `c/dust_gpu.c` — headless `WGPUInstance`/`WGPUAdapter`/`WGPUDevice` setup,
  WGSL full-screen triangle + textured quad sampling, offscreen render target,
  and `CopyTextureToBuffer` + `MapRead` readback.
- `c/test_dust_gpu.c` — standalone C test covering RGBA8/BGRA8 source and target
  formats, full-screen coverage/scaling (`2x2 -> 5x3`), and short-buffer rejection.
- `src/lib.blood` — `extern service DustGpu` and thin Blood wrappers.
- `package.blood` — FFI symbol declarations for the Blood package.
- `build.sh` — compiles and runs the C spike/test with clang.

## Build and test

```bash
# Uses /tmp/opencode/wgpu-native by default.
packages/desktop_gpu/build.sh

# Or point at another wgpu-native prefix:
WGPU_NATIVE_PREFIX=/path/to/wgpu-native packages/desktop_gpu/build.sh
```

Equivalent command:

```bash
clang -std=c11 -O2 -Wall -Wextra -Werror \
  -I packages/desktop_gpu/c \
  -I /tmp/opencode/wgpu-native/include \
  packages/desktop_gpu/c/dust_gpu.c \
  packages/desktop_gpu/c/test_dust_gpu.c \
  /tmp/opencode/wgpu-native/lib/libwgpu_native.a \
  -lm -ldl -lpthread -o /tmp/test_dust_gpu
/tmp/test_dust_gpu
```

## API seam

```c
dust_gpu_handle gpu = dust_gpu_create();
dust_gpu_render_fullscreen_quad(
    gpu,
    src_pixels, src_len, src_w, src_h, DUST_GPU_PIXEL_RGBA8 /* or BGRA8 */,
    dst_pixels, dst_len, dst_w, dst_h, DUST_GPU_PIXEL_RGBA8 /* or BGRA8 */);
const char *err = dust_gpu_last_error(gpu);
dust_gpu_destroy(gpu);
```

Pixels are 4 bytes per pixel, tightly packed. The source texture uses
`RGBA8Unorm`/`BGRA8Unorm` and the offscreen target uses the same format pair so
channel order is preserved through sampling and readback. Sampling is nearest,
clamped to edge; there is no sRGB conversion.

## Verified output

```
dust_gpu C test OK: RGBA8/BGRA8 fullscreen quad readback verified (4x4 and 2x2->5x3)
```

`blood check packages/desktop_gpu` also reports `ok: check`.

## Current blockers / limits

- **Blood linking is not wired in `package.blood` yet:** the Blood 0.0.25
  manifest rejects `include_dirs`/`lib_dirs`/`libs`/`ld_flags` paths outside the
  package (and rejects in-package symlinks to `/tmp/opencode/wgpu-native`).
  `package.blood` therefore declares only the FFI symbols; the C library is
  built/linked separately via `build.sh` until wgpu-native headers/library are
  installed in an allowed system directory or vendored in-package.
- The spike is **headless/offscreen only** (no `WGPUSurface` or window swapchain
  yet). Window presentation can plug into the same context once the host window
  layer supplies a surface.
- Single-size, mip-1 unorm formats only (`RGBA8Unorm`/`BGRA8Unorm`); no sRGB,
  scaling mode control, or other pixel formats.
- Requires a working wgpu-native backend at runtime (Vulkan/OpenGL; the local
  verification used the system Vulkan/lavapipe stack).
