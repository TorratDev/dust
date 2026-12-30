# desktop_gpu — F3 GPU host API spike

Minimal standalone C11 + Blood spike for a Dust GPU host extension seam using
the wgpu-native v29 C API (`webgpu.h` + `wgpu.h`) and `libwgpu_native.a`.
It is **headless/offscreen only** and is **not linked into `desktop_ui`** yet; no runtime
GPU wiring is claimed.

## Files

- `c/dust_gpu.h` — C API: context lifecycle, `dust_gpu_render_fullscreen_quad`,
  `dust_gpu_present_framebuffer`, `dust_gpu_render_tiles`,
  `dust_gpu_render_bg_tilemap`, `dust_gpu_render_bg_affine`, `dust_gpu_render_objs`,
  `dust_gpu_render_bg_objs`, `dust_gpu_render_objs_affine`,
  `dust_gpu_render_bg_objs_affine`, `dust_gpu_render_3d`,
  `dust_gpu_render_3d_cull`, `dust_gpu_render_3d_paletted`,
  `dust_gpu_render_3d_paletted_cull`, `dust_gpu_render_3d_fog`,
  `dust_gpu_render_3d_paletted_fog`, `dust_gpu_render_3d_edge`,
  `dust_gpu_render_3d_paletted_edge`, `dust_gpu_render_scene`,
  `dust_gpu_render_scene_ffi`, `dust_gpu_render_scene_ex_ffi`,
  `dust_gpu_render_scene_ex2_ffi`, `dust_gpu_render_scene_ex3_ffi`,
  `dust_gpu_render_scene_ex4_ffi`, `dust_gpu_apply_brightness`,
  `dust_gpu_last_error`, plus
  `dust_gpu_pixel_format`, `dust_gpu_rotation`, `dust_gpu_tile_bpp`,
  `dust_gpu_affine_map_mode`, `dust_gpu_3d_tex_wrap`, `dust_gpu_cull_mode`,
  `dust_gpu_scene_order`,
  `dust_gpu_scene_bg_mode`, `dust_gpu_fog`, `dust_gpu_edge`,
  `dust_gpu_brightness_mode`, `dust_gpu_brightness`, `dust_gpu_blend`,
  `dust_gpu_mosaic`,
  `dust_gpu_scene_desc`, `dust_gpu_tile`, `dust_gpu_oam_entry`, and
  `dust_gpu_vertex_3d`.
- `c/dust_gpu.c` — headless `WGPUInstance`/`WGPUAdapter`/`WGPUDevice` setup,
  WGSL full-screen quad shader with rotation uniform, WGSL instanced tile
  shader with source-alpha blending, WGSL DS tilemap background shader
  (fullscreen fragment, storage buffers for tile data/palette/map + uniform
  scroll/backdrop), WGSL DS affine background shader (fullscreen integer
  fixed-point 8.8 fragment transform, same storage buffers + uniform matrix/
  reference/map mode), WGSL instanced OBJ sprite shader (CPU-expanded OAM
  quads,
  storage buffers for tile data/palette + uniform bpp, alpha-0 discard,
  source-alpha blend with per-sprite 50% semi-transparent alpha, priority
  group ordering, optional transparent-index-0 BG draw in the same render
  pass),
  WGSL affine OBJ sprite shader/pipeline (per-instance clipped screen box,
  integer 8.8 inverse matrix sampling around box/texture centers, double-size
  bounds, index-0 discard, same semi-transparent/priority blend and ordering,
  same tile/palette storage buffers, optional BG draw in the same render
  pass), WGSL 3D geometry pipeline (vertex buffer, Depth32Float depth attachment,
  textured/solid, opaque/blended, and none/back/front cull pipeline variants),
  WGSL 3D paletted
  texture pipeline (R8Uint index texture + BGR555 palette storage buffer +
  uniform bpp/bank/wrap, 4bpp nibble decode, index-0 discard, opaque/blended
  and none/back/front cull variants), WGSL 3D edge-marking path (per-triangle ID vertex attribute,
  R32Uint polygon-ID + R32Float window-depth color attachments alongside the
  RGBA8/BGRA8 color target, fullscreen post-process reading color/ID/depth with
  `textureLoad` and blending edge color by 4-neighbor coverage), multi-layer
  scene compositing (LoadOp_Load passes per layer into an RGBA8/BGRA8 target,
  BG tilemap/affine + solid/textured/paletted 3D with optional fog/edge
  marking + normal or affine OBJ in configurable fixed order, Depth32Float
  attachment only on the 3D pass, ping-pong color targets when the 3D edge
  post-process runs, optional DS EVA/EVB 2D layer blending via destination
  snapshot texture + dedicated blend shaders/pipelines, with per-sprite OBJ
  passes for sequential overlap order, flat Blood FFI struct/flat bridge
  including the extended scene bridges), WGSL DS master brightness fullscreen post-process (integer
  8-bit RGB adjustment, alpha preserved, RGBA8/BGRA8 pipelines, standalone
  apply and optional scene post-pass),
  offscreen render targets, and `CopyTextureToBuffer` + `MapRead` readback.
  Nearest filtering + clamped/wrapped UVs; no sRGB conversion.
- `c/dust_gpu_host.h` / `c/dust_gpu_host.c` — thin C host bridge exposed through
  `dust_gpu_host_create/destroy/present_rgba_u32/last_error` (declared in
  `package.blood` and `src/lib.blood` alongside the unchanged base `dust_gpu_*`
  symbols; exercised positively and by rejection checks in the sibling
  `desktop_gpu_integration` harness/tests, 49 host-shim checks: 30 positive + 19
  rejection, while the default `desktop_gpu` C suite focuses on the 310 core GPU
  PASS checks and does not call `dust_gpu_host_*`):
  wraps a `dust_gpu` context handle (own magic and last-error string), exposes
  `dust_gpu_host_present_rgba_u32` for packed u32 framebuffers (`0xAABBGGRR`
  LE == RGBA8), validates pointers, nonzero dimensions within
  `DUST_GPU_MAX_IMAGE_DIM` (8192) / `DUST_GPU_MAX_IMAGE_BYTES` (128 MiB),
  destination capacity, rotation/scale and rotated/scaled target fit, then
  delegates to `dust_gpu_present_framebuffer`. Validation failures update
  `dust_gpu_host_last_error`. Little-endian is enforced at compile time when
  endian macros are defined, with a runtime check fallback.
