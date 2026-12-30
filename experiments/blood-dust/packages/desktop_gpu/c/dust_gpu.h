#ifndef DUST_GPU_H
#define DUST_GPU_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef uint64_t dust_gpu_handle;

// Hard limits for pixel image dimensions and buffers accepted by the API
// (host shim enforces the same bounds). Oversized inputs are rejected with a
// negative error instead of overflowing size arithmetic.
#define DUST_GPU_MAX_IMAGE_DIM 8192u
#define DUST_GPU_MAX_IMAGE_BYTES (128ull * 1024ull * 1024ull)

typedef enum dust_gpu_pixel_format {
    DUST_GPU_PIXEL_RGBA8 = 0,
    DUST_GPU_PIXEL_BGRA8 = 1
} dust_gpu_pixel_format;

// Clockwise rotations for framebuffer presentation.
typedef enum dust_gpu_rotation {
    DUST_GPU_ROTATION_0 = 0,
    DUST_GPU_ROTATION_90 = 1,
    DUST_GPU_ROTATION_180 = 2,
    DUST_GPU_ROTATION_270 = 3
} dust_gpu_rotation;

typedef enum dust_gpu_tile_bpp {
    DUST_GPU_TILE_BPP_4 = 4,
    DUST_GPU_TILE_BPP_8 = 8
} dust_gpu_tile_bpp;

// Out-of-map sampling for affine backgrounds: wrap modulo the map pixel size
// (map_width*8, map_height*8) or clamp source coordinates to the map edges.
typedef enum dust_gpu_affine_map_mode {
    DUST_GPU_AFFINE_WRAP = 0,
    DUST_GPU_AFFINE_CLAMP = 1
} dust_gpu_affine_map_mode;

// Out-of-range texture coordinate addressing for 3D paletted textures:
// wrap repeats modulo the texture size (negative-safe); clamp clamps to the
// edge texel. Sampling is always nearest.
typedef enum dust_gpu_3d_tex_wrap {
    DUST_GPU_3D_TEX_CLAMP = 0,
    DUST_GPU_3D_TEX_WRAP = 1
} dust_gpu_3d_tex_wrap;

// 3D triangle face culling (pipeline primitive cullMode with frontFace CCW).
// Winding is evaluated in clip space with x right / y up (after perspective
// divide): positive signed area is CCW and front-facing; in top-left
// framebuffer space (y down) that is negative signed area.
// DUST_GPU_CULL_NONE draws both faces (default, backward compatible),
// DUST_GPU_CULL_BACK culls back-facing (CW clip-space) triangles and keeps
// front-facing (CCW) ones, DUST_GPU_CULL_FRONT culls front-facing (CCW)
// triangles and keeps back-facing (CW) ones.
// Any value outside 0..2 is rejected with -6.
typedef enum dust_gpu_cull_mode {
    DUST_GPU_CULL_NONE = 0,
    DUST_GPU_CULL_BACK = 1,
    DUST_GPU_CULL_FRONT = 2
} dust_gpu_cull_mode;

// Destination and source rectangles are in pixels, top-left origin. Source
// coordinates are texel coordinates in the tile atlas; w/h are destination
// sizes (they may differ from sw/sh for nearest-filtered scaling).
typedef struct dust_gpu_tile {
    int32_t x;
    int32_t y;
    uint32_t w;
    uint32_t h;
    uint32_t sx;
    uint32_t sy;
    uint32_t sw;
    uint32_t sh;
} dust_gpu_tile;

// 3D geometry vertex: clip-space position (WebGPU depth z/w in [0,1], clip
// w > 0), RGBA color in [0,1], and normalized texture coordinates. The host
// supplies positions already transformed by any CPU MVP/projection matrix.
typedef struct dust_gpu_vertex_3d {
    float x;
    float y;
    float z;
    float w;
    float r;
    float g;
    float b;
    float a;
    float u;
    float v;
} dust_gpu_vertex_3d;

// DS-style OAM sprite entry. x/y are signed top-left screen coordinates; the
// sprite is clipped to the destination target and entries fully offscreen are
// skipped (no 256x192 coordinate wrap). w/h are explicit sprite dimensions in
// pixels, multiples of 8 in the range 8..64; tile is the top-left 8x8 tile and
// tiles are laid out row-major (tile + ty * (w/8) + tx).
// flags: bit 0 hflip, bit 1 vflip, bits 8..11 palette bank (4bpp only).
// Affine sprites (dust_gpu_render_objs_affine) additionally use bit 2
// (affine enable) and bit 3 (double-size bounds); all other bits must be 0.
#define DUST_GPU_OAM_HFLIP 0x1u
#define DUST_GPU_OAM_VFLIP 0x2u
#define DUST_GPU_OAM_AFFINE 0x4u
#define DUST_GPU_OAM_DOUBLE_SIZE 0x8u
#define DUST_GPU_OAM_BANK_SHIFT 8u
#define DUST_GPU_OAM_BANK_MASK 0x0F00u
#define DUST_GPU_OAM_FLAGS_VALID 0x0F03u
#define DUST_GPU_OAM_FLAGS_AFFINE_VALID 0x0F0Fu

typedef struct dust_gpu_oam_entry {
    int16_t x;
    int16_t y;
    uint32_t tile;
    uint32_t w;
    uint32_t h;
    uint32_t flags;
    // Affine matrix pa..pd (signed 8.8 fixed point, 256 = 1 pixel) used when
    // flags has DUST_GPU_OAM_AFFINE. Ignored (identity) otherwise.
    int32_t pa;
    int32_t pb;
    int32_t pc;
    int32_t pd;
    // Optional per-sprite clip rectangle (inclusive top-left, width/height).
    // clip_w == 0 or clip_h == 0 disables clipping; otherwise clipped to it.
    int32_t clip_x;
    int32_t clip_y;
    uint32_t clip_w;
    uint32_t clip_h;
    // BG-relative priority: 0 = above BG (default), 1 = behind BG. Sprites
    // with priority 1 draw before the BG layer (and show through transparent
    // BG color index 0 pixels); priority 0 sprites draw above BG. Array order
    // is preserved within each priority group.
    uint32_t priority;
    // Semi-transparency mode: 0 = opaque (default), 1 = semi-transparent.
    // Opaque sprite pixels blend 50% over the current destination using
    // SrcAlpha/OneMinusSrcAlpha (alpha 0.5). Color index 0 stays transparent.
    uint32_t semi_transparent;
} dust_gpu_oam_entry;

