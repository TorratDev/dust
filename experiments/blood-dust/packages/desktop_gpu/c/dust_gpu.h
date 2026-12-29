#ifndef DUST_GPU_H
#define DUST_GPU_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef uint64_t dust_gpu_handle;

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

// Returns the last error string for a valid context (or a static message for 0).
const char *dust_gpu_last_error(dust_gpu_handle gpu);

#ifdef __cplusplus
}
#endif

#endif