- `c/test_dust_gpu.c` — standalone C test covering:
  - RGBA8/BGRA8 fullscreen quad formats and non-integer `2x2 -> 5x3` coverage;
  - direct `dust_gpu_present_framebuffer` / `render_fullscreen_quad` invalid
    input rejections (invalid handle, null buffers, short destination, zero
    dst dimensions, overflowing `0x80000000` dimensions, huge scale) without
    aborting;
  - 256x384 DS framebuffer presentation at 1x and 2x, rotations
    90/180/270 (clockwise), centered letterboxing, RGBA8/BGRA8 source/target,
    and invalid scale/fit/rotation rejection, all pixel-exact;
  - a small alpha-blended instanced tile scene over a clear color (tile order,
    overlap, transparent texels, RGBA8/BGRA8), compared against a CPU reference
    (tolerance 0 for alpha 0/255; tolerance ±1 for fractional alpha due to
    UNORM8 blend rounding), plus clear-only and invalid-rect rejection;
  - DS tilemap background pixel-diff gate: 4bpp/8bpp, palette banks, H/V
    flips, scrolling/wrapping, 32x32 and 16x16 maps, 256x192 and 256x384
    targets, RGBA8/BGRA8 output, transparent color-0 -> backdrop, deterministic
    PRNG data, and invalid-input rejection, compared pixel-exact against a CPU
    reference.
  - DS affine background pixel-diff gate: 4bpp/8bpp tile data, palette banks,
    flips, transparency/backdrop, identity+scroll, 2x/0.5x scale, 90/180/270
    rotation, arbitrary fixed-point rotation (222,-128,128,222), fractional 8.8
    reference point, wrap and clamp map modes (32x32 and 16x16 maps), 256x192
    and 256x384 targets, RGBA8/BGRA8 output, all byte-exact against a CPU
    reference; plus invalid-input rejection (bad map mode, bpp, palette/map
    lengths, tile index, truncated data, short/null destination, bad format).
  - 3D paletted texture pixel-diff gate: 4bpp/8bpp palette textures with
    BGR555 palettes and palette banks, odd-width 4bpp nibble order, hflip via
    texcoords, negative UV clamp/wrap, wrap/clamp at edges, index-0
    transparency showing the clear color, vertex color modulation, blended
    pipeline with index-0 discard, depth-tested overlapping quads in both draw
    orders, 256x192 and 256x384 targets, RGBA8/BGRA8 output, and a perspective
    trapezoid (edge and texel-boundary pixels masked), all byte-exact except
    the fractional-alpha blend (tolerance ±1) and masked perspective interior
    (tolerance 0); plus invalid-input rejection.
  - 3D triangle pipeline pixel-diff gate (256x192, RGBA8/BGRA8): CPU ortho
    MVP solid quad and triangle; nearest-sampled 16x16 texture quad scaled 2x;
    overlapping depth-test quads rendered far-first and near-first (near always
    wins, exact); opaque vs `SrcAlpha/OneMinusSrcAlpha` blending (blend
    tolerance ±1 UNORM8); perspective trapezoid from a CPU perspective MVP with
    varying `w` and a color gradient (edge pixels within 2 px masked, tolerance
    ±2); clear-only draw and invalid-input rejection. Solid quad, textured
    quad, depth, clear and opaque cases compare byte-exact; the diagonal
    triangle and perspective trapezoid compare only strict-interior/exterior
    pixels away from rasterization edges.
  - 3D face-culling pixel-diff gate: explicit clip-space CCW (front) and CW
    (back) triangles, winding sample checks (none draws both, BACK keeps
    clip-CCW/front and drops clip-CW/back, FRONT keeps clip-CW/back), CPU
    signed-area reference diff (masked 2 px around triangle edges), solid,
    textured, and 4bpp/8bpp paletted variants, depth interaction (culled near
    front triangle writes no depth so far back face shows), alpha-blend
    interaction, 256x192/256x384, RGBA8/BGRA8, scene `cull_mode` + ex4 FFI
    equivalence with standalone rendering, and invalid cull enum rejection on
    all new entry points.
  - 3D linear fog pixel-diff gate: solid, RGBA8/BGRA8 textured, and
    4bpp/8bpp paletted fog at disabled/endpoint (byte-exact), fractional
    factor/alpha (tolerance ±1), BGR555 colors including high-bit ignore,
    near/far clamping, depth + alpha blend in both draw orders, per-fragment
    interpolated depth gradient (masked interior ±2), 256x192 and 256x384,
    RGBA8/BGRA8, plus invalid fog descriptor rejection for both entry points.
  - 3D edge marking pixel-diff gate: CPU reference rasterizes color/depth/ID
    buffers, then applies the 4-neighbor edge post-process; covers clear-only,
    single-pixel quad (coverage 1.0 exact), quad silhouettes (RGBA8/BGRA8,
    alpha 1/0.5/0, disabled), single diagonal triangle silhouette (hypotenuse
    band masked, legs exact), overlapping triangles/quads with different IDs
    (interior ID seam marked), same-ID adjacent quads (no seam), same-ID depth
    discontinuity threshold below/above |0.7-0.3|, RGBA8/BGRA8 textured and
    4bpp/8bpp paletted paths, alpha-blended 3D + edge, 256x192 and 256x384,
    and invalid edge/ID inputs. Pixel-exact where effective edge alpha is 0 or
    1; fractional coverage/alpha and texture/palette rounding allow ±1 UNORM8,
    blend + edge allows ±2; diagonal-edge bands are masked by 2.5 px.
  - DS OBJ sprite pixel-diff gate: single 8x8 and 16x16 sprites at integer
    positions, 32x32 and clipped 64x64 sprites, hflip/vflip/both, palette
    banks (4bpp) and ignored banks (8bpp), 4bpp/8bpp, transparent index 0
    showing backdrop, multiple overlapping sprites in draw order, clipping at
    all four edges and fully offscreen skip, zero-sprites backdrop clear, and
    BG+OBJ composites (4bpp/8bpp BG + OBJ at 256x192 RGBA/BGRA and 256x384
    RGBA with scrolling), all byte-exact against a CPU reference; plus
    invalid-input rejection.
  - DS affine OBJ sprite pixel-diff gate: affine identity/translation plus
    normal entries in the affine entry point, 2x/0.5x scale, double-size
    bounds, 90/180/270 rotation, arbitrary 30-degree matrix, hflip/vflip
    combined with the matrix, edge clipping/partial offscreen/offscreen skip,
    per-sprite clip box (including disabled clip), mixed normal/affine overlap
    draw order, 4bpp/8bpp palette banks, transparency/backdrop, 256x192 and
    256x384, RGBA8/BGRA8, BG tilemap + affine OBJ composites, and
    invalid-input rejection (matrix/double-size/flags/size/tile/input), all
    byte-exact against a CPU integer fixed-point reference.
  - DS OBJ priority/semi-transparency pixel-diff gate: per-sprite priority
    behind/above BG over a two-tile checkerboard BG (behind sprites show
    through transparent index-0 tiles, above sprites draw over BG), priority
    ordering without BG, semi-transparent sprites over backdrop/BG/other
    sprites, opaque sprites unchanged, mixed priority/semi overlap, affine +
    semi/priority combinations, 4bpp/8bpp, 256x192/256x384, RGBA8/BGRA8,
    invalid priority/semi field rejection on all OBJ paths, plus scene
    coverage in all layer orders with affine BG/OBJ and ex-FFI equivalence.
    Opaque cases compare byte-exact; semi-transparent blend cases allow ±1
    UNORM8 for fractional 0.5 blend rounding (matching the tile/3D blend
    convention).
  - DS master brightness post-process pixel-diff gate: standalone
    `dust_gpu_apply_brightness` CPU-reference integer formula (none/identity,
    EVY 0/1/8/16 increase/decrease, black/white/saturated colors, alpha
    preservation, in-place alias, 256x192/256x384, RGBA8/BGRA8) and scene
    brightness applied after BG+3D+OBJ composition in all target formats/sizes,
    plus invalid mode/EVY/input rejection.
  - Multi-layer scene compositor pixel-diff gate: BG-only (tilemap + affine),
    3D-only (solid depth-tested quads + textured, BGRA), OBJ-only, BG+3D
    opaque and alpha-blended over BG (±1 UNORM8), 3D+OBJ in both orders
    (OBJ over 3D, 3D over OBJ), full BG+3D+OBJ scenes in BG_3D_OBJ,
    3D_BG_OBJ and BG_OBJ_3D order, 256x192 and 256x384, RGBA8/BGRA8, affine
    BG+3D+OBJ, clear-only, and invalid-descriptor/layer input rejection.
    Extended coverage adds scene 3D linear fog, paletted 4bpp/8bpp 3D (with
    banks/wrap), edge marking with polygon IDs, fog+edge combined, and the
    flat `dust_gpu_render_scene_ex_ffi` bridge across 256x192 and 256x384,
    RGBA8/BGRA8 and layer order variants, with invalid fog/edge/paletted
    input rejection. Affine OBJ scene coverage (`obj_affine` flag) composites
    affine/rotated/scaled/double-size/clipped and mixed normal OAM entries
    with BG and 3D in all three layer orders across 256x192/256x384,
    RGBA8/BGRA8, 4bpp/8bpp with palette banks, transparency/backdrop, affine
    BG, and fog/edge/fog+edge combinations; the extended FFI bridge with
    `obj_affine = 1` matches the struct API, and invalid affine-flag, singular
    matrix, double-size-without-affine, flags and null-OAM cases are rejected.
    CPU reference composes the BG/OBJ/3D CPU references in the same layer
    order (affine OBJ uses the integer 8.8 CPU sprite reference; 3D rasterizer
    applies fog, palette sampling and edge post-process); axis-aligned
    opaque/textured cases compare byte-exact, fractional fog/edge allows ±1,
    and combined fog+edge or blended cases allow ±2.
  - DS EVA/EVB scene layer blend pixel-diff gate: manual CPU oracle values
    for floor division and clamping, exact weight combinations 0/16, 8/8,
    6/10, 10/6, 16/0, 0/16, 0/0 and 16/16 clamp; BG over backdrop, OBJ over
    BG/3D/backdrop, full BG+3D+OBJ in all layer orders, 4bpp/8bpp palette
    banks, affine BG + affine OBJ, transparent BG index 0 (backdrop and
    behind-sprite discard paths), semi-transparent OBJ with EVA/EVB override
    and `force_alpha_blend` legacy 50% mode, 256x192/256x384, RGBA8/BGRA8,
    `dust_gpu_render_scene_ex2_ffi` equivalence, and invalid EVA/EVB/flags
    (including >16 and invalid enabled/force flags) rejection.
  - DS-style 2D mosaic pixel-diff gate: BG tilemap with h/v sizes 2/2, 4/2,
    8/4 and 8/8 (4bpp/8bpp, scroll wrap, 256x192/256x384, RGBA8/BGRA8),
    affine BG rotation/scale with wrap/clamp, normal OBJ and affine OBJ
    (double-size, flips, clip box, offscreen/edge clipping) at independent
    h/v sizes, disabled 0/1 sizes, combined BG+OBJ scenes with priority and
    semi-transparency, EVA/EVB layer blend, `dust_gpu_render_scene_ex3_ffi`
    equivalence, and rejection of sizes >16. All cases compare against a CPU
    reference that quantizes screen coordinates to block origins; opaque and
    EVA/EVB cases are byte-exact (semi-transparency 50% blend tolerance ±1).
- `src/lib.blood` — `extern service DustGpu`, `Tile`, `Vertex3d`, `Fog`,
  `Edge`, `Brightness`, `Blend`, `Mosaic`, `Oam` (including affine matrix/flags, clip box, and
  `priority`/`semi_transparent` fields), constants (including `OAM_AFFINE`,
  `OAM_DOUBLE_SIZE`, `OBJ_PRIORITY_ABOVE`/`OBJ_PRIORITY_BEHIND`,
  `OBJ_OPAQUE`/`OBJ_SEMI_TRANSPARENT`, `TEX3D_CLAMP`/`TEX3D_WRAP`,
  `CULL_NONE`/`CULL_BACK`/`CULL_FRONT` and scene order/BG mode constants),
  and thin Blood wrappers for all render entry points including
  `render_objs_affine`, `render_bg_objs_affine`, `render_3d_cull`,
  `render_3d_paletted`, `render_3d_paletted_cull`, `render_3d_fog`,
  `render_3d_paletted_fog`, `render_3d_edge`,
  `render_3d_paletted_edge`, `render_scene` (via
  `dust_gpu_render_scene_ffi`), `render_scene_ex` (via
  `dust_gpu_render_scene_ex_ffi`, exposing paletted 3D, optional fog/edge
  flags, and the `obj_affine` flag), `render_scene_ex2` (via
  `dust_gpu_render_scene_ex2_ffi`, adding the `Blend` descriptor),
  `render_scene_ex3` (via `dust_gpu_render_scene_ex3_ffi`, adding the
  `Mosaic` descriptor), `render_scene_ex4` (via
  `dust_gpu_render_scene_ex4_ffi`, adding the 3D `cull_mode`), and
  `apply_brightness` (via `dust_gpu_apply_brightness`). Also exposes the host
  shim wrappers `host_create`, `host_destroy`, `host_present_rgba_u32`,
  `host_last_error`, and the `host_src_slice_covers` source-length guard (raw
  `@ptr` declarations match the pointer-only C signatures; `dst_cap` is the
  `dst` slice byte length and `size_t` maps to `u64` on 64-bit desktop targets).
- `package.blood` — FFI symbol declarations for the Blood package, including
  `dust_gpu_host_create`, `dust_gpu_host_destroy`,
  `dust_gpu_host_present_rgba_u32`, and `dust_gpu_host_last_error`.
- `src/tests.blood` — 1 Blood VM test for the pure host source-slice guard
  (short/overflowing buffers rejected, zero dimensions delegated to C, source
  slice covering the pixels accepted); FFI calls themselves are not linked in
  Blood tests. Run with `$B test packages/desktop_gpu`.
- `build.sh` — compiles and runs the C spike/test (the host bridge is compiled and
  linked; positive/rejection host-shim checks live in the
  `desktop_gpu_integration` harness); `--lib` builds the static `libdust_gpu.a`
  packaging target (`dust_gpu.o` + `dust_gpu_host.o`).

## Build and test

```bash
# Searches /tmp/opencode/wgpu-native, /usr/local, then /usr by default.
packages/desktop_gpu/build.sh

# Or override the wgpu-native prefix explicitly:
WGPU_NATIVE_PREFIX=/path/to/wgpu-native packages/desktop_gpu/build.sh

# Build the static C library packaging target (build/libdust_gpu.a,
# build/include/dust_gpu.h, build/include/dust_gpu_host.h, build/dust_gpu.pc):
packages/desktop_gpu/build.sh --lib
# or: BUILD_LIB=1 packages/desktop_gpu/build.sh

# Blood type/FFI check and VM test from the workspace root (experiments/blood-dust):
$B check packages/desktop_gpu
$B test packages/desktop_gpu
```

### Static library packaging (`--lib`)

`build.sh --lib` compiles `c/dust_gpu.c` and `c/dust_gpu_host.c` with
`-O2 -fPIC` and archives exactly `dust_gpu.o` and `dust_gpu_host.o` into
`build/libdust_gpu.a` (no wgpu-native objects are included; it self-checks the
exact archive members, required `dust_gpu`/`dust_gpu_host` symbols, and rejects
any defined symbol containing `wgpu`/`WGPU` across nm symbol types including
weak/common). It also stages the standalone public headers at
`build/include/dust_gpu.h` and `build/include/dust_gpu_host.h` (`dust_gpu.h`
only needs `<stddef.h>`/`<stdint.h>`; `dust_gpu_host.h` includes it) and writes
`build/dust_gpu.pc`.

Consumers can compile against the installed header and link the archive plus
wgpu-native and system libs (examples below run from this package directory):