// Creates a headless wgpu-native device/queue/pipeline context. Returns 0 on failure.
dust_gpu_handle dust_gpu_create(void);

// Releases all GPU resources and the context. Safe on 0.
void dust_gpu_destroy(dust_gpu_handle gpu);

// Renders a full-screen textured quad from an RGBA8/BGRA8 source buffer into an
// offscreen RGBA8/BGRA8 render target and copies the result into dst_pixels.
// src_len/dst_len are byte lengths (provided automatically by Blood slices).
// Returns 0 on success, negative on failure; see dust_gpu_last_error.
int dust_gpu_render_fullscreen_quad(
    dust_gpu_handle gpu,
    const uint8_t *src_pixels,
    size_t src_len,
    uint32_t src_width,
    uint32_t src_height,
    dust_gpu_pixel_format src_format,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    dust_gpu_pixel_format dst_format
);

// Presents a DS-style framebuffer (e.g. 256x384 or two 256x192 screens packed
// vertically) into an offscreen render target using integer scale, centered
// letterboxing with opaque black bars, nearest filtering, and clockwise
// rotation (90/270 swap content width/height). Scale must be >= 1 and the
// scaled rotated content must fit in dst_width x dst_height.
// Returns 0 on success, negative on failure; see dust_gpu_last_error.
int dust_gpu_present_framebuffer(
    dust_gpu_handle gpu,
    const uint8_t *src_pixels,
    size_t src_len,
    uint32_t src_width,
    uint32_t src_height,
    dust_gpu_pixel_format src_format,
    uint32_t rotation,
    uint32_t scale,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    dust_gpu_pixel_format dst_format
);

// Renders a DS-style 2D background tilemap into an offscreen target.
// - tile_data: packed 4bpp (32 bytes/tile, low nibble left pixel) or 8bpp
//   (64 bytes/tile, one byte per pixel) 8x8 tiles; tile_data_len is bytes.
// - palette: 256 BGR555 entries (entry count palette_len must be 256).
// - map: map_width * map_height u16 tilemap entries (entry count map_len).
//   Entry bits: 0..9 tile index (0..1023), 10 hflip, 11 vflip, 12..15 palette bank.
// - bpp: DUST_GPU_TILE_BPP_4 or DUST_GPU_TILE_BPP_8 (8bpp ignores palette bank).
// - scroll_x/scroll_y wrap modulo the map pixel size (map_width*8, map_height*8).
// - Color index 0 is transparent and shows backdrop_bgr555 (opaque).
// Returns 0 on success, negative on failure; see dust_gpu_last_error.
int dust_gpu_render_bg_tilemap(
    dust_gpu_handle gpu,
    const uint8_t *tile_data,
    size_t tile_data_len,
    uint32_t bpp,
    const uint16_t *palette,
    size_t palette_len,
    const uint16_t *map,
    size_t map_len,
    uint32_t map_width,
    uint32_t map_height,
    uint32_t scroll_x,
    uint32_t scroll_y,
    uint16_t backdrop_bgr555,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    dust_gpu_pixel_format dst_format
);

// Renders a DS-style affine background tilemap into an offscreen target.
// Inputs (tile data 4bpp/8bpp, 256-entry BGR555 palette, u16 tilemap entries
// with tile index/flips/bank, color index 0 shows opaque backdrop) have the
// same semantics/validation as dust_gpu_render_bg_tilemap.
// Affine transform (DS 8.8 signed fixed point, 256 = 1.0 pixel):
//   center cx = dst_width/2, cy = dst_height/2 (integer)
//   sx_fixed = pa*(x-cx) + pb*(y-cy) + ref_x
//   sy_fixed = pc*(x-cx) + pd*(y-cy) + ref_y
//   source pixel = floor(sx_fixed/256), floor(sy_fixed/256) (arithmetic)
// For identity with scroll (sx,sy): pa=pd=256, pb=pc=0,
// ref_x=(cx+scroll_x)*256, ref_y=(cy+scroll_y)*256.
// map_mode selects wrap (mod map_width*8 / map_height*8, negative-safe) or
// clamp (source coordinates clamped to the map edges). All GPU math is integer
// fixed point; 32-bit overflow is not checked (keep products in i32 range).
// Returns 0 on success, negative on failure; see dust_gpu_last_error.
int dust_gpu_render_bg_affine(
    dust_gpu_handle gpu,
    const uint8_t *tile_data,
    size_t tile_data_len,
    uint32_t bpp,
    const uint16_t *palette,
    size_t palette_len,
    const uint16_t *map,
    size_t map_len,
    uint32_t map_width,
    uint32_t map_height,
    int32_t pa,
    int32_t pb,
    int32_t pc,
    int32_t pd,
    int32_t ref_x,
    int32_t ref_y,
    uint32_t map_mode,
    uint16_t backdrop_bgr555,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    dust_gpu_pixel_format dst_format
);

// Renders DS-style OBJ sprites over an opaque decoded backdrop_bgr555.
// - tile_data: packed 4bpp or 8bpp 8x8 tile data (same layout as BG tilemap).
// - palette: 256 BGR555 entries (palette_len must be 256).
// - oam: array of dust_gpu_oam_entry drawn in array order (later opaque pixels
//   overwrite earlier ones); entries with color index 0 are transparent.
//   Color index 0 is never drawn; palette slot 0 is unused.
// - Per-sprite priority: 0 draws above BG (default), 1 draws before BG (no BG
//   in this entry point, so priority groups order behind-first then above).
//   Array order is preserved within each priority group. semi_transparent 1
//   blends opaque sprite pixels 50% over the current destination (alpha 0.5).
//   No affine/mosaic/wrap yet.
// Returns 0 on success, negative on failure; see dust_gpu_last_error.
int dust_gpu_render_objs(
    dust_gpu_handle gpu,
    const uint8_t *tile_data,
    size_t tile_data_len,
    uint32_t bpp,
    const uint16_t *palette,
    size_t palette_len,
    const dust_gpu_oam_entry *oam,
    size_t oam_count,
    uint16_t backdrop_bgr555,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    dust_gpu_pixel_format dst_format
);

