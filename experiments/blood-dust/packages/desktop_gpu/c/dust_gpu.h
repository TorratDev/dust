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

// Returns the last error string for a valid context (or a static message for 0).
const char *dust_gpu_last_error(dust_gpu_handle gpu);

#ifdef __cplusplus
}
#endif

#endif