```bash
# Direct linking; include dirs for the header are build/include (or c/).
# dust_gpu.c itself also needs the wgpu-native headers at
# <wgpu-prefix>/include (webgpu/webgpu.h, webgpu/wgpu.h) and the
# toolchain C sysroot; <wgpu-prefix> is WGPU_NATIVE_PREFIX or the
# prefix build.sh discovered.
clang -std=c11 -O2 \
  -I build/include \
  consumer.c build/libdust_gpu.a \
  "$(PKG_CONFIG_PATH=build pkg-config --variable=wgpu_prefix dust_gpu)/lib/libwgpu_native.a" \
  -lm -ldl -lpthread -o consumer

# Or via pkg-config:
PKG_CONFIG_PATH=build pkg-config --cflags --libs dust_gpu
clang -std=c11 -O2 consumer.c \
  $(PKG_CONFIG_PATH=build pkg-config --cflags dust_gpu) \
  $(PKG_CONFIG_PATH=build pkg-config --static --libs dust_gpu) \
  -o consumer
```

`dust_gpu.pc` is relocatable (`prefix=${pcfiledir}`) for the staged header and
library; its `Cflags` include the wgpu-native include dir and its
`Libs.private` carry `<wgpu-prefix>/lib/libwgpu_native.a -lm -ldl
-lpthread` for `pkg-config --static`. Positional `build.sh [out-dir]` still
selects the output directory (default `build/`).

Equivalent C command (no LLVM 19 needed):

```bash
clang -std=c11 -O2 -Wall -Wextra -Werror \
  -I experiments/blood-dust/packages/desktop_gpu/c \
  -I /tmp/opencode/wgpu-native/include \
  experiments/blood-dust/packages/desktop_gpu/c/dust_gpu.c \
  experiments/blood-dust/packages/desktop_gpu/c/test_dust_gpu.c \
  /tmp/opencode/wgpu-native/lib/libwgpu_native.a \
  -lm -ldl -lpthread -o /tmp/test_dust_gpu
# Adjust both /tmp/opencode/wgpu-native paths to the prefix build.sh used.
/tmp/test_dust_gpu
```

The C test prints PASS lines for each tilemap case followed by:

```
dust_gpu C test OK: fullscreen RGBA8/BGRA8, 256x384 presentation (1x/2x, rotation 90/180/270, letterbox), alpha-blended tile scene, DS tilemap background pixel-diff gate (4bpp/8bpp, banks, flips, scroll/wrap, backdrop), DS affine BG tilemap pixel-diff gate (identity/scroll, 2x/0.5x scale, 90/180/270 rotation, arbitrary fixed-point angle, fractional ref, wrap/clamp, 4bpp/8bpp, banks/flips, transparency/backdrop, RGBA8/BGRA8), 3D triangle pipeline pixel-diff gate (solid quad/triangle, nearest texture, depth test both orders, alpha blend, perspective trapezoid, RGBA8/BGRA8), 3D paletted texture pixel-diff gate (4bpp/8bpp, palette banks, nibble order, hflip/negative UV, wrap/clamp, index0 transparency, vertex color modulation, blend, depth both orders, perspective, 256x192/256x384, RGBA8/BGRA8), 3D face-culling pixel-diff gate (none/back/front, clip-CCW/CW winding, solid/textured/paletted, depth/blend, 256x192/256x384, RGBA8/BGRA8, scene ex4, invalid enums), 3D linear fog pixel-diff gate (solid/textured/paletted, BGR555 colors, alpha/depth range clamping, depth+blend, interpolated depth, 256x192/256x384, RGBA8/BGRA8, invalid inputs), 3D edge marking pixel-diff gate (single triangle/quad silhouettes, overlapping triangles/quads with different IDs, same-ID seams, depth threshold, alpha/coverage blending, textured/paletted paths, blend, 256x192/256x384, RGBA8/BGRA8, invalid inputs), and DS OBJ sprite pixel-diff gate (8x8..64x64, 4bpp/8bpp, banks, flips, transparency, overlap order, edge clipping/offscreen skip, BG+OBJ composite with backdrop), DS affine OBJ sprite pixel-diff gate (identity/translation, 2x/0.5x scale, double-size, 90/180/270 rotation, 30deg arbitrary matrix, hflip/vflip+matrix, clip box, edge clipping/offscreen skip, overlap order, 4bpp/8bpp banks, transparency/backdrop, 256x192/256x384, RGBA8/BGRA8, BG+affine OBJ composite, invalid inputs), DS OBJ priority/semi-transparent pixel-diff gate (behind/above BG, checkerboard BG transparency, semi over backdrop/BG/sprites, affine combos, 4/8bpp, 256x192/256x384, RGBA8/BGRA8, invalid priority/semi fields), and multi-layer scene compositor pixel-diff gate (BG/3D/OBJ layer orders BG_3D_OBJ / 3D_BG_OBJ / BG_OBJ_3D, tilemap+affine BG, opaque/blended/textured/paletted 3D, scene 3D fog and edge marking incl. fog+edge, BG+3D, 3D+OBJ, full scene, affine OBJ layer across layer orders/rotations/angles, 4bpp/8bpp banks, transparency/backdrop, 256x192/256x384, RGBA8/BGRA8, priority/semi OBJ in all layer orders/affine BG/FFI, fog/edge/fog+edge combos, extended FFI, invalid inputs), and DS master brightness post-process pixel-diff gate (none/EVY 0/1/8/16 increase/decrease, black/white/saturated colors, alpha preservation, in-place, 256x192/256x384, RGBA8/BGRA8, scene compositing + brightness, invalid inputs), and DS EVA/EVB scene layer blend pixel-diff gate (0/16, 8/8, 6/10, 16/0, 0/16, 0/0, 16/16 clamp, BG over backdrop, OBJ over BG/3D/backdrop, 4/8bpp, affine BG/OBJ, transparent index0, semi force-alpha, 256x192/256x384, RGBA8/BGRA8, ex2 FFI, invalid EVA/EVB/flags), and DS-style 2D mosaic pixel-diff gate (BG tilemap/affine and OBJ/affine OBJ 2/4/8 block sizes, disabled 0/1, offscreen/clip, 4/8bpp, 256x192/256x384, RGBA8/BGRA8, combined priority/semi/blend, ex3 FFI, invalid >16 sizes) verified
```
(with priority/semi-transparent OBJ coverage in standalone/affine/BG+OBJ/scene
gates and the extended FFI bridge).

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

// DS-style 2D background tilemap prototype. Palette is 256 BGR555 entries;
// tilemap entries are u16 (bits 0..9 tile, 10 hflip, 11 vflip, 12..15 bank).
// Color index 0 is transparent and shows the decoded opaque backdrop color.
// Scroll wraps modulo the map pixel size (map_width*8, map_height*8).
dust_gpu_render_bg_tilemap(
    gpu, tile_data, tile_data_len, DUST_GPU_TILE_BPP_4,
    palette, 256, map, 32 * 32, 32, 32, scroll_x, scroll_y, 0x001Fu,
    dst_pixels, dst_len, 256, 192, DUST_GPU_PIXEL_RGBA8);

// DS-style affine BG background (DS 8.8 signed fixed point, 256 = 1 pixel).
// Transform around target center (cx=dst_width/2, cy=dst_height/2):
//   sx_fixed = pa*(x-cx) + pb*(y-cy) + ref_x
//   sy_fixed = pc*(x-cx) + pd*(y-cy) + ref_y
//   source pixel = floor(sx_fixed/256), floor(sy_fixed/256)
// Identity with scroll (sx,sy): pa=pd=256, pb=pc=0,
// ref_x=(cx+scroll_x)*256, ref_y=(cy+scroll_y)*256. map_mode is
// DUST_GPU_AFFINE_WRAP (mod map pixel size) or DUST_GPU_AFFINE_CLAMP.
dust_gpu_render_bg_affine(
    gpu, tile_data, tile_data_len, DUST_GPU_TILE_BPP_4,
    palette, 256, map, 32 * 32, 32, 32,
    256, 0, 0, 256, (128 + 37) * 256, (96 + 211) * 256,
    DUST_GPU_AFFINE_WRAP, 0x001Fu,
    dst_pixels, dst_len, 256, 192, DUST_GPU_PIXEL_RGBA8);

// DS-style OBJ sprites over an opaque BGR555 backdrop, or over a BG tilemap.
// w/h are explicit multiples of 8 in 8..64; tiles are row-major from `tile`.
// flags: bit 0 hflip, bit 1 vflip, bits 8..11 palette bank (4bpp only).
dust_gpu_oam_entry oam[] = {
    { .x = 16, .y = 24, .tile = 0, .w = 16, .h = 16,
      .flags = DUST_GPU_OAM_HFLIP | (2u << DUST_GPU_OAM_BANK_SHIFT),
      .priority = 0u, .semi_transparent = 0u }, // above BG, opaque default
    { .x = -4, .y = 180, .tile = 8, .w = 32, .h = 32,
      .priority = 1u, .semi_transparent = 1u }, // behind BG, 50% blend
};
dust_gpu_render_objs(
    gpu, obj_tiles, obj_tiles_len, DUST_GPU_TILE_BPP_4,
    obj_palette, 256, oam, 2, 0x03E0u,
    dst_pixels, dst_len, 256, 192, DUST_GPU_PIXEL_RGBA8);
dust_gpu_render_bg_objs(
    gpu, bg_tile_data, bg_tile_data_len, DUST_GPU_TILE_BPP_4,
    bg_palette, 256, map, 32 * 32, 32, 32, scroll_x, scroll_y,
    obj_tiles, obj_tiles_len, DUST_GPU_TILE_BPP_4, obj_palette, 256,
    oam, 2, 0x001Fu,
    dst_pixels, dst_len, 256, 192, DUST_GPU_PIXEL_RGBA8);

// DS-style affine OBJ sprites (rotation/scaling, double-size bounds, optional
// clip box). OAM entries opt in with DUST_GPU_OAM_AFFINE and supply signed
// 8.8 pa..pd; DUST_GPU_OAM_DOUBLE_SIZE expands the screen box to 2w x 2h.
// Entries without AFFINE use identity. Composite over BG with
// dust_gpu_render_bg_objs_affine (same BG args as dust_gpu_render_bg_objs).
dust_gpu_oam_entry aom[] = {
    { .x = 12, .y = 8, .tile = 0, .w = 32, .h = 32,
      .flags = DUST_GPU_OAM_AFFINE | DUST_GPU_OAM_HFLIP |
               (2u << DUST_GPU_OAM_BANK_SHIFT),
      .pa = 222, .pb = -128, .pc = 128, .pd = 222,
      .clip_x = 8, .clip_y = 4, .clip_w = 48, .clip_h = 48 },
    { .x = 24, .y = 20, .tile = 4, .w = 16, .h = 16,
      .flags = DUST_GPU_OAM_AFFINE | DUST_GPU_OAM_DOUBLE_SIZE,
      .pa = 128, .pb = 0, .pc = 0, .pd = 128 },
};
dust_gpu_render_objs_affine(
    gpu, obj_tiles, obj_tiles_len, DUST_GPU_TILE_BPP_4,
    obj_palette, 256, aom, 2, 0x03E0u,
    dst_pixels, dst_len, 256, 192, DUST_GPU_PIXEL_RGBA8);
