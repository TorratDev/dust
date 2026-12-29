# desktop_gpu — F3 GPU host API spike

Minimal standalone C11 + Blood spike for a Dust GPU host extension seam using
the wgpu-native v29 C API (`webgpu.h` + `wgpu.h`) and `libwgpu_native.a`.
It is **headless/offscreen only** and is **not linked into `desktop_ui`** yet.

## Files

- `c/dust_gpu.h` — C API: context lifecycle, `dust_gpu_render_fullscreen_quad`,
  `dust_gpu_present_framebuffer`, `dust_gpu_render_tiles`, `dust_gpu_last_error`,
  plus `dust_gpu_pixel_format`, `dust_gpu_rotation`, and `dust_gpu_tile`.
- `c/dust_gpu.c` — headless `WGPUInstance`/`WGPUAdapter`/`WGPUDevice` setup,
  WGSL full-screen quad shader with rotation uniform, WGSL instanced tile
  shader with source-alpha blending, offscreen render targets, and
  `CopyTextureToBuffer` + `MapRead` readback. Nearest filtering + clamped UVs;
  no sRGB conversion.
- `c/test_dust_gpu.c` — standalone C test covering:
  - RGBA8/BGRA8 fullscreen quad formats and non-integer `2x2 -> 5x3` coverage;
  - 256x384 DS framebuffer presentation at 1x and 2x, rotations
    90/180/270 (clockwise), centered letterboxing, RGBA8/BGRA8 source/target,
    and invalid scale/fit/rotation rejection, all pixel-exact;
  - a small alpha-blended instanced tile scene over a clear color (tile order,
    overlap, transparent texels, RGBA8/BGRA8), compared against a CPU reference
    (tolerance 0 for alpha 0/255; tolerance ±1 for fractional alpha due to
    UNORM8 blend rounding), plus clear-only and invalid-rect rejection.
- `src/lib.blood` — `extern service DustGpu`, `Tile`, constants, and thin Blood
  wrappers for all three render entry points.
- `package.blood` — FFI symbol declarations for the Blood package.
- `build.sh` — compiles and runs the C spike/test with clang/cc.

## Build and test

```bash
# Uses /tmp/opencode/wgpu-native by default.
packages/desktop_gpu/build.sh

# Or point at another wgpu-native prefix:
WGPU_NATIVE_PREFIX=/path/to/wgpu-native packages/desktop_gpu/build.sh

# Blood type/FFI check from the workspace root (experiments/blood-dust):
$B check packages/desktop_gpu
```

Equivalent C command (no LLVM 19 needed):

```bash
clang -std=c11 -O2 -Wall -Wextra -Werror \
  -I experiments/blood-dust/packages/desktop_gpu/c \
  -I /tmp/opencode/wgpu-native/include \
  experiments/blood-dust/packages/desktop_gpu/c/dust_gpu.c \
  experiments/blood-dust/packages/desktop_gpu/c/test_dust_gpu.c \
  /tmp/opencode/wgpu-native/lib/libwgpu_native.a \
  -lm -ldl -lpthread -o /tmp/test_dust_gpu
/tmp/test_dust_gpu
```

The C test prints:

```
dust_gpu C test OK: fullscreen RGBA8/BGRA8, 256x384 presentation (1x/2x, rotation 90/180/270, letterbox) and alpha-blended tile scene verified
```

## API seam

```c
dust_gpu_handle gpu = dust_gpu_create();
if (!gpu) { /* dust_gpu_last_error(0) is static */ }

// Existing fullscreen textured quad (arbitrary size, RGBA8/BGRA8).
dust_gpu_render_fullscreen_quad(
    gpu, src_pixels, src_len, src_w, src_h, DUST_GPU_PIXEL_RGBA8,
    dst_pixels, dst_len, dst_w, dst_h, DUST_GPU_PIXEL_RGBA8);

// DS framebuffer presentation: nearest, integer scale, centered black bars,
// clockwise rotation. Scale >= 1 and scaled/rotated content must fit target.
dust_gpu_present_framebuffer(
    gpu, src_pixels, src_len, 256, 384, DUST_GPU_PIXEL_RGBA8,
    DUST_GPU_ROTATION_0, 2, /* target 512x768 */
    dst_pixels, dst_len, 512, 768, DUST_GPU_PIXEL_RGBA8);

// Instanced 2D tiles from an RGBA8/BGRA8 atlas with source-alpha blending
// over a packed 0xRRGGBBAA clear color. Tiles draw in array order.
dust_gpu_tile tiles[] = {
    { .x = 0, .y = 0, .w = 8, .h = 8, .sx = 0, .sy = 0, .sw = 8, .sh = 8 },
};
dust_gpu_render_tiles(
    gpu, atlas_pixels, atlas_len, 64, 64, DUST_GPU_PIXEL_RGBA8,
    tiles, 1, 0x101820FFu,
    dst_pixels, dst_len, 256, 192, DUST_GPU_PIXEL_RGBA8);

const char *err = dust_gpu_last_error(gpu);
dust_gpu_destroy(gpu);
```

Pixels are 4 bytes per pixel, tightly packed. `dust_gpu_present_framebuffer`
accepts any RGBA8/BGRA8 source (typically a 256x384 DS canvas, or two 256x192
screens packed vertically). Rotation is clockwise; 90/270 swap the rotated
content dimensions. The destination target is cleared to opaque black and the
integer-scaled content is centered, so 1x into 256x384 is pixel-exact and 2x
into 512x768 duplicates each source pixel into a 2x2 block. Scale/fit/rotation
errors return negative codes via `dust_gpu_last_error`.

Tile destination/source rectangles must be inside the target/atlas. The
fragment output is blended with `SrcAlpha/OneMinusSrcAlpha` (alpha:
`One/OneMinusSrcAlpha`), non-premultiplied. Fractional-alpha results can differ
by at most 1 UNORM8 step from the CPU float reference across backends.

## Current blockers / limits

- **Still standalone, not linked into `desktop_ui`:** the Blood 0.0.25/0.0.26
  manifest rejects `include_dirs`/`lib_dirs`/`libs`/`ld_flags` paths outside the
  package (and in-package symlinks to `/tmp/opencode/wgpu-native`), so
  `package.blood` declares only FFI symbols; the C library is built/linked
  separately via `build.sh` until wgpu-native headers/library are installed in
  an allowed system directory or vendored in-package. Blood wrappers are
  type/FFI-checked only, not natively linked or executed against the C library.
- **Headless/offscreen only:** no `WGPUSurface`/window swapchain or presentation
  timing yet; window presentation will later plug into this context.
- Single mip level, unorm formats only (`RGBA8Unorm`/`BGRA8Unorm`); no sRGB,
  filtering modes, clearing/letterbox color control, clipping of out-of-target
  tiles, or full DS GPU command translation. Tile scaling handles nearest
  sampling but tests focus on 1:1 tile rects; the tile scene is an instancing/
  blending pattern spike, not the DS 2D rasterizer port.
- Requires a working wgpu-native backend at runtime (Vulkan/OpenGL; local
  verification used the system Vulkan/lavapipe stack).
