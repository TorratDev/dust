#include "dust_gpu.h"

#include <stdint.h>
#include <stdio.h>
#include <string.h>

static int fail(const char *what, dust_gpu_handle gpu) {
    fprintf(stderr, "FAIL: %s (%s)\n", what, dust_gpu_last_error(gpu));
    return 1;
}

static void make_rgba_pattern(uint8_t *out, uint32_t w, uint32_t h) {
    for (uint32_t y = 0; y < h; y++) {
        for (uint32_t x = 0; x < w; x++) {
            uint8_t *p = out + ((size_t)y * w + x) * 4u;
            p[0] = (uint8_t)(16u + x * 48u);
            p[1] = (uint8_t)(24u + y * 48u);
            p[2] = (uint8_t)(64u + x * 16u + y * 24u);
            p[3] = 255u;
        }
    }
}

static void rgba_to_bgra(const uint8_t *src, uint8_t *dst, size_t pixels) {
    for (size_t i = 0; i < pixels; i++) {
        dst[i * 4u + 0u] = src[i * 4u + 2u];
        dst[i * 4u + 1u] = src[i * 4u + 1u];
        dst[i * 4u + 2u] = src[i * 4u + 0u];
        dst[i * 4u + 3u] = src[i * 4u + 3u];
    }
}

static int check_bytes(const char *name, const uint8_t *got, const uint8_t *want, size_t n, dust_gpu_handle gpu) {
    if (memcmp(got, want, n) != 0) {
        fprintf(stderr, "FAIL: %s (%s)\n", name, dust_gpu_last_error(gpu));
        return 1;
    }
    return 0;
}

int main(void) {
    dust_gpu_handle gpu = dust_gpu_create();
    if (!gpu) {
        fprintf(stderr, "FAIL: dust_gpu_create returned 0\n");
        return 1;
    }

    uint8_t rgba[4u * 4u * 4u];
    uint8_t bgra[4u * 4u * 4u];
    uint8_t out[4u * 4u * 4u];
    make_rgba_pattern(rgba, 4u, 4u);
    rgba_to_bgra(rgba, bgra, 4u * 4u);

    if (dust_gpu_render_fullscreen_quad(gpu, rgba, sizeof(rgba), 4u, 4u, DUST_GPU_PIXEL_RGBA8,
                                        out, sizeof(out), 4u, 4u, DUST_GPU_PIXEL_RGBA8) != 0) {
        return fail("RGBA8 -> RGBA8 render", gpu);
    }
    if (check_bytes("RGBA8 -> RGBA8", out, rgba, sizeof(rgba), gpu)) return 1;

    if (dust_gpu_render_fullscreen_quad(gpu, bgra, sizeof(bgra), 4u, 4u, DUST_GPU_PIXEL_BGRA8,
                                        out, sizeof(out), 4u, 4u, DUST_GPU_PIXEL_RGBA8) != 0) {
        return fail("BGRA8 -> RGBA8 render", gpu);
    }
    if (check_bytes("BGRA8 -> RGBA8", out, rgba, sizeof(rgba), gpu)) return 1;

    if (dust_gpu_render_fullscreen_quad(gpu, rgba, sizeof(rgba), 4u, 4u, DUST_GPU_PIXEL_RGBA8,
                                        out, sizeof(out), 4u, 4u, DUST_GPU_PIXEL_BGRA8) != 0) {
        return fail("RGBA8 -> BGRA8 render", gpu);
    }
    if (check_bytes("RGBA8 -> BGRA8", out, bgra, sizeof(bgra), gpu)) return 1;

    if (dust_gpu_render_fullscreen_quad(gpu, bgra, sizeof(bgra), 4u, 4u, DUST_GPU_PIXEL_BGRA8,
                                        out, sizeof(out), 4u, 4u, DUST_GPU_PIXEL_BGRA8) != 0) {
        return fail("BGRA8 -> BGRA8 render", gpu);
    }
    if (check_bytes("BGRA8 -> BGRA8", out, bgra, sizeof(bgra), gpu)) return 1;

    uint8_t solid[2u * 2u * 4u];
    for (size_t i = 0; i < 4u; i++) {
        solid[i * 4u + 0u] = 0x11u;
        solid[i * 4u + 1u] = 0x22u;
        solid[i * 4u + 2u] = 0x33u;
        solid[i * 4u + 3u] = 0xFFu;
    }
    uint8_t scaled[5u * 3u * 4u];
    memset(scaled, 0, sizeof(scaled));
    if (dust_gpu_render_fullscreen_quad(gpu, solid, sizeof(solid), 2u, 2u, DUST_GPU_PIXEL_RGBA8,
                                        scaled, sizeof(scaled), 5u, 3u, DUST_GPU_PIXEL_RGBA8) != 0) {
        return fail("2x2 -> 5x3 render", gpu);
    }
    for (size_t i = 0; i < 5u * 3u; i++) {
        const uint8_t *p = scaled + i * 4u;
        if (p[0] != 0x11u || p[1] != 0x22u || p[2] != 0x33u || p[3] != 0xFFu) {
            fprintf(stderr, "FAIL: 2x2 -> 5x3 pixel %zu = %02x%02x%02x%02x\n",
                    i, p[0], p[1], p[2], p[3]);
            dust_gpu_destroy(gpu);
            return 1;
        }
    }

    if (dust_gpu_render_fullscreen_quad(gpu, rgba, 8u, 4u, 4u, DUST_GPU_PIXEL_RGBA8,
                                        out, sizeof(out), 4u, 4u, DUST_GPU_PIXEL_RGBA8) == 0) {
        fprintf(stderr, "FAIL: short source buffer accepted\n");
        dust_gpu_destroy(gpu);
        return 1;
    }

    dust_gpu_destroy(gpu);
    printf("dust_gpu C test OK: RGBA8/BGRA8 fullscreen quad readback verified (4x4 and 2x2->5x3)\n");
    return 0;
}
