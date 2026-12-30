#include "dust_gpu_host.h"

#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

#if defined(__BYTE_ORDER__) && defined(__ORDER_LITTLE_ENDIAN__) && \
    __BYTE_ORDER__ != __ORDER_LITTLE_ENDIAN__
#error "dust_gpu_host assumes a little-endian host (packed u32 framebuffer == RGBA8 bytes)"
#endif

#define DUST_GPU_HOST_MAGIC 0x44475548u /* "DGUH" */

struct dust_gpu_host_context {
    uint32_t magic;
    dust_gpu_handle gpu;
    char error[256];
};

static bool host_little_endian(void) {
    const uint16_t one = 1u;
    return *(const uint8_t *)&one == 1u;
}

static struct dust_gpu_host_context *host_from_handle(dust_gpu_handle h) {
    struct dust_gpu_host_context *ctx =
        (struct dust_gpu_host_context *)(uintptr_t)h;
    if (!ctx || ctx->magic != DUST_GPU_HOST_MAGIC) return NULL;
    return ctx;
}

static void host_set_error(struct dust_gpu_host_context *ctx, const char *msg) {
    if (!ctx) return;
    snprintf(ctx->error, sizeof(ctx->error), "%s", msg ? msg : "unknown error");
}

dust_gpu_handle dust_gpu_host_create(void) {
    if (!host_little_endian()) return 0;
    struct dust_gpu_host_context *ctx = calloc(1, sizeof(*ctx));
    if (!ctx) return 0;
    ctx->gpu = dust_gpu_create();
    if (!ctx->gpu) {
        free(ctx);
        return 0;
    }
    ctx->magic = DUST_GPU_HOST_MAGIC;
    return (dust_gpu_handle)(uintptr_t)ctx;
}

void dust_gpu_host_destroy(dust_gpu_handle gpu) {
    struct dust_gpu_host_context *ctx = host_from_handle(gpu);
    if (!ctx) return;
    dust_gpu_handle inner = ctx->gpu;
    ctx->magic = 0;
    dust_gpu_destroy(inner);
    free(ctx);
}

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
) {
    struct dust_gpu_host_context *ctx = host_from_handle(gpu);
    if (!ctx) return -1;
    if (!src) {
        host_set_error(ctx, "null source buffer");
        return -2;
    }
    if (!dst_u8) {
        host_set_error(ctx, "null destination buffer");
        return -2;
    }
    if (src_w == 0u || src_h == 0u) {
        host_set_error(ctx, "zero source dimension");
        return -3;
    }
    if (src_w > DUST_GPU_MAX_IMAGE_DIM || src_h > DUST_GPU_MAX_IMAGE_DIM) {
        host_set_error(ctx, "source dimensions too large");
        return -3;
    }
    uint64_t src_pixels = (uint64_t)src_w * (uint64_t)src_h;
    if (src_pixels > DUST_GPU_MAX_IMAGE_BYTES / 4u) {
        host_set_error(ctx, "source image too large");
        return -3;
    }
    if (dst_w == 0u || dst_h == 0u) {
        host_set_error(ctx, "zero destination dimension");
        return -3;
    }
    if (dst_w > DUST_GPU_MAX_IMAGE_DIM || dst_h > DUST_GPU_MAX_IMAGE_DIM) {
        host_set_error(ctx, "destination dimensions too large");
        return -3;
    }
    uint64_t dst_pixels = (uint64_t)dst_w * (uint64_t)dst_h;
    if (dst_pixels > DUST_GPU_MAX_IMAGE_BYTES / 4u) {
        host_set_error(ctx, "destination image too large");
        return -3;
    }
    if (rotation > DUST_GPU_ROTATION_270 || scale == 0u) {
        host_set_error(ctx, "invalid rotation or scale");
        return -6;
    }
    uint64_t src_need = src_pixels * 4u;
    uint64_t dst_need = dst_pixels * 4u;
    if (src_need > SIZE_MAX || dst_need > SIZE_MAX) {
        host_set_error(ctx, "image size overflow");
        return -5;
    }
    if (dst_cap < (size_t)dst_need) {
        host_set_error(ctx, "destination buffer too small");
        return -5;
    }

    bool swaps_axes = rotation == DUST_GPU_ROTATION_90 ||
                      rotation == DUST_GPU_ROTATION_270;
    uint64_t rot_w = swaps_axes ? (uint64_t)src_h : (uint64_t)src_w;
    uint64_t rot_h = swaps_axes ? (uint64_t)src_w : (uint64_t)src_h;
    if (rot_w > dst_w || scale > (uint64_t)dst_w / rot_w ||
        rot_h > dst_h || scale > (uint64_t)dst_h / rot_h) {
        host_set_error(ctx, "scaled framebuffer does not fit destination target");
        return -6;
    }

    int rc = dust_gpu_present_framebuffer(
        ctx->gpu,
        (const uint8_t *)src,
        (size_t)src_need,
        src_w,
        src_h,
        DUST_GPU_PIXEL_RGBA8,
        rotation,
        scale,
        dst_u8,
        dst_cap,
        dst_w,
        dst_h,
        DUST_GPU_PIXEL_RGBA8);
    if (rc != 0) host_set_error(ctx, dust_gpu_last_error(ctx->gpu));
    return rc;
}

const char *dust_gpu_host_last_error(dust_gpu_handle gpu) {
    struct dust_gpu_host_context *ctx = host_from_handle(gpu);
    if (!ctx) return "invalid GPU handle";
    return ctx->error[0] ? ctx->error : "no error";
}