dust_gpu_render_bg_objs_affine(
    gpu, bg_tile_data, bg_tile_data_len, DUST_GPU_TILE_BPP_4,
    bg_palette, 256, map, 32 * 32, 32, 32, scroll_x, scroll_y,
    obj_tiles, obj_tiles_len, DUST_GPU_TILE_BPP_4, obj_palette, 256,
    aom, 2, 0x001Fu,
    dst_pixels, dst_len, 256, 192, DUST_GPU_PIXEL_RGBA8);

// 3D triangle list: vertices are clip-space (CPU applies any MVP matrix),
// WebGPU depth z/w in [0,1], clipped/perspective-divided by the GPU and mapped
// to the 256x192 top-left framebuffer. Depth clear 1.0, Less test, depth write
// on, culling disabled by default (both faces rasterized). Backface culling
// is opt-in via dust_gpu_render_3d_cull / _paletted_cull with cull_mode
// DUST_GPU_CULL_NONE/BACK/FRONT: front is clip-space CCW (x right / y up,
// positive signed area; top-left y-down screen area negative). Pass
// texture_width==0 && texture_height==0 for solid-color geometry, or an
// RGBA8/BGRA8 texture for nearest-sampled color*texel. blend 0 is opaque
// (fragment RGBA written as-is), blend 1 uses SrcAlpha/OneMinusSrcAlpha
// (alpha: One/OneMinusSrcAlpha).
dust_gpu_vertex_3d verts[] = {
    // Two triangles for an axis-aligned 64x48 quad at (32,24), z = 0.5.
    { -0.75f, 0.75f, 0.5f, 1.0f, 1, 0, 0, 1, 0, 0 },
    { -0.25f, 0.75f, 0.5f, 1.0f, 1, 0, 0, 1, 1, 0 },
    { -0.75f, 0.25f, 0.5f, 1.0f, 1, 0, 0, 1, 0, 1 },
    { -0.25f, 0.75f, 0.5f, 1.0f, 1, 0, 0, 1, 1, 0 },
    { -0.25f, 0.25f, 0.5f, 1.0f, 1, 0, 0, 1, 1, 1 },
    { -0.75f, 0.25f, 0.5f, 1.0f, 1, 0, 0, 1, 0, 1 },
};
dust_gpu_render_3d(
    gpu, verts, 6, NULL, 0, 0, 0, DUST_GPU_PIXEL_RGBA8,
    0, 0x101820FFu,
    dst_pixels, dst_len, 256, 192, DUST_GPU_PIXEL_RGBA8);
// Same draw with backface culling (cull clip-CW faces, keep clip-CCW):
// dust_gpu_render_3d_cull(gpu, verts, 6, NULL, 0, 0, 0,
//     DUST_GPU_PIXEL_RGBA8, 0, 0x101820FFu,
//     dst_pixels, dst_len, 256, 192, DUST_GPU_PIXEL_RGBA8,
//     DUST_GPU_CULL_BACK);

// 3D paletted texture (DS-style 4bpp/8bpp index texture + 256-entry BGR555
// palette). palette_bank 0..15 applies to 4bpp only; tex_wrap selects clamp
// or negative-safe wrap; color index 0 is discarded (no color/depth write).
dust_gpu_render_3d_paletted(
    gpu, verts, 6, index_data, index_len, 16, 16,
    DUST_GPU_TILE_BPP_4, palette, 256, 2, DUST_GPU_3D_TEX_WRAP,
    0, 0x101820FFu,
    dst_pixels, dst_len, 256, 192, DUST_GPU_PIXEL_BGRA8);

// 3D linear depth fog: BGR555 fog color, alpha 0..1 strength, near/far window
// depth (clip z/w). out.rgb = mix(fragment.rgb, fog_rgb, clamp((z-near)/
// (far-near),0,1)*alpha), alpha unchanged, applied before blend.
dust_gpu_fog fog = { .color_bgr555 = 0x7E00u, .alpha = 1.0f,
                     .near_depth = 0.1f, .far_depth = 0.9f };
dust_gpu_render_3d_fog(
    gpu, verts, 6, NULL, 0, 0, 0, DUST_GPU_PIXEL_RGBA8,
    0, 0x101820FFu, &fog,
    dst_pixels, dst_len, 256, 192, DUST_GPU_PIXEL_RGBA8);
dust_gpu_render_3d_paletted_fog(
    gpu, verts, 6, index_data, index_len, 16, 16,
    DUST_GPU_TILE_BPP_4, palette, 256, 2, DUST_GPU_3D_TEX_WRAP,
    0, 0x101820FFu, &fog,
    dst_pixels, dst_len, 256, 192, DUST_GPU_PIXEL_BGRA8);

// DS-style 3D edge marking: polygon_ids has one nonzero ID per triangle;
// color_rgb8 is 0xRRGGBB; depth_threshold is in window-depth units.
dust_gpu_edge edge = { .color_rgb8 = 0xFF8000u, .alpha = 1.0f,
                       .depth_threshold = 0.05f, .enabled = 1u };
uint32_t poly_ids[2] = { 1u, 1u }; // 6 vertices = 2 triangles
dust_gpu_render_3d_edge(
    gpu, verts, 6, poly_ids, 2, NULL, 0, 0, 0, DUST_GPU_PIXEL_RGBA8,
    0, 0x101820FFu, &edge,
    dst_pixels, dst_len, 256, 192, DUST_GPU_PIXEL_RGBA8);
// Paletted equivalent with the same edge descriptor:
dust_gpu_render_3d_paletted_edge(
    gpu, verts, 6, poly_ids, 2, index_data, index_len, 16, 16,
    DUST_GPU_TILE_BPP_4, palette, 256, 2, DUST_GPU_3D_TEX_WRAP,
    0, 0x101820FFu, &edge,
    dst_pixels, dst_len, 256, 192, DUST_GPU_PIXEL_BGRA8);

// Multi-layer BG + 3D + OBJ scene in one offscreen render. Layers are
// enabled by bg_mode != BG_NONE, vertex_count > 0, oam_count > 0.
// Layer order: BG_3D_OBJ, 3D_BG_OBJ (opaque BG covers 3D), or BG_OBJ_3D.
// Optional 3D extras: paletted texture fields, fog, edge + polygon_ids.
// Optional affine OBJ layer: .obj_affine = 1 (OAM entries use pa..pd and
// clip_x/clip_y/clip_w/clip_h; 0 keeps regular OBJ validation).
dust_gpu_scene_desc scene = {
    .layer_order = DUST_GPU_SCENE_BG_3D_OBJ,
    .bg_mode = DUST_GPU_SCENE_BG_TILEMAP,
    .bg_tile_data = tile_data, .bg_tile_data_len = tile_data_len,
    .bg_bpp = DUST_GPU_TILE_BPP_4, .bg_palette = palette, .bg_palette_len = 256,
    .bg_map = map, .bg_map_len = 32 * 32, .map_width = 32, .map_height = 32,
    .scroll_x = scroll_x, .scroll_y = scroll_y,
    .vertices = verts, .vertex_count = 6,
    .texture_format = DUST_GPU_PIXEL_RGBA8, .blend = 0,
    // Optional: .texture_paletted = 1, .texture_bpp = 4, .palette = pal,
    // .palette_len = 256, .palette_bank = 0, .tex_wrap = DUST_GPU_3D_TEX_CLAMP,
    // .fog = &fog, .edge = &edge, .polygon_ids = ids, .polygon_id_count = 2,
    .obj_tile_data = obj_tiles, .obj_tile_data_len = obj_tiles_len,
    .obj_bpp = DUST_GPU_TILE_BPP_4, .obj_palette = obj_palette,
    .obj_palette_len = 256, .oam = oam, .oam_count = 2,
    .backdrop_bgr555 = 0x001Fu,
    // Optional DS-style EVA/EVB blend for BG/OBJ layers over the current
    // destination (zero-initialized = disabled/legacy blending):
    // .layer_blend = { .enabled = 1, .eva = 6, .evb = 10,
    //                  .force_alpha_blend = 0 },
    // Optional DS-style 2D mosaic (0/1 disabled per axis; 2..16 block size):
    // .mosaic = { .bg_h = 4, .bg_v = 2, .obj_h = 8, .obj_v = 4 },
    // Optional 3D face culling (0 = NONE default; BACK or FRONT from
    // dust_gpu_cull_mode; applies to all 3D scene variants):
    // .cull_mode = DUST_GPU_CULL_BACK,
};
dust_gpu_render_scene(
    gpu, &scene, dst_pixels, dst_len, 256, 192, DUST_GPU_PIXEL_RGBA8);
// Blood slice bridge for the extended options:
// render_scene_ex(gpu, ..., oam, obj_affine, layer_order, backdrop, ...)
// (flat C bridge: dust_gpu_render_scene_ex_ffi).
// Blood render_scene_ex2 / C dust_gpu_render_scene_ex2_ffi additionally take
// a Blend descriptor (NULL/zeroed disables EVA/EVB).
// Blood render_scene_ex3 / C dust_gpu_render_scene_ex3_ffi additionally take
// a Mosaic descriptor (NULL/zeroed disables 2D mosaic).
// Blood render_scene_ex4 / C dust_gpu_render_scene_ex4_ffi additionally take
// a trailing 3D cull_mode (0 = DUST_GPU_CULL_NONE).

// DS master brightness over a completed RGBA8/BGRA8 frame (src/dst may alias).
// Direct 8-bit formula: increase c' = c + ((255-c)*evy)/16;
// decrease c' = c - (c*evy)/16; evy 0..16; RGB only (alpha unchanged).
dust_gpu_brightness bright = { .mode = DUST_GPU_BRIGHTNESS_INCREASE, .evy = 8u };
dust_gpu_apply_brightness(
    gpu, dst_pixels, dst_len, 256, 192, DUST_GPU_PIXEL_RGBA8,
    &bright, dst_pixels, dst_len);
// Or set scene.brightness = bright before dust_gpu_render_scene to apply it
// to the completed scene (after all layers/edge marking) in the same call.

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

### Host shim

`dust_gpu_host_present_rgba_u32` is the pointer-based C host entry point and is
exposed to Blood through the unchanged base `dust_gpu_*` plus the host symbols
`dust_gpu_host_create/destroy/present_rgba_u32/last_error` in
`package.blood`/`src/lib.blood`:

- `host_create() -> u64` / `host_destroy(gpu: u64)`
- `host_present_rgba_u32(gpu, src: [u32], src_w, src_h, rotation, scale, mut dst: [u8],
  dst_w, dst_h) -> i32` — passes raw `@ptr` slices (the C shim has pointer-only
  `src`/`dst_u8` parameters) and the `dst` slice byte length as `dst_cap`.
- `host_last_error(gpu) -> std.ffi.CStr`