// Renders a DS-style BG tilemap then composites OBJ sprites on top in the same
// target/pass. BG inputs have the same semantics/validation as
// dust_gpu_render_bg_tilemap; OBJ inputs have the same semantics/validation as
// dust_gpu_render_objs. Priority-1 (behind-BG) sprites draw first, then the BG
// layer (transparent where its color index is 0), then priority-0 (above-BG)
// sprites; array order is preserved within each priority group. Semi-
// transparent sprites blend 50% over the current destination.
// Returns 0 on success, negative on failure; see dust_gpu_last_error.
int dust_gpu_render_bg_objs(
    dust_gpu_handle gpu,
    const uint8_t *bg_tile_data,
    size_t bg_tile_data_len,
    uint32_t bg_bpp,
    const uint16_t *bg_palette,
    size_t bg_palette_len,
    const uint16_t *map,
    size_t map_len,
    uint32_t map_width,
    uint32_t map_height,
    uint32_t scroll_x,
    uint32_t scroll_y,
    const uint8_t *obj_tile_data,
    size_t obj_tile_data_len,
    uint32_t obj_bpp,
    const uint16_t *obj_palette,
    size_t obj_palette_len,
    const dust_gpu_oam_entry *oam,
    size_t oam_count,
    uint16_t backdrop_bgr555,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    dust_gpu_pixel_format dst_format
);

// Renders DS-style OBJ sprites including affine (rotation/scaling) sprites
// over an opaque decoded backdrop_bgr555.
// Inputs/validation match dust_gpu_render_objs, with the extended OAM entry:
// - flags may include DUST_GPU_OAM_AFFINE and DUST_GPU_OAM_DOUBLE_SIZE
//   (double-size requires affine). Entries without AFFINE use identity.
// - screen bounds for an entry are x..x+bound_w, y..y+bound_h where
//   bound_w = 2*w (double-size) or w (normal), likewise height; bounds are
//   clipped to the target and optional clip box (clip_w && clip_h != 0).
// - For output pixel (px,py), with screen box center
//   (cx,cy) = (x + bound_w/2, y + bound_h/2) and texture center
//   (w/2,h/2), the sampled source local coords are (8.8 signed fixed point):
//     lx_f = pa*(px-cx) + pb*(py-cy) + (w/2)*256
//     ly_f = pc*(px-cx) + pd*(py-cy) + (h/2)*256
//     lx = floor(lx_f/256), ly = floor(ly_f/256) (arithmetic floor)
//   Pixels with lx/ly outside [0,w)x[0,h) are discarded. hflip/vflip flags
//   then mirror the in-bounds local coordinate (lx = w-1-lx etc).
// - An affine entry with a singular matrix (pa*pd - pb*pc == 0) is rejected.
// - Entry order/overlap, 4bpp/8bpp tile packing, palette banks, index-0
//   transparency, priority and semi-transparency and offscreen skipping match
//   dust_gpu_render_objs.
// Renders an opaque backdrop then sprites (behind-priority group first, then
// above-priority group; array order preserved within each group).
// Returns 0 on success, negative on failure; see dust_gpu_last_error.
int dust_gpu_render_objs_affine(
    dust_gpu_handle gpu,
    const uint8_t *tile_data,
    size_t tile_data_len,
    uint32_t bpp,
    const uint16_t *palette,
    size_t palette_len,
    const dust_gpu_oam_entry *oam,
    size_t oam_count,
    uint16_t backdrop_bgr555,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    dust_gpu_pixel_format dst_format
);

// Renders a DS-style BG tilemap then composites OBJ sprites (including affine
// and double-size entries) on top in the same target/pass. BG inputs and OBJ
// inputs/validation match dust_gpu_render_bg_objs and
// dust_gpu_render_objs_affine respectively. Behind-BG sprites draw before the
// BG layer, above-BG sprites after; semi-transparent sprites blend 50%.
// Returns 0 on success, negative on failure; see dust_gpu_last_error.
int dust_gpu_render_bg_objs_affine(
    dust_gpu_handle gpu,
    const uint8_t *bg_tile_data,
    size_t bg_tile_data_len,
    uint32_t bg_bpp,
    const uint16_t *bg_palette,
    size_t bg_palette_len,
    const uint16_t *map,
    size_t map_len,
    uint32_t map_width,
    uint32_t map_height,
    uint32_t scroll_x,
    uint32_t scroll_y,
    const uint8_t *obj_tile_data,
    size_t obj_tile_data_len,
    uint32_t obj_bpp,
    const uint16_t *obj_palette,
    size_t obj_palette_len,
    const dust_gpu_oam_entry *oam,
    size_t oam_count,
    uint16_t backdrop_bgr555,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    dust_gpu_pixel_format dst_format
);

// Renders an ordered list of textured tiles from an RGBA8/BGRA8 atlas over a
// clear color (packed 0xRRGGBBAA) into an offscreen target with source-alpha
// blending (non-premultiplied) and nearest filtering. Tiles are drawn in array
// order; dest/source rects must lie inside the target/atlas.
// Returns 0 on success, negative on failure; see dust_gpu_last_error.
int dust_gpu_render_tiles(
    dust_gpu_handle gpu,
    const uint8_t *tile_pixels,
    size_t tile_len,
    uint32_t tile_width,
    uint32_t tile_height,
    dust_gpu_pixel_format tile_format,
    const dust_gpu_tile *tiles,
    size_t tile_count,
    uint32_t clear_rgba,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    dust_gpu_pixel_format dst_format
);

