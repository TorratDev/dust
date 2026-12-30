#ifndef DUST_GPU_HOST_H
#define DUST_GPU_HOST_H

#include "dust_gpu.h"

#ifdef __cplusplus
extern "C" {
#endif

// Thin C host bridge for Blood FFI over dust_gpu: context lifecycle and
// pointer-based presentation of a packed u32 framebuffer (0xAABBGGRR, which
// is RGBA8 bytes on little-endian hosts). No rendering logic lives here.

dust_gpu_handle dust_gpu_host_create(void);
void dust_gpu_host_destroy(dust_gpu_handle gpu);

// Presents src[src_w * src_h] packed u32 pixels as RGBA8 into dst_u8
// (dst_w * dst_h RGBA8 bytes, dst_cap bytes available). Validates pointers,
// dimensions (nonzero and within DUST_GPU_MAX_IMAGE_DIM/BYTES), buffer
// length, rotation (0..3), scale (>=1) and rotated/scaled fit, then delegates
// to dust_gpu_present_framebuffer. Validation failures update the
// dust_gpu_host_last_error string. Returns 0 or a negative error code.
int dust_gpu_host_present_rgba_u32(
    dust_gpu_handle gpu,
    const uint32_t *src,
    uint32_t src_w,
    uint32_t src_h,
    uint32_t rotation,
    uint32_t scale,
    uint8_t *dst_u8,
    size_t dst_cap,
    uint32_t dst_w,
    uint32_t dst_h
);

const char *dust_gpu_host_last_error(dust_gpu_handle gpu);

#ifdef __cplusplus
}
#endif

#endif