Because the C shim takes no source length, the Blood wrapper rejects a source
slice shorter than `src_w * src_h` pixels with `-5` before FFI (via
`host_src_slice_covers`; this wrapper-side rejection does not update the C error
string); zero dimensions are still passed through to C (null buffers are checked
first and return `-2`, otherwise zero dimensions return `-3`). The sibling `desktop_gpu_integration` harness/tests
(`packages/desktop_gpu_integration/tests/test_gpu_integration.c`, 49 host-shim
checks: 30 positive + 19 rejection) exercise the C entry points; the default
`desktop_gpu` C suite focuses on the 310 core GPU PASS checks and never calls
`dust_gpu_host_*`. The 1 Blood VM test covers the pure source-slice guard only
(the package still does not link the C library, so FFI calls are check-only). Host
handles are opaque wrappers around a `dust_gpu` context with their own error
string; validation failures update `dust_gpu_host_last_error` (for example
`invalid GPU handle`, `null source buffer`, `zero destination dimension`,
`source dimensions too large`, `destination buffer too small`, `invalid
rotation or scale`, `scaled framebuffer does not fit destination target`) and
return negative codes (`-1` invalid handle, `-2` null buffer, `-3`
dimension/size, `-5` buffer too small/overflow, `-6` rotation/scale/fit).
`DUST_GPU_MAX_IMAGE_DIM` (8192) and `DUST_GPU_MAX_IMAGE_BYTES` (128 MiB) are
enforced by the host shim and by direct image APIs such as
`dust_gpu_present_framebuffer`, `dust_gpu_render_fullscreen_quad` and the
other image entry points; oversized dimensions are rejected before any size
multiplication or wgpu call (including `bytesPerRow`/readback calculations).
The host shim takes no source byte length, so callers must supply
`src_w * src_h` packed u32 pixels.

Tile destination/source rectangles must be inside the target/atlas. The
fragment output is blended with `SrcAlpha/OneMinusSrcAlpha` (alpha:
`One/OneMinusSrcAlpha`), non-premultiplied. Fractional-alpha results can differ
by at most 1 UNORM8 step from the CPU float reference across backends.

### DS background tilemap prototype

`dust_gpu_render_bg_tilemap` renders one DS-style BG layer:

- Tile data: 4bpp (32 bytes per 8x8 tile, low nibble = left pixel) or 8bpp
  (64 bytes per tile). `tile_data_len` is bytes and must be a non-zero multiple
  of the tile size.
- Palette: exactly 256 BGR555 entries (`palette_len` is the entry count).
  BGR555 decodes in the shader with 5-bit expansion `(v << 3) | (v >> 2)` and
  alpha 255. In 4bpp mode palette index = `bank * 16 + color_index`; in 8bpp
  mode the bank bits are ignored and index = `color_index`.
- Tilemap: `map_width * map_height` u16 entries (`map_len` is the entry count).
  Entry bits 0..9 tile index (validated against the tile count), bit 10 hflip,
  bit 11 vflip, bits 12..15 palette bank.
- Source pixels are 8-bit index data; the fullscreen fragment shader computes
  map tile/texel coordinates from destination pixels + scroll, wraps modulo
  `map_width*8` / `map_height*8`, applies flips, and samples the palette from
  storage buffers. Host byte order is assumed little-endian for packed
  u16/byte storage.
- Transparency semantics: color index 0 is always transparent and outputs the
  opaque decoded backdrop color (`backdrop_bgr555`); palette slot 0 is never
  drawn. No alpha blending or second layer yet.
- Pixel-diff gate: the C test uses a fixed-seed xorshift PRNG to build tiles,
  palette, and maps, renders GPU + CPU reference pixel loops for the same
  inputs, and requires byte-exact equality over all cases (4bpp/8bpp, banks,
  flips, scroll/wrap, 256x192 and 256x384, RGBA8/BGRA8, backdrop pixels present).

### DS affine background prototype

`dust_gpu_render_bg_affine` renders one DS-style affine BG layer using the same
tile/palette/map inputs and validation as `dust_gpu_render_bg_tilemap`:

- **Transform:** `pa/pb/pc/pd` and `ref_x/ref_y` are signed DS 8.8 fixed-point
  values (256 = 1.0 pixel), all `int32_t`. Around the integer target center
  `cx = dst_width/2`, `cy = dst_height/2`, for output pixel `(x,y)`:
  `sx_fixed = pa*(x-cx) + pb*(y-cy) + ref_x`,
  `sy_fixed = pc*(x-cx) + pd*(y-cy) + ref_y`, and the sampled source tilemap
  pixel is `floor(sx_fixed/256)`, `floor(sy_fixed/256)` (arithmetic floor,
  negative-safe). Identity at scroll `(sx,sy)` is `pa=pd=256, pb=pc=0`,
  `ref_x=(cx+sx)*256`, `ref_y=(cy+sy)*256`. Rotation/scaling matrices use the
  same convention (e.g. 90deg: `pa=0, pb=256, pc=-256, pd=0`; 30deg:
  `pa=222, pb=-128, pc=128, pd=222` in 8.8).
- **Map addressing:** `map_mode = DUST_GPU_AFFINE_WRAP` wraps source pixel
  coordinates modulo `map_width*8` / `map_height*8` with negative-safe modulo;
  `DUST_GPU_AFFINE_CLAMP` clamps source coordinates to
  `[0, map_width*8-1]` / `[0, map_height*8-1]` (edge tiles stretch outside the
  map). Entries still carry 4bpp/8bpp tile index, hflip/vflip, and palette bank;
  color index 0 shows the opaque decoded `backdrop_bgr555`.
- **Exactness:** the WGSL shader uses only integer fixed-point arithmetic
  (`floor_div256`, modulo/clamp, storage-buffer tile/palette reads), not float
  sampling, so every test case compares byte-exact against the CPU reference,
  including arbitrary angle and fractional 8.8 reference points. 32-bit signed
  overflow of matrix products is not detected/check-protected; callers keep
  products in `i32` range.
- **Not yet:** per-BG `PA..PD` register reload/latching per HBlank/scanline,
  8.8 reference-point hardware coordinate wrapping of the DS screen, affine
  map allocation sizes beyond arbitrary `map_width x map_height`, and BG
  priority/order compositing. Still one opaque affine BG layer.

### DS OBJ sprite prototype

`dust_gpu_render_objs` renders sprites over an opaque decoded
`backdrop_bgr555`; `dust_gpu_render_bg_objs` composites behind-BG sprites, the
BG tilemap, and above-BG sprites in that order in the same target/render pass
(see priority semantics below).

- **OAM entry:** `x`/`y` are signed `i16` top-left screen coordinates (no
  256x192 coordinate wrap). Sprites are clipped to the destination target on
  all edges; entries fully offscreen are skipped. `w`/`h` are explicit sprite
  dimensions, multiples of 8 in `8..64` (8x8, 16x16, 32x32, 64x64, etc.).
  `tile` is the top-left 8x8 tile and the sprite consumes
  `(w/8) * (h/8)` tiles in row-major order (`tile + ty*(w/8) + tx`); the whole
  range is validated against `tile_data`.
- **Flags:** `flags` bit 0 = hflip, bit 1 = vflip, bits 8..11 = palette bank
  (4bpp only; ignored for 8bpp); all other bits are rejected (existing
  `0x10` invalid-flag behavior is preserved).
- **Tiles/palette:** same 4bpp/8bpp 8x8 tile packing and 256-entry BGR555
  palette as the BG tilemap layer (palette slot 0 is never drawn).
- **Priority (`priority`):** 0 = above BG (default), 1 = behind BG; other
  values are rejected. Sprites with priority 1 draw before the BG layer and
  sprites with priority 0 draw after BG. Array order is preserved within each
  priority group. In `dust_gpu_render_objs` / `_objs_affine` (no BG layer) the
  behind group still draws first over the backdrop, then the above group, so
  the priority split is visible even without BG. In BG+OBJ calls, behind
  sprites are hidden where BG is opaque and show through where BG samples
  transparent color index 0 (BG runs with transparent index-0 mode and the
  target is cleared to the opaque backdrop). With no behind-priority sprite,
  the existing opaque BG path is used unchanged.
- **Semi-transparency (`semi_transparent`):** 0 = opaque (default), 1 =
  semi-transparent; other values are rejected. Opaque sprite pixels blend 50%
  over the current destination with `SrcAlpha/OneMinusSrcAlpha` color and
  `One/OneMinusSrcAlpha` alpha (shader outputs alpha 0.5; CPU reference uses
  `0.5*src + 0.5*dst` on each channel). Color index 0 stays fully transparent
  (discarded). Blending composes sequentially in draw order over backdrop, BG,
  or earlier sprites; opaque sprites still write alpha 1 and unchanged RGB.
  Fractional half-blend results allow ±1 UNORM8 versus the CPU float reference
  for backend rounding, while opaque cases remain byte-exact.
- **Pixel-diff gate:** CPU reference fills backdrop / renders behind sprites /
  draws BG transparent-index-0 / draws above sprites with the same flipping,
  indexing, clipping and blending rules. Existing OBJ and BG+OBJ cases remain
  byte-exact; the priority/semi gate also covers mixed priority overlap,
  affine+semi/priority, 4/8bpp, 256x192/256x384, RGBA8/BGRA8 and invalid
  priority/semi field rejection.

### DS affine OBJ sprite prototype

`dust_gpu_render_objs_affine` renders OBJ sprites (normal and affine) over an
opaque decoded `backdrop_bgr555`; `dust_gpu_render_bg_objs_affine` draws the
same behind-BG / BG / above-BG ordering as `_bg_objs` in one target/render
pass. Existing `dust_gpu_render_objs` / `_bg_objs` semantics are unchanged and
still reject affine/double-size flag bits; both `_affine` entry points honor
the same `priority` and `semi_transparent` OAM fields.

- **OAM extension:** `dust_gpu_oam_entry` adds `pa,pb,pc,pd` (signed 8.8 fixed
  point, 256 = 1 pixel) and optional per-sprite clip fields
  `clip_x,clip_y,clip_w,clip_h`. Flags gain bit 2 `DUST_GPU_OAM_AFFINE` and
  bit 3 `DUST_GPU_OAM_DOUBLE_SIZE` (double-size requires affine). Entries
  without AFFINE use identity (`pa=pd=256`, `pb=pc=0`) and ignore matrix
  fields. `clip_w == 0` or `clip_h == 0` disables clipping; otherwise the
  screen rect is intersected with the clip box, target bounds, and edge
  clipping still applies.
- **Bounds / double-size:** base size is `w x h` (multiples of 8, 8..64);
  screen bounds are `bound_w x bound_h` at top-left `(x,y)`, where
  `bound_w = 2*w, bound_h = 2*h` with DOUBLE_SIZE and `w x h` otherwise.
  Entries whose intersected box is empty/offscreen are skipped.
- **Transform (exact integer 8.8, matching WGSL/CPU):** for output pixel
  `(px,py)`, with screen box center `cx = x + bound_w/2`,
  `cy = y + bound_h/2` and texture center `w/2, h/2`:
  `lx_f = pa*(px-cx) + pb*(py-cy) + (w/2)*256`,
  `ly_f = pc*(px-cx) + pd*(py-cy) + (h/2)*256`,
  `lx = floor(lx_f/256)`, `ly = floor(ly_f/256)` (arithmetic floor,
  negative-safe). Pixels outside `[0,w) x [0,h)` are discarded. Identity gives
  1:1 top-left alignment; `pa=pd=128` is 2x magnification, `pa=pd=512` is 0.5x
  shrink; rotations use e.g. 90deg `(0,256,-256,0)`, 180deg
  `(-256,0,0,-256)`, 270deg `(0,-256,256,0)`, arbitrary 30deg
  `(222,-128,128,222)`. Double-size identity centers the normal-size sprite
  inside the 2x box; double-size + 2x scale fills the box.