// Renders a 3D triangle list (vertex_count must be a multiple of 3) into an
// offscreen RGBA8/BGRA8 target with a cleared Depth32Float depth buffer (1.0,
// Less comparison, depth writes on). Vertices are clip-space; WebGPU performs
// perspective divide and the top-left viewport mapping to dst_width x
// dst_height. Fragment color is vertex color (solid, when texture_width==0 and
// texture_height==0) or vertex color * nearest-sampled texel (when a texture is
// supplied; tex_len bytes RGBA8/BGRA8). blend 0 writes the fragment color
// directly; blend 1 blends SrcAlpha/OneMinusSrcAlpha (alpha:
// One/OneMinusSrcAlpha). Vertices draw in array order. Culling is disabled
// (both faces draw); use dust_gpu_render_3d_cull for face culling.
// Returns 0 on success, negative on failure; see dust_gpu_last_error.
int dust_gpu_render_3d(
    dust_gpu_handle gpu,
    const dust_gpu_vertex_3d *vertices,
    size_t vertex_count,
    const uint8_t *texture_pixels,
    size_t texture_len,
    uint32_t texture_width,
    uint32_t texture_height,
    dust_gpu_pixel_format texture_format,
    uint32_t blend,
    uint32_t clear_rgba,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    dust_gpu_pixel_format dst_format
);

// Same as dust_gpu_render_3d with optional face culling selected by
// cull_mode (dust_gpu_cull_mode; see winding convention above). Invalid
// cull_mode (outside NONE/BACK/FRONT) returns -6.
int dust_gpu_render_3d_cull(
    dust_gpu_handle gpu,
    const dust_gpu_vertex_3d *vertices,
    size_t vertex_count,
    const uint8_t *texture_pixels,
    size_t texture_len,
    uint32_t texture_width,
    uint32_t texture_height,
    dust_gpu_pixel_format texture_format,
    uint32_t blend,
    uint32_t clear_rgba,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    dust_gpu_pixel_format dst_format,
    uint32_t cull_mode
);

// Renders a 3D triangle list with a DS-style paletted texture (4bpp or 8bpp
// color indices + 256-entry BGR555 palette). Vertices/transform, depth test,
// blend modes, clear color and destination formats are the same as
// dust_gpu_render_3d. Texture sampling is nearest:
//   - 4bpp: rows packed low nibble = left pixel, row stride ceil(width/2)
//     bytes (odd width high nibble of last byte ignored); palette index is
//     palette_bank*16 + color_index (palette_bank in 0..15).
//   - 8bpp: one byte per texel, palette_bank is ignored; palette index is
//     color_index.
// Texel coordinates are floor(uv * size), addressed with tex_wrap
// (DUST_GPU_3D_TEX_CLAMP or DUST_GPU_3D_TEX_WRAP; wrap is negative-safe).
// Color index 0 is transparent: the fragment is discarded (no color or depth
// write) so the clear color or an earlier opaque draw shows through. Other
// indices output vertex_color * decoded BGR555 palette color with alpha =
// vertex alpha (palette alpha is opaque). Palette entries use 5-bit expansion
// (v<<3)|(v>>2). blend 0 writes fragment RGBA directly; blend 1 uses
// SrcAlpha/OneMinusSrcAlpha (alpha One/OneMinusSrcAlpha).
// Returns 0 on success, negative on failure; see dust_gpu_last_error.
int dust_gpu_render_3d_paletted(
    dust_gpu_handle gpu,
    const dust_gpu_vertex_3d *vertices,
    size_t vertex_count,
    const uint8_t *texture_data,
    size_t texture_len,
    uint32_t texture_width,
    uint32_t texture_height,
    uint32_t bpp,
    const uint16_t *palette,
    size_t palette_len,
    uint32_t palette_bank,
    uint32_t tex_wrap,
    uint32_t blend,
    uint32_t clear_rgba,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    dust_gpu_pixel_format dst_format
);

// Same as dust_gpu_render_3d_paletted with optional face culling selected by
// cull_mode (dust_gpu_cull_mode). Invalid cull_mode returns -6.
int dust_gpu_render_3d_paletted_cull(
    dust_gpu_handle gpu,
    const dust_gpu_vertex_3d *vertices,
    size_t vertex_count,
    const uint8_t *texture_data,
    size_t texture_len,
    uint32_t texture_width,
    uint32_t texture_height,
    uint32_t bpp,
    const uint16_t *palette,
    size_t palette_len,
    uint32_t palette_bank,
    uint32_t tex_wrap,
    uint32_t blend,
    uint32_t clear_rgba,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    dust_gpu_pixel_format dst_format,
    uint32_t cull_mode
);

// DS-style linear depth fog applied in the 3D fragment shader before blending.
// Color is decoded from BGR555 like palettes: components expand via
// (v << 3) | (v >> 2); bits above bit 14 are ignored.
// Formula, with window depth z = clip_z / clip_w (interpolated in [0,1]):
//   t = clamp((z - near_depth) / (far_depth - near_depth), 0, 1) * alpha
//   out.rgb = mix(fragment.rgb, fog_rgb, t)
//   out.a   = fragment.a
// Applied after texture/palette modulation and index-0 discard, before the
// blend stage (so blend uses the fogged RGB and original alpha). Ignored when
// alpha == 0. Validation: alpha finite in [0,1], near_depth/far_depth finite
// with far_depth > near_depth.
typedef struct dust_gpu_fog {
    uint32_t color_bgr555;
    float alpha;
    float near_depth;
    float far_depth;
} dust_gpu_fog;

// Same as dust_gpu_render_3d with linear depth fog (fog must be non-null).
int dust_gpu_render_3d_fog(
    dust_gpu_handle gpu,
    const dust_gpu_vertex_3d *vertices,
    size_t vertex_count,
    const uint8_t *texture_pixels,
    size_t texture_len,
    uint32_t texture_width,
    uint32_t texture_height,
    dust_gpu_pixel_format texture_format,
    uint32_t blend,
    uint32_t clear_rgba,
    const dust_gpu_fog *fog,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    dust_gpu_pixel_format dst_format
);