- **Flips/order/tiles/palette:** hflip/vflip flags mirror the in-bounds local
  coordinate after matrix sampling (`lx = w-1-lx`, `ly = h-1-ly`), so they
  compose with the matrix. 4bpp/8bpp tile packing, palette banks (4bpp only),
  index-0 transparency, priority behind/above BG, semi-transparent 50% blend,
  and array-order overwrite within a priority group match the normal OBJ path.
  Invalid matrices (singular: `pa*pd == pb*pc`), double-size without affine,
  flags, priority/semi values, dimensions and tile spans are rejected.
- **Exactness/pixel-diff gate:** the WGSL shader computes the transform with
  i32 8.8 arithmetic (`floor_div256`) per output pixel and compares against a
  CPU integer reference byte-exact across identity/translation, 2x/0.5x scale,
  double-size, 90/180/270 and 30deg rotation, flips+matrix, clip box, edge
  clipping/partial offscreen/offscreen skip, mixed overlap order,
  4bpp/8bpp banks, transparency/backdrop, 256x192 and 256x384, RGBA8/BGRA8,
  BG+affine OBJ composites, priority/semi-transparent combinations, and
  invalid-input rejection. 32-bit signed overflow of matrix products is
  unchecked like affine BG (keep products in i32 range). Still one sprite pass;
  no DS OBJ mosaic, 1D mapping, screen-coordinate wrap, or >1-bit priority
  levels. Affine OBJ is enabled in `dust_gpu_render_scene` via
  `obj_affine = 1` (regular OBJ remains the default and still rejects affine
  flag bits).

### DS-style 3D triangle pipeline prototype

`dust_gpu_render_3d` renders a triangle list (vertex buffer of
`dust_gpu_vertex_3d`: clip-space position + RGBA color + UV) into an offscreen
RGBA8/BGRA8 target with a Depth32Float attachment.

- **Clip space / projection:** vertices are clip-space after a CPU MVP or
  projection matrix (`w > 0`, WebGPU depth `z/w` in `[0,1]`, NDC y-up). The GPU
  does perspective divide and the top-left viewport mapping to `dst_width x
  dst_height`. No fixed-function DS matrix stack yet; the CPU supplies the
  matrix-transformed vertices. No near-plane z-clipping beyond hardware clip
  volumes.
- **Depth:** Depth32Float cleared to 1.0, compare `Less`, depth write enabled,
  culling disabled by default (`dust_gpu_render_3d` and zero-initialized scene
  descriptors draw both faces). Optional face culling is available through
  `dust_gpu_render_3d_cull` / `_paletted_cull` and
  `dust_gpu_scene_desc.cull_mode` (see the culling section below). Draw order
  still matters for fragments that fail or equal depth (no `LessEqual`, no
  depth bias).
- **Shading:** solid color (`fs_solid`) when texture width/height are 0/0, or
  vertex color * nearest/clamped texture sample (`fs_textured`) when an
  RGBA8/BGRA8 texture is supplied (no palette/4bpp textures in this entry
  point, no lighting, or perspective-correct texture filtering beyond hardware
  nearest). Linear depth fog is available separately via
  `dust_gpu_render_3d_fog` / `dust_gpu_render_3d_paletted_fog` (see below).
- **Blending:** `blend = 0` writes fragment RGBA directly; `blend = 1` uses
  `SrcAlpha/OneMinusSrcAlpha` for color and `One/OneMinusSrcAlpha` for alpha.
  No destination-alpha or additive modes yet.
- **Pixel-diff gate:** axis-aligned integer-edged quads/textures/depth/blend
  cases are byte-exact against a CPU barycentric reference (blend ±1 for
  fractional alpha). Diagonal/projected triangle edges follow the GPU top-left
  fill rule, so the CPU reference checks pixels at least 1.5–2 px inside or
  outside the polygon edge and allows ±2 UNORM8 for perspective-correct
  gradient interpolation. The CPU reference assumes `w > 0` and no clipping.

### 3D face culling

Optional backface/frontface culling is additive and backward compatible:
existing `dust_gpu_render_3d` / `dust_gpu_render_3d_paletted`, fog/edge
entry points, and zero-initialized scene descriptors keep culling disabled
(`DUST_GPU_CULL_NONE = 0`). New entry points:

- `dust_gpu_render_3d_cull(..., dst_format, cull_mode)` — solid/textured
  triangles plus trailing cull mode.
- `dust_gpu_render_3d_paletted_cull(..., dst_format, cull_mode)` — paletted
  4bpp/8bpp triangles plus trailing cull mode.
- `dust_gpu_scene_desc.cull_mode` (trailing field) applies to the scene 3D
  layer across all solid/textured/paletted, blend, fog, and edge pipeline
  variants; `dust_gpu_render_scene_ex4_ffi` / Blood `render_scene_ex4`
  expose it to flat FFI callers. Other values outside `0..2` return `-6`
  (`invalid cull mode` / `invalid scene 3D cull mode`).

**Winding convention (GPU vs CPU):** pipelines keep `frontFace = CCW`;
WebGPU evaluates winding after perspective divide in clip-space orientation
(x right, y up). A triangle is front-facing when its signed area
`(x1-x0)*(y2-y0) - (y1-y0)*(x2-x0)` in clip space is positive (CCW). Because
the top-left framebuffer maps y down (`sy = (0.5 - ndc_y*0.5)*height`), the
same front face has negative signed area in screen-space pixel coordinates;
the CPU reference uses that sign (`cpu_triangle_culled`). `DUST_GPU_CULL_BACK`
culls back-facing (clip-CW) triangles and keeps clip-CCW front faces;
`DUST_GPU_CULL_FRONT` culls front-facing (clip-CCW) triangles and keeps
clip-CW back faces. Culling happens before rasterization/depth writes, so a
culled nearer triangle does not occlude a farther visible face.

**Tests:** CPU signed-area reference + GPU pixel diff for solid, textured,
and paletted 4bpp/8bpp triangles of both windings across none/back/front,
depth and alpha-blend interaction, 256x192/256x384, RGBA8/BGRA8; explicit
centroid checks verify BACK keeps clip-CCW and FRONT keeps clip-CW; scene
`cull_mode` matches standalone rendering and `ex4` FFI; invalid enum values
are rejected. Standalone fog/edge entry points do not take a cull parameter
(use the scene layer for culling combined with fog/edge).

### DS-style 3D paletted texture prototype

`dust_gpu_render_3d_paletted` renders a 3D triangle list with a DS-style
paletted texture, keeping `dust_gpu_render_3d` (RGBA8/BGRA8 textures) intact.
Vertices/transform, depth test, clear color and opaque/blended pipeline
variants match `dust_gpu_render_3d`.

- **Texture data:** `texture_data` holds color indices only. 4bpp rows are
  packed low nibble = left pixel with row stride `ceil(width/2)` bytes; an odd
  width ignores the high nibble of the last byte. 8bpp is one byte per texel.
  `texture_len` must cover `ceil(width/2)*height` (4bpp) or `width*height`
  (8bpp). The data is uploaded as an `R8Uint` texture and decoded in WGSL with
  `textureLoad` (no filtering).
- **Palette:** exactly 256 host-order BGR555 entries (`palette_len == 256`),
  decoded with 5-bit expansion `(v << 3) | (v >> 2)` and alpha 255. In 4bpp
  mode palette index = `palette_bank * 16 + color_index` (`palette_bank` in
  `0..15`); in 8bpp mode the bank is validated but ignored. Palette slot 0 of
  each bank is never sampled.
- **Sampling:** nearest texel at `floor(uv * tex_size)`. `tex_wrap` is
  `DUST_GPU_3D_TEX_CLAMP` (clamp negative/overflowing texel coords to the edge
  texel) or `DUST_GPU_3D_TEX_WRAP` (negative-safe modulo texture dimensions).
  UVs are interpolated by the rasterizer (perspective-correct); hflip works
  via reversed UVs, and negative UVs exercise clamp/wrap.
- **Shading/transparency:** color index 0 is transparent and discards the
  fragment (no color or depth write, so the clear color or an earlier draw
  shows through). Nonzero indices output
  `vertex_color * decoded_palette_color` with alpha = vertex alpha; `blend = 0`
  writes directly, `blend = 1` uses `SrcAlpha/OneMinusSrcAlpha`
  (alpha `One/OneMinusSrcAlpha`). DS 3D has no per-texel alpha beyond index-0
  transparency.
- **Pixel-diff gate:** the C test builds deterministic 4bpp/8bpp index
  textures and BGR555 palettes (even-channel values make `0.5`/`1.0` vertex
  color modulation byte-exact), renders GPU + CPU reference (nibble decode,
  palette bank, nearest sample, perspective-correct UV, index-0 skip before
  depth write), and compares byte-exact for axis-aligned quads, odd widths,
  hflip, negative UV, wrap/clamp, depth order, 256x192 and 256x384, RGBA8/BGRA8.
  Fractional-alpha blending allows ±1 UNORM8. The perspective trapezoid
  compares strictly interior pixels away from polygon edges and texel
  boundaries. Invalid inputs (bpp, bank, wrap, palette/length, null buffers,
  short texture/dst, dimensions, format, blend, vertex count) are rejected.

### DS-style 3D linear fog

`dust_gpu_render_3d_fog` and `dust_gpu_render_3d_paletted_fog` add DS-style
depth fog to the solid/textured and paletted 3D paths; the original functions
are unchanged and produce the same pixels.

- **Descriptor (`dust_gpu_fog`):** `color_bgr555` is decoded like palette
  colors with `(v << 3) | (v >> 2)` per 5-bit channel (bits above bit 14 are
  ignored); `alpha` is the maximum fog strength in `[0,1]` (`0` disables fog);
  `near_depth` and `far_depth` are window depths (`clip z / clip w`, the same
  `[0,1]` depth used by the depth buffer) requiring `far_depth > near_depth`.
  Invalid descriptors (null, alpha outside `[0,1]`/NaN, non-finite range,
  `far <= near`) return `-6` (null fog returns `-2`).
- **Formula:** per fragment, with interpolated window depth `z`:
  `t = clamp((z - near_depth) / (far_depth - near_depth), 0, 1) * alpha`,
  `out.rgb = mix(fragment.rgb, fog_rgb, t)`, `out.a = fragment.a`. Fog is
  applied after texture/palette modulation and index-0 discard, before the
  `blend` stage, so blending uses fogged RGB with the original alpha.
- **Exactness/pixel-diff gate:** the C CPU references apply the identical
  formula per rasterized pixel. Cases at `t = 0` or `t = 1` (fog disabled,
  near/far clamps, full fog with BGR555 colors incl. high-bit ignore) are
  byte-exact; fractional fog factors and alpha-blended fog allow ±1 UNORM8
  float mix drift; a per-fragment interpolated-depth triangle uses the masked
  interior ±2 gate. Coverage: solid, RGBA8/BGRA8 textured, 4bpp/8bpp paletted,
  depth + alpha blend both draw orders, 256x192/256x384, RGBA8/BGRA8, and
  invalid fog descriptors for both entry points. Blood exposes `Fog` plus
  `render_3d_fog` / `render_3d_paletted_fog`.
- **Scene integration:** `dust_gpu_scene_desc.fog` applies the same fog to
  the scene 3D layer (solid/textured/paletted), and it can be combined with
  scene edge marking. The standalone `_edge` entry points still do not take a
  fog descriptor. Fog follows linear window depth rather than the DS hardware
  fog table/offset/density registers or per-polygon fog toggle.