// Same as dust_gpu_render_3d_paletted with linear depth fog applied after
// index-0 discard / palette color modulation (fog must be non-null).
int dust_gpu_render_3d_paletted_fog(
    dust_gpu_handle gpu,
    const dust_gpu_vertex_3d *vertices,
    size_t vertex_count,
    const uint8_t *texture_data,
    size_t texture_len,
    uint32_t texture_width,
    uint32_t texture_height,
    uint32_t bpp,
    const uint16_t *palette,
    size_t palette_len,
    uint32_t palette_bank,
    uint32_t tex_wrap,
    uint32_t blend,
    uint32_t clear_rgba,
    const dust_gpu_fog *fog,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    dust_gpu_pixel_format dst_format
);

// DS-style 3D edge marking descriptor.
// color_rgb8: edge color 0xRRGGBB (bits above 23 ignored).
// alpha: edge opacity/coverage scale in [0,1] (0 disables visible edges).
// depth_threshold: finite, non-negative window-depth difference threshold;
//   equal-ID neighbors mark when |depth_a - depth_b| > depth_threshold.
// enabled: 0 renders plain 3D output, 1 runs the edge post-process.
// Edge marking writes a R32Uint polygon-ID attachment (0 = empty/background)
// and a R32Float window-depth attachment during the 3D pass, then a fullscreen
// post-process marks pixels whose in-bounds 4-neighbors are empty/background,
// have a different polygon ID, or exceed depth_threshold (displayed polygon
// only; background pixels are never marked). coverage = differing_neighbors/4;
// effective alpha = clamp(edge.alpha * coverage, 0, 1);
// out.rgb = mix(base.rgb, edge.rgb, eff); out.a = base.a + eff*(1-base.a).
// Polygon IDs are per-triangle (vertex_count/3 entries), nonzero; same-ID
// neighbors only mark on depth discontinuity.
typedef struct dust_gpu_edge {
    uint32_t color_rgb8;
    float alpha;
    float depth_threshold;
    uint32_t enabled;
} dust_gpu_edge;

// Same as dust_gpu_render_3d (solid/textured triangles) plus DS-style edge
// marking. polygon_ids holds one nonzero ID per triangle (count must equal
// vertex_count/3; may be NULL only when vertex_count == 0). edge must be
// non-null. Invalid edge/ID inputs return -6 (null edge returns -2).
int dust_gpu_render_3d_edge(
    dust_gpu_handle gpu,
    const dust_gpu_vertex_3d *vertices,
    size_t vertex_count,
    const uint32_t *polygon_ids,
    size_t polygon_id_count,
    const uint8_t *texture_pixels,
    size_t texture_len,
    uint32_t texture_width,
    uint32_t texture_height,
    dust_gpu_pixel_format texture_format,
    uint32_t blend,
    uint32_t clear_rgba,
    const dust_gpu_edge *edge,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    dust_gpu_pixel_format dst_format
);

// Same as dust_gpu_render_3d_paletted (4bpp/8bpp paletted textures) plus
// DS-style edge marking with the same ID/edge semantics.
int dust_gpu_render_3d_paletted_edge(
    dust_gpu_handle gpu,
    const dust_gpu_vertex_3d *vertices,
    size_t vertex_count,
    const uint32_t *polygon_ids,
    size_t polygon_id_count,
    const uint8_t *texture_data,
    size_t texture_len,
    uint32_t texture_width,
    uint32_t texture_height,
    uint32_t bpp,
    const uint16_t *palette,
    size_t palette_len,
    uint32_t palette_bank,
    uint32_t tex_wrap,
    uint32_t blend,
    uint32_t clear_rgba,
    const dust_gpu_edge *edge,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    dust_gpu_pixel_format dst_format
);

// DS MASTER_BRIGHT post-process mode. NONE leaves pixels unchanged; INCREASE
// brightens RGB toward white; DECREASE darkens RGB toward black. EVY is 0..16
// and is applied only to RGB channels (alpha is preserved).
typedef enum dust_gpu_brightness_mode {
    DUST_GPU_BRIGHTNESS_NONE = 0,
    DUST_GPU_BRIGHTNESS_INCREASE = 1,
    DUST_GPU_BRIGHTNESS_DECREASE = 2
} dust_gpu_brightness_mode;

// Direct 8-bit integer formula (matching the WGSL shader and CPU reference):
//   INCREASE: c' = c + ((255 - c) * evy) / 16
//   DECREASE: c' = c - (c * evy) / 16
// with integer division (floor) and evy in 0..16. Mode NONE (or evy 0)
// leaves RGB unchanged. Alpha is always copied unchanged.
typedef struct dust_gpu_brightness {
    uint32_t mode;
    uint32_t evy;
} dust_gpu_brightness;

// Applies the master brightness post-process to a tightly packed RGBA8/BGRA8
// frame (width x height). src_pixels and dst_pixels may alias. Returns 0 on
// success, negative on failure; see dust_gpu_last_error. Invalid mode/EVY
// returns -6, null brightness returns -2.
int dust_gpu_apply_brightness(
    dust_gpu_handle gpu,
    const uint8_t *src_pixels,
    size_t src_len,
    uint32_t width,
    uint32_t height,
    dust_gpu_pixel_format format,
    const dust_gpu_brightness *brightness,
    uint8_t *dst_pixels,
    size_t dst_len
);

// DS-style EVA/EVB blend weights between 2D layers in scene compositing.
// Zero-initializes to disabled (legacy fixed-function alpha blending).
// When enabled, 2D BG/OBJ pixels blend over the current destination (backdrop,
// BG, or 3D) with exact integer 8-bit math (floor division):
//   out.rgb = min((src.rgb * eva + dst.rgb * evb) / 16, 255)
//   out.a   = 255 (opaque output; destination alpha is not blended)
// eva is the source/top weight and evb the destination/bottom weight, each
// 0..16 (values above 16 are rejected, not clamped); the weights do not have
// to sum to 16. src is the decoded 8-bit palette color, dst the current 8-bit
// destination pixel. Minimal BLDMOD subset with no target selection:
// - OBJ pixels blend with EVA/EVB; color index 0 stays transparent/discarded.
// - BG palette pixels blend with EVA/EVB; BG color index 0 keeps legacy
//   behavior (discard when behind-priority sprites exist, otherwise write
//   opaque backdrop unblended).
// - Semi-transparent OBJ: with force_alpha_blend=0 EVA/EVB overrides the 50%
//   alpha and outputs opaque; with force_alpha_blend=1 semi-transparent OBJ
//   pixels keep legacy 50% source-alpha blending while opaque OBJ pixels
//   still use EVA/EVB.
// - 3D layer blending and standalone single-layer entry points are unchanged.
// Fields: enabled 0/1, eva/evb 0..16, force_alpha_blend 0/1; invalid values
// return -6.
typedef struct dust_gpu_blend {
    uint32_t enabled;
    uint32_t eva;
    uint32_t evb;
    uint32_t force_alpha_blend;
} dust_gpu_blend;

// DS-style 2D mosaic block sizes for BG and OBJ layers (1..16 pixels; 0 or 1
// disables the axis, values > 16 are rejected). Output pixel (x,y) samples the
// layer at block origin (x - x % h, y - y % v) in screen space. BG tilemap
// quantizes the screen coordinate before scroll/tile lookup; affine BG
// quantizes it before the transform; OBJ/affine OBJ quantize the screen
// coordinate before sprite bounds/transform sampling (block-aligned to the
// framebuffer origin). Odd/partial blocks clip to the layer/sprite/target.
typedef struct dust_gpu_mosaic {
    uint32_t bg_h;
    uint32_t bg_v;
    uint32_t obj_h;
    uint32_t obj_v;
} dust_gpu_mosaic;

// Simplified multi-layer scene composition order. DS priority registers are
// not modelled; the order is fixed by this enum:
//   BG_3D_OBJ: BG, then 3D, then OBJ
//   3D_BG_OBJ: 3D, then BG, then OBJ (opaque BG covers the 3D layer)
//   BG_OBJ_3D: BG, then OBJ, then 3D (3D drawn over both 2D layers)
typedef enum dust_gpu_scene_order {
    DUST_GPU_SCENE_BG_3D_OBJ = 0,
    DUST_GPU_SCENE_3D_BG_OBJ = 1,
    DUST_GPU_SCENE_BG_OBJ_3D = 2
} dust_gpu_scene_order;

typedef enum dust_gpu_scene_bg_mode {
    DUST_GPU_SCENE_BG_NONE = 0,
    DUST_GPU_SCENE_BG_TILEMAP = 1,
    DUST_GPU_SCENE_BG_AFFINE = 2
} dust_gpu_scene_bg_mode;

// Multi-layer offscreen scene description. Layers are enabled as follows:
// - BG layer: bg_mode != DUST_GPU_SCENE_BG_NONE; tilemap/affine inputs share
//   the same validation as dust_gpu_render_bg_tilemap / _bg_affine. Tilemap
//   uses scroll_x/scroll_y; affine uses pa..map_mode.
// - 3D layer: vertex_count > 0 (see dust_gpu_render_3d for solid/textured
//   triangle semantics and blend 0/1, or dust_gpu_render_3d_paletted when
//   texture_paletted != 0). Optional fog (fog != NULL) applies linear depth
//   fog in the 3D fragment shader. Optional edge (edge != NULL) enables the
//   edge-marking post-process for the 3D layer, requiring polygon_ids (one
//   nonzero ID per triangle) as in dust_gpu_render_3d_edge; fog and edge may
//   be combined. 3D options are ignored when vertex_count == 0.
// - OBJ layer: oam_count > 0; inputs share dust_gpu_render_objs validation, or
//   dust_gpu_render_objs_affine validation when obj_affine != 0 (mixed normal
//   and affine/double-size entries with matrix/clip fields). Per-sprite
//   priority/semi_transparent fields work in both modes. When a BG layer is
//   present, priority-1 sprites draw immediately before the BG pass (which
//   becomes transparent on color index 0) and priority-0 sprites draw at the
//   OBJ stage; without BG, behind-priority sprites draw first at the OBJ stage.
// All layers draw into one offscreen target initialized to opaque decoded
// backdrop_bgr555 (also the BG/OBJ transparent backdrop). 2D layers are
// not depth-tested and opaque 2D pixels overwrite 3D; 3D has its own
// Depth32Float buffer cleared to 1.0 for the 3D pass only, so depth never
// interacts with 2D layers. Subsequent passes use LoadOp_Load to preserve the color target.
// Supports any target format/dimensions accepted by the single-layer calls,
// including 256x192 and 256x384. Returns 0 on success, negative on failure;
// see dust_gpu_last_error.
typedef struct dust_gpu_scene_desc {
    dust_gpu_scene_order layer_order;
    dust_gpu_scene_bg_mode bg_mode;

    // BG layer (tilemap or affine).
    const uint8_t *bg_tile_data;
    size_t bg_tile_data_len;
    uint32_t bg_bpp;
    const uint16_t *bg_palette;
    size_t bg_palette_len;
    const uint16_t *bg_map;
    size_t bg_map_len;
    uint32_t map_width;
    uint32_t map_height;
    uint32_t scroll_x;
    uint32_t scroll_y;
    int32_t pa;
    int32_t pb;
    int32_t pc;
    int32_t pd;
    int32_t ref_x;
    int32_t ref_y;
    uint32_t map_mode;

    // 3D layer (dust_gpu_render_3d / _paletted semantics).
    const dust_gpu_vertex_3d *vertices;
    size_t vertex_count;
    const uint8_t *texture_pixels;
    size_t texture_len;
    uint32_t texture_width;
    uint32_t texture_height;
    dust_gpu_pixel_format texture_format;
    uint32_t blend;

    // Optional paletted 3D (texture_paletted != 0): texture_pixels/len and
    // texture_width/height hold the 4bpp/8bpp index data; texture_bpp is
    // 4 or 8, palette has 256 BGR555 entries, palette_bank 0..15 (4bpp only),
    // tex_wrap selects CLAMP/WRAP. texture_format is ignored.
    uint32_t texture_paletted;
    uint32_t texture_bpp;
    const uint16_t *palette;
    size_t palette_len;
    uint32_t palette_bank;
    uint32_t tex_wrap;

    // Optional 3D layer fog (NULL disables).
    const dust_gpu_fog *fog;

    // Optional 3D layer edge marking (NULL disables; requires polygon_ids).
    const dust_gpu_edge *edge;
    const uint32_t *polygon_ids;
    size_t polygon_id_count;

    // OBJ layer (dust_gpu_render_objs semantics; affine when obj_affine != 0).
    const uint8_t *obj_tile_data;
    size_t obj_tile_data_len;
    uint32_t obj_bpp;
    const uint16_t *obj_palette;
    size_t obj_palette_len;
    const dust_gpu_oam_entry *oam;
    size_t oam_count;

    // Opaque decoded BGR555 color used for the initial clear and 2D backdrop.
    uint16_t backdrop_bgr555;

    // 0: non-affine OBJ validation/pipeline (default), 1: affine OBJ.
    uint32_t obj_affine;

    // Optional master brightness post-process applied to the completed scene
    // (after all layers/edge marking). Zero-initializes to NONE/evy 0.
    dust_gpu_brightness brightness;

    // Optional DS-style EVA/EVB blend for BG/OBJ layers over the current
    // destination. Zero-initializes to disabled (legacy blending unchanged).
    // (Named layer_blend to avoid the existing 3D layer 'blend' flag.)
    dust_gpu_blend layer_blend;

    // Optional DS-style 2D mosaic for scene BG/OBJ layers. Per-axis block
    // sizes 0..16 pixels; 0/1 disables that axis (zero-initialized = disabled).
    dust_gpu_mosaic mosaic;

    // Optional 3D face culling (dust_gpu_cull_mode; zero-initialized = NONE).
    // Applies to all scene 3D pipeline variants (solid/textured/paletted,
    // fog/edge/blend). Invalid values return -6.
    uint32_t cull_mode;
} dust_gpu_scene_desc;