### DS-style 3D edge marking

`dust_gpu_render_3d_edge` and `dust_gpu_render_3d_paletted_edge` add a
simplified DS edge-marking pass to the solid/textured and paletted triangle
paths. Original `dust_gpu_render_3d*` entry points are unchanged.

- **Descriptor (`dust_gpu_edge`):** `color_rgb8` is `0xRRGGBB` (bits above 23
  ignored); `alpha` is the edge opacity/coverage scale in `[0,1]`;
  `depth_threshold` is a finite non-negative window-depth threshold;
  `enabled` is `0` (plain 3D output) or `1` (run edge post-process). Invalid
  descriptors return `-6`; a null edge pointer returns `-2`.
- **Polygon IDs:** `polygon_ids` holds one nonzero `u32` per triangle
  (`polygon_id_count == vertex_count / 3`; `0` is reserved for empty/background
  and rejected; NULL is allowed only with `vertex_count == 0`). Missing IDs or
  count mismatch return `-2`/`-6`. Each triangle's ID is expressed as a flat
  per-vertex `u32` attribute (44-byte expanded vertex buffer) so the 3D pass
  writes it alongside color.
- **Attachments / readability:** the 3D pass renders into an internal
  RGBA8/BGRA8 color target plus an `R32Uint` polygon-ID target (cleared to 0)
  and an `R32Float` window-depth target (cleared to 1.0), with the existing
  `Depth32Float` test buffer. The post-process binds color (`Float`), ID
  (`Uint`), and depth (`UnfilterableFloat`) textures with `TextureBinding` and
  reads them with `textureLoad` (no sampler/filtering); it writes the final
  destination target. `enabled = 0` still runs the post-process but returns
  base color unchanged.
- **Formula:** for each displayed pixel (`id != 0`), inspect in-bounds
  4-neighbors (left/right/up/down; out-of-bounds neighbors are ignored). A
  neighbor differs when its ID is `0`, its ID differs, or (same ID)
  `|depth_n - depth_p| > depth_threshold`. `coverage = differing_neighbors / 4`
  (0, 0.25, 0.5, 0.75, 1.0); `eff = clamp(edge.alpha * coverage, 0, 1)`;
  `out.rgb = base.rgb*(1-eff) + edge.rgb*eff`; `out.a = base.a +
  eff*(1-base.a)`. Empty/background pixels are never marked. Index-0 paletted
  fragments discard before writing ID/depth, so holes act as empty neighbors.
  Blended geometry writes color via the blend pipeline but writes ID/depth
  directly for visible fragments.
- **Exactness/pixel-diff gate:** the C CPU reference rasterizes color/depth/ID
  with the same barycentric rules and applies the same post-process. Clear-only,
  single-pixel coverage 1.0, disabled/alpha-0 cases are byte-exact; fractional
  coverage/alpha and texture/palette nearest rounding allow ±1 UNORM8; blended
  3D + edge allows ±2; diagonal polygon edges use a 2.5 px masked band while
  axis-aligned edges/silhouettes/interior ID seams are compared directly.
  Coverage includes textured RGBA8/BGRA8, 4bpp/8bpp paletted, 256x192/256x384,
  RGBA8/BGRA8, same-ID seams, depth-threshold mark/suppress, and invalid
  edge/ID inputs. Blood exposes `Edge`, `render_3d_edge`, and
  `render_3d_paletted_edge`.
- **Scene integration:** `dust_gpu_scene_desc.edge` + `polygon_ids` runs the
  same post-process on the scene 3D layer (solid/textured/paletted), including
  in-bounds neighbor marking against the composed color; scene fog can be
  combined with it via a dedicated fog+edge shader pipeline. The post-process
  runs immediately after the 3D layer using a ping-pong color texture, so
  later OBJ layers are not marked and earlier BG pixels only serve as
  background for ID comparison.
- **Limits:** no DS `DISPCNT`/edge-color register integration, no per-polygon
  edge toggle/priority beyond the ID, no 1-bit hardware stencil/EVA nuance,
  standalone `_edge` entry points do not combine with fog (only scene edge
  does), and polygon IDs are full `u32` (not restricted to the DS 6-bit/8-bit
  ID space).

### Multi-layer BG/3D/OBJ scene composition

`dust_gpu_render_scene` renders a simplified DS-style multi-layer frame to one
offscreen target. `dust_gpu_scene_desc` selects layers and order; the flat
`dust_gpu_render_scene_ffi` entry point is the slice-based Blood bridge with
identical semantics.

- **Layers:** BG is `DUST_GPU_SCENE_BG_NONE`, `BG_TILEMAP` (same inputs as
  `dust_gpu_render_bg_tilemap`, uses `scroll_x/scroll_y`), or `BG_AFFINE`
  (same inputs as `dust_gpu_render_bg_affine`, uses `pa..map_mode`). 3D is
  enabled when `vertex_count > 0` and supports solid/textured
  (`dust_gpu_render_3d`) and paletted 4bpp/8bpp (`texture_paletted != 0`,
  `texture_bpp`, `palette/len`, `palette_bank`, `tex_wrap`) paths with
  optional `cull_mode` (NONE/BACK/FRONT), `fog` and/or `edge` +
  `polygon_ids`; fog+edge uses dedicated WGSL pipelines. Paletted options,
  fog/edge and cull mode are still validated but ignored for drawing with
  `vertex_count == 0`. OBJ is enabled when `oam_count > 0`; with
  `obj_affine == 0` (default, backward compatible) it uses the regular
  instanced sprite pipeline and validation, while `obj_affine == 1` uses the
  affine OBJ pipeline/validation (mixed normal and affine/double-size OAM
  entries with `pa..pd` matrix and optional clip boxes); other values are
  rejected. OAM `priority`/`semi_transparent` fields are validated and honored
  in both OBJ modes. A zero layer count or `BG_NONE` disables that layer; all
  layers disabled produces a backdrop clear. `dust_gpu_render_scene_ex_ffi` /
  Blood `render_scene_ex` wrap all extended options (with `use_fog`/`use_edge`/
  `obj_affine` flags; 0 ignores the descriptor or disables the option).
  `dust_gpu_render_scene_ex4_ffi` / Blood `render_scene_ex4` append the 3D
  `cull_mode` argument.
- **Simplified order:** `DUST_GPU_SCENE_BG_3D_OBJ` draws BG then 3D then OBJ;
  `DUST_GPU_SCENE_3D_BG_OBJ` draws 3D then BG then OBJ (the opaque BG covers
  the 3D layer); `DUST_GPU_SCENE_BG_OBJ_3D` draws BG then OBJ then 3D (3D is
  folded over both 2D layers). This is fixed whole-layer ordering, not DS
  priority registers or scanline priority windows. Per-sprite priority adds a
  two-level split inside that order: when a BG layer is enabled and any OBJ
  entry has `priority == 1`, those behind-BG sprites draw in an extra pass
  immediately before the BG pass (after any 3D that precedes BG), then BG runs
  with transparent color index 0, and `priority == 0` sprites draw at the
  normal OBJ stage. So for `BG_3D_OBJ`: behind-OBJ -> BG -> 3D ->
  above-OBJ; for `3D_BG_OBJ`: 3D -> behind-OBJ -> BG -> above-OBJ; for
  `BG_OBJ_3D`: behind-OBJ -> BG -> above-OBJ -> 3D. With no BG layer, all OBJ
  sprites draw at the OBJ stage with the behind-priority group first and the
  above-priority group second. With BG and no behind-priority sprite, the
  existing opaque BG path is unchanged.
- **EVA/EVB layer blend:** `dust_gpu_scene_desc.layer_blend` optionally
  replaces legacy fixed alpha blending for BG/OBJ layers with DS-style EVA/EVB
  weights (see the section below). The field is named `layer_blend` because
  `dust_gpu_scene_desc.blend` is the existing 3D layer blend flag.
- **Target/clear/depth semantics:** the target is cleared once to the opaque
  decoded `backdrop_bgr555` (also the BG/OBJ transparent backdrop). Each layer
  runs in its own render pass on the same color target with `LoadOp_Load`
  after the first pass, preserving prior contents. 2D pipelines are not
  depth-tested and opaque BG/OBJ pixels overwrite whatever 3D wrote. The 3D
  layer has a dedicated `Depth32Float` attachment cleared to 1.0 only in the
  3D pass (compare `Less`, writes enabled), so depth testing only orders 3D
  triangles against each other and never against 2D layers.
- **Formats/exactness:** arbitrary target dimensions and RGBA8/BGRA8 are
  accepted; the test gate covers 256x192 and 256x384. Axis-aligned
  solid/textured/paletted opaque cases and depth order compare byte-exact;
  fractional fog, edge coverage, semi-transparent OBJ and fractional-alpha
  blend allow ±1 UNORM8; combined fog+edge and blended edge cases allow ±2.
  Scene edge marking uses
  an R32Uint polygon-ID and R32Float window-depth attachment on the 3D pass
  and a second color target for the post-process output, swapping targets
  before later layers/final readback. No CPU-side compositing is done in the
  GPU path.

### DS-style EVA/EVB layer blending (BLDMOD subset)

`dust_gpu_scene_desc.layer_blend` (`dust_gpu_blend`) adds DS-style blend
weights for 2D scene layers, exposed in C through the trailing struct field
and `dust_gpu_render_scene_ex2_ffi`, and in Blood through `Blend` /
`render_scene_ex2`. Existing entry points and zero-initialized descriptors
keep legacy behavior unchanged (`enabled == 0`).

- **Descriptor:** `enabled` 0/1, `eva` source/top weight 0..16, `evb`
  destination/bottom weight 0..16, `force_alpha_blend` 0/1. Values above 16
  or non-0/1 flags return `-6` (not clamped). Weights do not need to sum to
  16; output clamps to 255.
- **Exact integer formula (per 8-bit RGB channel, floor division):**
  `out.rgb = min((src.rgb * eva + dst.rgb * evb) / 16, 255)`;
  `out.a = 255` (opaque output; destination alpha is not blended). `src` is
  the decoded 8-bit BGR555 palette color, `dst` the current 8-bit
  destination pixel.
- **Application (minimal clear subset):** when enabled, BG and OBJ pixels
  blend with EVA/EVB over the current destination, which covers OBJ over
  BG/3D/backdrop and BG over backdrop/3D in the fixed scene layer orders.
  OBJ color index 0 remains transparent (discarded). BG color index 0 keeps
  legacy behavior: discard when behind-priority sprites exist (allowing them
  to show through), otherwise write opaque backdrop unblended. 3D layer
  blending and standalone single-layer render entry points are unchanged.
- **Semi-transparent OBJ:** with `force_alpha_blend == 0` EVA/EVB overrides
  the sprite's 50% alpha (output is opaque as the formula defines). With
  `force_alpha_blend == 1`, semi-transparent OBJ pixels keep legacy 50%
  source-alpha blending (per-channel `(src + dst + 1) / 2`, opaque output)
  while opaque OBJ pixels still use EVA/EVB. With `enabled == 0`,
  semi-transparent OBJ keeps legacy 50% blending on all paths.