// Renders a multi-layer BG/3D/OBJ scene in one offscreen target. See
// dust_gpu_scene_desc and dust_gpu_scene_order for simplified ordering rules.
// Returns 0 on success, negative on failure; see dust_gpu_last_error.
int dust_gpu_render_scene(
    dust_gpu_handle gpu,
    const dust_gpu_scene_desc *desc,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    dust_gpu_pixel_format dst_format
);

// Flat FFI bridge for Blood slices: builds dust_gpu_scene_desc and calls
// dust_gpu_render_scene. Same semantics; zero vertex_count / oam_count / BG_NONE
// disables the respective layer.
int dust_gpu_render_scene_ffi(
    dust_gpu_handle gpu,
    const uint8_t *bg_tile_data,
    size_t bg_tile_data_len,
    uint32_t bg_mode,
    uint32_t bg_bpp,
    const uint16_t *bg_palette,
    size_t bg_palette_len,
    const uint16_t *bg_map,
    size_t bg_map_len,
    uint32_t map_width,
    uint32_t map_height,
    uint32_t scroll_x,
    uint32_t scroll_y,
    int32_t pa,
    int32_t pb,
    int32_t pc,
    int32_t pd,
    int32_t ref_x,
    int32_t ref_y,
    uint32_t map_mode,
    const dust_gpu_vertex_3d *vertices,
    size_t vertex_count,
    const uint8_t *texture_pixels,
    size_t texture_len,
    uint32_t texture_width,
    uint32_t texture_height,
    uint32_t texture_format,
    uint32_t blend,
    const uint8_t *obj_tile_data,
    size_t obj_tile_data_len,
    uint32_t obj_bpp,
    const uint16_t *obj_palette,
    size_t obj_palette_len,
    const dust_gpu_oam_entry *oam,
    size_t oam_count,
    uint32_t layer_order,
    uint32_t backdrop_bgr555,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    uint32_t dst_format
);

// Flat FFI bridge with the extended 3D layer options (paletted texture,
// fog, edge marking) and affine OBJ layer flag. use_fog/use_edge/obj_affine
// are 0 to disable or 1 to enable (fog/edge pointers may be non-null always;
// they are ignored when the flag is 0). Other fields match
// dust_gpu_render_scene_ffi.
int dust_gpu_render_scene_ex_ffi(
    dust_gpu_handle gpu,
    const uint8_t *bg_tile_data,
    size_t bg_tile_data_len,
    uint32_t bg_mode,
    uint32_t bg_bpp,
    const uint16_t *bg_palette,
    size_t bg_palette_len,
    const uint16_t *bg_map,
    size_t bg_map_len,
    uint32_t map_width,
    uint32_t map_height,
    uint32_t scroll_x,
    uint32_t scroll_y,
    int32_t pa,
    int32_t pb,
    int32_t pc,
    int32_t pd,
    int32_t ref_x,
    int32_t ref_y,
    uint32_t map_mode,
    const dust_gpu_vertex_3d *vertices,
    size_t vertex_count,
    const uint8_t *texture_pixels,
    size_t texture_len,
    uint32_t texture_width,
    uint32_t texture_height,
    uint32_t texture_format,
    uint32_t blend,
    uint32_t texture_paletted,
    uint32_t texture_bpp,
    const uint16_t *palette,
    size_t palette_len,
    uint32_t palette_bank,
    uint32_t tex_wrap,
    uint32_t use_fog,
    const dust_gpu_fog *fog,
    uint32_t use_edge,
    const dust_gpu_edge *edge,
    const uint32_t *polygon_ids,
    size_t polygon_id_count,
    const uint8_t *obj_tile_data,
    size_t obj_tile_data_len,
    uint32_t obj_bpp,
    const uint16_t *obj_palette,
    size_t obj_palette_len,
    const dust_gpu_oam_entry *oam,
    size_t oam_count,
    uint32_t layer_order,
    uint32_t backdrop_bgr555,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    uint32_t dst_format,
    uint32_t obj_affine
);

// Flat FFI bridge identical to dust_gpu_render_scene_ex_ffi plus an optional
// DS-style EVA/EVB blend descriptor (pass NULL or a zeroed descriptor to keep
// legacy blending). Blood's render_scene_ex2 wrapper always passes a Blend
// struct, whose zero-initialized default disables the effect.
int dust_gpu_render_scene_ex2_ffi(
    dust_gpu_handle gpu,
    const uint8_t *bg_tile_data,
    size_t bg_tile_data_len,
    uint32_t bg_mode,
    uint32_t bg_bpp,
    const uint16_t *bg_palette,
    size_t bg_palette_len,
    const uint16_t *bg_map,
    size_t bg_map_len,
    uint32_t map_width,
    uint32_t map_height,
    uint32_t scroll_x,
    uint32_t scroll_y,
    int32_t pa,
    int32_t pb,
    int32_t pc,
    int32_t pd,
    int32_t ref_x,
    int32_t ref_y,
    uint32_t map_mode,
    const dust_gpu_vertex_3d *vertices,
    size_t vertex_count,
    const uint8_t *texture_pixels,
    size_t texture_len,
    uint32_t texture_width,
    uint32_t texture_height,
    uint32_t texture_format,
    uint32_t blend,
    uint32_t texture_paletted,
    uint32_t texture_bpp,
    const uint16_t *palette,
    size_t palette_len,
    uint32_t palette_bank,
    uint32_t tex_wrap,
    uint32_t use_fog,
    const dust_gpu_fog *fog,
    uint32_t use_edge,
    const dust_gpu_edge *edge,
    const uint32_t *polygon_ids,
    size_t polygon_id_count,
    const uint8_t *obj_tile_data,
    size_t obj_tile_data_len,
    uint32_t obj_bpp,
    const uint16_t *obj_palette,
    size_t obj_palette_len,
    const dust_gpu_oam_entry *oam,
    size_t oam_count,
    uint32_t layer_order,
    uint32_t backdrop_bgr555,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    uint32_t dst_format,
    uint32_t obj_affine,
    const dust_gpu_blend *layer_blend
);

// Flat FFI bridge identical to dust_gpu_render_scene_ex2_ffi plus an optional
// DS-style 2D mosaic descriptor (NULL keeps mosaic disabled). Blood's
// render_scene_ex3 wrapper always passes a Mosaic struct, whose zero-init
// default disables the effect.
int dust_gpu_render_scene_ex3_ffi(
    dust_gpu_handle gpu,
    const uint8_t *bg_tile_data,
    size_t bg_tile_data_len,
    uint32_t bg_mode,
    uint32_t bg_bpp,
    const uint16_t *bg_palette,
    size_t bg_palette_len,
    const uint16_t *bg_map,
    size_t bg_map_len,
    uint32_t map_width,
    uint32_t map_height,
    uint32_t scroll_x,
    uint32_t scroll_y,
    int32_t pa,
    int32_t pb,
    int32_t pc,
    int32_t pd,
    int32_t ref_x,
    int32_t ref_y,
    uint32_t map_mode,
    const dust_gpu_vertex_3d *vertices,
    size_t vertex_count,
    const uint8_t *texture_pixels,
    size_t texture_len,
    uint32_t texture_width,
    uint32_t texture_height,
    uint32_t texture_format,
    uint32_t blend,
    uint32_t texture_paletted,
    uint32_t texture_bpp,
    const uint16_t *palette,
    size_t palette_len,
    uint32_t palette_bank,
    uint32_t tex_wrap,
    uint32_t use_fog,
    const dust_gpu_fog *fog,
    uint32_t use_edge,
    const dust_gpu_edge *edge,
    const uint32_t *polygon_ids,
    size_t polygon_id_count,
    const uint8_t *obj_tile_data,
    size_t obj_tile_data_len,
    uint32_t obj_bpp,
    const uint16_t *obj_palette,
    size_t obj_palette_len,
    const dust_gpu_oam_entry *oam,
    size_t oam_count,
    uint32_t layer_order,
    uint32_t backdrop_bgr555,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    uint32_t dst_format,
    uint32_t obj_affine,
    const dust_gpu_blend *layer_blend,
    const dust_gpu_mosaic *mosaic
);

// Flat FFI bridge identical to dust_gpu_render_scene_ex3_ffi plus an optional
// 3D face cull mode (dust_gpu_cull_mode; 0 = NONE). Blood's render_scene_ex4
// wrapper passes its cull_mode through; invalid values return -6.
int dust_gpu_render_scene_ex4_ffi(
    dust_gpu_handle gpu,
    const uint8_t *bg_tile_data,
    size_t bg_tile_data_len,
    uint32_t bg_mode,
    uint32_t bg_bpp,
    const uint16_t *bg_palette,
    size_t bg_palette_len,
    const uint16_t *bg_map,
    size_t bg_map_len,
    uint32_t map_width,
    uint32_t map_height,
    uint32_t scroll_x,
    uint32_t scroll_y,
    int32_t pa,
    int32_t pb,
    int32_t pc,
    int32_t pd,
    int32_t ref_x,
    int32_t ref_y,
    uint32_t map_mode,
    const dust_gpu_vertex_3d *vertices,
    size_t vertex_count,
    const uint8_t *texture_pixels,
    size_t texture_len,
    uint32_t texture_width,
    uint32_t texture_height,
    uint32_t texture_format,
    uint32_t blend,
    uint32_t texture_paletted,
    uint32_t texture_bpp,
    const uint16_t *palette,
    size_t palette_len,
    uint32_t palette_bank,
    uint32_t tex_wrap,
    uint32_t use_fog,
    const dust_gpu_fog *fog,
    uint32_t use_edge,
    const dust_gpu_edge *edge,
    const uint32_t *polygon_ids,
    size_t polygon_id_count,
    const uint8_t *obj_tile_data,
    size_t obj_tile_data_len,
    uint32_t obj_bpp,
    const uint16_t *obj_palette,
    size_t obj_palette_len,
    const dust_gpu_oam_entry *oam,
    size_t oam_count,
    uint32_t layer_order,
    uint32_t backdrop_bgr555,
    uint8_t *dst_pixels,
    size_t dst_len,
    uint32_t dst_width,
    uint32_t dst_height,
    uint32_t dst_format,
    uint32_t obj_affine,
    const dust_gpu_blend *layer_blend,
    const dust_gpu_mosaic *mosaic,
    uint32_t cull_mode
);

// Returns the last error string for a valid context (or a static message for 0).
const char *dust_gpu_last_error(dust_gpu_handle gpu);

#ifdef __cplusplus
}
#endif

#endif