- **Implementation:** the scene target is pre-cleared to the backdrop, then
  for each blend-enabled BG/OBJ pass the current color target is copied to a
  snapshot texture bound to a dedicated blend shader; OBJ sprites draw one
  pass per instance so overlapping sprites blend sequentially in order.
  Integer math in WGSL matches the CPU reference byte-exact; the pixel-diff
  gate uses tolerance 0 for the integer weight cases.
- **Limits:** scene-level weights only (no per-sprite/per-layer independent
  weights), no DS BLDMOD target selection (BG0..BG3/OBJ/backdrop 1st/2nd
  target selection), no 3D-layer EVA/EVB, no per-scanline effects, and no
  hardware 5-bit intermediate rounding; weights apply only in the scene
  compositor, not in `dust_gpu_render_objs`/`dust_gpu_render_bg_*`.

### DS-style 2D mosaic (BG/OBJ block sampling)

`dust_gpu_scene_desc.mosaic` (`dust_gpu_mosaic`) applies a DS-style block
mosaic to 2D BG and OBJ layers. The trailing struct field keeps existing
zero-initialized descriptors backward compatible (all zero = disabled), and
`dust_gpu_render_scene_ex3_ffi` / Blood `render_scene_ex3` expose it to flat
FFI callers via `Mosaic`.

```c
dust_gpu_scene_desc scene = { /* ... */ };
scene.mosaic = (dust_gpu_mosaic){ .bg_h = 4, .bg_v = 2,
                                  .obj_h = 8, .obj_v = 4 };
```

- **Sizes:** `bg_h/bg_v/obj_h/obj_v` are in pixels. `0` and `1` both disable
  that axis (zero-init is disabled); valid active sizes are `2..16`; any
  component `> 16` is rejected with `-6` (`invalid scene mosaic block size`).
  Horizontal and vertical sizes are independent, and BG vs OBJ sizes are
  independent.
- **Consistent screen-space formula:** for output pixel `(x,y)`, let
  `qx = x - x % h` and `qy = y - y % v` (axis disabled -> unquantized).
  The shader samples the layer as if the pixel were at `(qx,qy)`, then writes
  the result to `(x,y)`. BG tilemap applies this before scroll/map/tile
  lookup; affine BG applies it before the fixed-point transform including
  center subtraction and wrap/clamp; OBJ/affine OBJ apply it before sprite
  bounds, matrix transform, flips, and palette/tile lookup (screen-space block
  origins aligned to the framebuffer top-left). Blocks therefore align
  globally, not to each sprite's origin; a block whose origin falls outside
  the sprite/clip/map is transparent/discarded for that output pixel.
- **Layers/composition:** works for `BG_TILEMAP`, `BG_AFFINE`, normal OBJ and
  affine OBJ, in standalone layer passes and in all scene layer orders with
  priority behind/above BG, semi-transparency, and EVA/EVB `layer_blend`. The
  3D layer, master brightness, and standalone single-layer entry points are
  unchanged (no mosaic). BG blend reads the destination snapshot at the actual
  output pixel `(x,y)` while sampling the source at `(qx,qy)`.
- **Limits:** scene-level only (no per-BG-layer/per-OAM mosaic registers), no
  target post-process mosaic, no hardware mosaic counter emulation across
  scanlines, and no 3D mosaic. The shader uses integer modulo on u32 screen
  coordinates, so only nonnegative framebuffer coordinates are quantized.

### DS master brightness post-process (MASTER_BRIGHT / EVY)

`dust_gpu_apply_brightness` applies brightness to a packed RGBA8/BGRA8 frame
and `dust_gpu_scene_desc.brightness` applies the same pass to a completed
scene after all BG/3D/OBJ layers and edge marking. Both use one fullscreen
WGSL post-process with RGBA8/BGRA8 pipelines and exact 8-bit integer math.

- **Descriptor (`dust_gpu_brightness`):** `mode` is `0` NONE, `1` INCREASE,
  or `2` DECREASE; `evy` is `0..16`. Invalid mode/EVY return `-6`, a null
  descriptor returns `-2`. A zero-initialized scene descriptor means NONE.
- **Exact formula (8-bit RGB channels, alpha unchanged):**
  - NONE or `evy == 0`: `c' = c`
  - INCREASE: `c' = c + ((255 - c) * evy) / 16`
  - DECREASE: `c' = c - (c * evy) / 16`
  Integer division truncates toward zero. EVY 16 maps INCREASE to white and
  DECREASE to black; 0/255 stay saturated. GPU reads UNORM8 texels to 8-bit
  integers and writes `c'/255`, matching the C CPU reference byte-exact.
- **Coverage/pixel-diff gate:** identity NONE/EVY 0, EVY 1/8/16 increase and
  decrease, black/white/saturated colors, alpha preservation (0/1/127/128/254/
  255), in-place alias, 256x192 and 256x384, RGBA8 and BGRA8; scene brightness
  after full BG+3D+OBJ composition at both sizes/formats; and invalid
  mode/EVY/input rejection.
- **Limits:** uses the direct 8-bit integer equivalent rather than quantizing
  to DS 5-bit BGR555 channels, so it is not guaranteed bit-identical to
  hardware 5-bit rounding; it is a full-frame brightness pass only (no
  per-layer/per-sprite brightness). DS master brightness EVY is separate from
  the scene EVA/EVB layer blend weights implemented via
  `dust_gpu_scene_desc.layer_blend`. `dust_gpu_render_scene` applies scene
  brightness in C; the flat `_ffi` bridges do not carry a brightness argument,
  so Blood can call `apply_brightness` after rendering.

## Current blockers / limits

- **Still standalone, not linked into `desktop_ui`:** the Blood 0.0.25/0.0.26
  manifest rejects `include_dirs`/`lib_dirs`/`libs`/`ld_flags` paths outside the
  package (and in-package symlinks to the external wgpu-native prefix), so
  `package.blood` declares only FFI symbols (base and host-shim); the C library
  is built/linked separately via `build.sh` until wgpu-native headers/library
  are installed in an allowed system directory or vendored in-package. Blood
  wrappers are type/FFI-checked only, not natively linked or executed against
  the C library; `src/tests.blood` covers the pure source-slice guard.
- **Runtime wiring blocked upstream:** the host shim renders offscreen and reads
  pixels back on the CPU (`CopyTextureToBuffer` + `MapRead`). The official Blood
  `ui` 0.0.26 Linux host does not advertise `CAP_EXTERNAL_TEX`, stubs external
  texture uploads (`blood_ui_upload_external_pixels`), and its raw image upload
  recreates a texture per call. True zero-copy/zero-recreate present is blocked
  upstream: the `ui` Linux host needs external-texture/shared-device/
  reused-texture support and `desktop_gpu` needs a same-device API;
  `desktop_ui` remains a software UI upload. An optional interim CPU-roundtrip
  opt-in would add a second WGPU device/readback while still recreating UI
  textures, so it is not adopted.
- **Headless/offscreen only:** no `WGPUSurface`/window swapchain or presentation
  timing yet; window presentation will later plug into this context.
- Single mip level, unorm formats only (`RGBA8Unorm`/`BGRA8Unorm`); no sRGB,
  filtering modes, clearing/letterbox color control, clipping of out-of-target
  tiles, or full DS GPU command translation. Tile scaling handles nearest
  sampling but tests focus on 1:1 tile rects; the tile scene is an instancing/
  blending pattern spike, not the DS 2D rasterizer port.
- BG tilemap prototype is one opaque BG layer only: no BG0..BG3 priority/order,
  no windowing, no per-layer BG mosaic outside the scene mosaic option,
  no 256-color palette bank nuance in 8bpp (bank bits
  ignored), no per-scanline scroll or VRAM screen-base/char-base addressing
  (buffers are passed directly). An affine BG prototype exists separately via
  `dust_gpu_render_bg_affine` (fixed-point matrix, reference point, wrap/clamp
  map mode); it has no per-scanline matrix latching or DS screen-wrap
  emulation. It renders to arbitrary offscreen sizes but the primary gate
  target is 256x192; 256x384 is also covered. Both BG modes participate in
  `dust_gpu_render_scene` with 3D/OBJ through the simplified whole-layer order,
  not DS BG0..BG3 priority.
- OBJ prototype is one instanced sprite pass with opaque BGR555 palette
  colors, index-0 discard, per-sprite 2-level BG priority (`priority` 0 above
  / 1 behind; behind sprites show through BG color index 0), and fixed 50%
  semi-transparency (`semi_transparent` 0/1). Regular OBJ
  (`dust_gpu_render_objs` / `_bg_objs`) has no affine matrix;
  affine/double-size sprites are supported separately by
  `dust_gpu_render_objs_affine` / `_bg_objs_affine` with optional per-sprite
  clip boxes, exact integer 8.8 transform, flips composing with the matrix,
  priority/semi-transparency, and edge/offscreen clipping. Still no hardware
  OAM, no per-OBJ mosaic outside the scene mosaic option, no 1D mapping,
  no DS 4-level BG/OBJ priority, no per-sprite
  alpha beyond fixed 50% (scene-level EVA/EVB blending is available in
  `dust_gpu_render_scene` via `layer_blend`), and no DS screen-coordinate
  wrapping. Affine OBJ is available in `dust_gpu_render_scene` through
  `obj_affine = 1` (including the flat `dust_gpu_render_scene_ex_ffi` / Blood
  `render_scene_ex` bridge), with regular OBJ the default. Sprite width and
  height are bounded to 64x64 and must be multiples of 8 (double-size bounds up
  to 128x128). OBJ composites with BG and 3D in `dust_gpu_render_scene` using
  the simplified layer order plus the 2-level priority split; there is no
  general per-sprite priority among 3D/BG layers.
- 3D prototype is one draw call per render target (one pipeline variant
  selected by texture/blend flags; paletted and RGBA8/BGRA8 texture paths are
  separate pipelines). Paletted 3D supports only one index texture + one
  256-entry BGR555 palette/bank per draw, nearest sampling only, and index-0
  discard only (no per-texel alpha, no 3D paletted texture formats with
  per-draw format/repeat state, no mipmaps/filtering, no palette-mapped
  blending nuance beyond vertex alpha). No per-vertex texture selection atlas
  flag, no depth-equal/LEqual or stencil, and no DS fixed point vertex
  formats/matrix stack. Optional backface/frontface culling (none/back/front)
  exists on the standalone 3D/paletted cull entry points and scene 3D layer;
  standalone fog/edge entry points always draw both faces. Linear window-depth fog exists as
  separate `_fog` entry points and on the scene 3D layer
  (solid/textured/paletted); there is no DS fog table/offset/density
  registers. Edge marking exists as separate `_edge` entry points and on the
  scene 3D layer (solid/textured/paletted) with a fullscreen color/ID/depth
  post-process; scene fog+edge combines via extra shader pipelines, standalone
  `_edge` does not take fog, and there is no DS edge-color register/stencil
  nuance. 3D composites with BG/OBJ in `dust_gpu_render_scene` through fixed
  whole-layer order (BG_3D_OBJ, 3D_BG_OBJ, BG_OBJ_3D) and now supports the
  paletted 3D path in scenes; fixed whole-layer ordering and no per-polygon
  DS priority remain.
- Requires a working wgpu-native backend at runtime (Vulkan/OpenGL; local
  verification used the system Vulkan/lavapipe stack).
