#include "dust_gpu.h"

#include <math.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define DS_W 256u
#define DS_H 384u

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

static uint8_t cpu_adjust_brightness_channel(uint8_t c, uint32_t mode, uint32_t evy) {
    uint32_t v = c;
    if (mode == DUST_GPU_BRIGHTNESS_INCREASE) {
        return (uint8_t)(v + ((255u - v) * evy) / 16u);
    }
    if (mode == DUST_GPU_BRIGHTNESS_DECREASE) {
        return (uint8_t)(v - (v * evy) / 16u);
    }
    return c;
}

static void cpu_apply_brightness_buffer(uint8_t *buf, size_t pixels,
                                        uint32_t mode, uint32_t evy) {
    for (size_t i = 0; i < pixels; i++) {
        for (int c = 0; c < 3; c++) {
            buf[i * 4u + (size_t)c] =
                cpu_adjust_brightness_channel(buf[i * 4u + (size_t)c], mode, evy);
        }
    }
}

static uint8_t cpu_blend_channel(uint8_t src, uint8_t dst,
                                 uint32_t eva, uint32_t evb) {
    uint32_t sum = (uint32_t)src * eva + (uint32_t)dst * evb;
    uint32_t out = sum / 16u;
    return (uint8_t)(out > 255u ? 255u : out);
}

static uint8_t cpu_blend_half(uint8_t src, uint8_t dst) {
    return (uint8_t)(((uint32_t)src + (uint32_t)dst + 1u) / 2u);
}

static int check_bytes(const char *name, const uint8_t *got, const uint8_t *want, size_t n, dust_gpu_handle gpu) {
    if (memcmp(got, want, n) != 0) {
        fprintf(stderr, "FAIL: %s (%s)\n", name, dust_gpu_last_error(gpu));
        return 1;
    }
    return 0;
}

static void set_px(uint8_t *buf, uint32_t w, uint32_t x, uint32_t y,
                   uint8_t r, uint8_t g, uint8_t b, uint8_t a) {
    uint8_t *p = buf + ((size_t)y * w + x) * 4u;
    p[0] = r;
    p[1] = g;
    p[2] = b;
    p[3] = a;
}

static void make_ds_pattern(uint8_t *out, uint32_t w, uint32_t h) {
    for (uint32_t y = 0; y < h; y++) {
        for (uint32_t x = 0; x < w; x++) {
            uint8_t *p = out + ((size_t)y * w + x) * 4u;
            p[0] = (uint8_t)((x * 5u + y * 3u + 7u) & 0xFFu);
            p[1] = (uint8_t)((x * 11u + y * 17u + 29u) & 0xFFu);
            p[2] = (uint8_t)(((x ^ y) * 13u + x * 2u + y * 7u + 41u) & 0xFFu);
            p[3] = 255u;
        }
    }
    // Asymmetric corner markers make rotation/order errors obvious.
    set_px(out, w, 0u, 0u, 0x11u, 0x22u, 0x33u, 0xFFu);
    set_px(out, w, w - 1u, 0u, 0x44u, 0x55u, 0x66u, 0xFFu);
    set_px(out, w, 0u, h - 1u, 0x77u, 0x88u, 0x99u, 0xFFu);
    set_px(out, w, w - 1u, h - 1u, 0xAAu, 0xBBu, 0xCCu, 0xFFu);
}

static void rotated_src_index(
    uint32_t out_x, uint32_t out_y, uint32_t src_w, uint32_t src_h,
    uint32_t rot, uint32_t *sx, uint32_t *sy
) {
    switch (rot) {
        case DUST_GPU_ROTATION_90:
            *sx = out_y;
            *sy = src_h - 1u - out_x;
            break;
        case DUST_GPU_ROTATION_180:
            *sx = src_w - 1u - out_x;
            *sy = src_h - 1u - out_y;
            break;
        case DUST_GPU_ROTATION_270:
            *sx = src_w - 1u - out_y;
            *sy = out_x;
            break;
        default:
            *sx = out_x;
            *sy = out_y;
            break;
    }
}

static void expected_present(
    uint8_t *exp, const uint8_t *src_rgba,
    uint32_t src_w, uint32_t src_h, uint32_t rot, uint32_t scale,
    uint32_t dst_w, uint32_t dst_h, int dst_bgra
) {
    uint32_t swaps = (rot == DUST_GPU_ROTATION_90 || rot == DUST_GPU_ROTATION_270);
    uint32_t rot_w = swaps ? src_h : src_w;
    uint32_t rot_h = swaps ? src_w : src_h;
    uint32_t content_w = rot_w * scale;
    uint32_t content_h = rot_h * scale;
    uint32_t off_x = (dst_w - content_w) / 2u;
    uint32_t off_y = (dst_h - content_h) / 2u;
    for (uint32_t dy = 0; dy < dst_h; dy++) {
        for (uint32_t dx = 0; dx < dst_w; dx++) {
            uint8_t *p = exp + ((size_t)dy * dst_w + dx) * 4u;
            if (dx < off_x || dx >= off_x + content_w ||
                dy < off_y || dy >= off_y + content_h) {
                p[0] = 0u;
                p[1] = 0u;
                p[2] = 0u;
                p[3] = 255u;
                continue;
            }
            uint32_t lx = (dx - off_x) / scale;
            uint32_t ly = (dy - off_y) / scale;
            uint32_t sx = 0u;
            uint32_t sy = 0u;
            rotated_src_index(lx, ly, src_w, src_h, rot, &sx, &sy);
            const uint8_t *s = src_rgba + ((size_t)sy * src_w + sx) * 4u;
            if (dst_bgra) {
                p[0] = s[2];
                p[1] = s[1];
                p[2] = s[0];
                p[3] = s[3];
            } else {
                p[0] = s[0];
                p[1] = s[1];
                p[2] = s[2];
                p[3] = s[3];
            }
        }
    }
}

static int compare_exact(const char *name, const uint8_t *got, const uint8_t *want,
                         uint32_t w, uint32_t h, dust_gpu_handle gpu) {
    for (uint32_t y = 0; y < h; y++) {
        for (uint32_t x = 0; x < w; x++) {
            size_t off = ((size_t)y * w + x) * 4u;
            if (memcmp(got + off, want + off, 4u) != 0) {
                fprintf(stderr,
                        "FAIL: %s pixel (%u,%u) got %02x%02x%02x%02x want %02x%02x%02x%02x (%s)\n",
                        name, x, y,
                        got[off], got[off + 1], got[off + 2], got[off + 3],
                        want[off], want[off + 1], want[off + 2], want[off + 3],
                        dust_gpu_last_error(gpu));
                return 1;
            }
        }
    }
    return 0;
}

static int compare_tolerance(const char *name, const uint8_t *got, const uint8_t *want,
                             uint32_t w, uint32_t h, int tolerance, dust_gpu_handle gpu) {
    for (uint32_t y = 0; y < h; y++) {
        for (uint32_t x = 0; x < w; x++) {
            size_t off = ((size_t)y * w + x) * 4u;
            for (int c = 0; c < 4; c++) {
                int diff = (int)got[off + (size_t)c] - (int)want[off + (size_t)c];
                if (diff < 0) diff = -diff;
                if (diff > tolerance) {
                    fprintf(stderr,
                            "FAIL: %s pixel (%u,%u) channel %d got %u want %u tol %d (%s)\n",
                            name, x, y, c,
                            (unsigned)got[off + (size_t)c],
                            (unsigned)want[off + (size_t)c],
                            tolerance, dust_gpu_last_error(gpu));
                    return 1;
                }
            }
        }
    }
    return 0;
}

static int run_present_case(
    dust_gpu_handle gpu, const uint8_t *src_rgba, const char *name,
    uint32_t rot, uint32_t scale, uint32_t dst_w, uint32_t dst_h,
    int src_bgra, int dst_bgra
) {
    const size_t src_pixels = (size_t)DS_W * DS_H;
    const size_t dst_pixels = (size_t)dst_w * dst_h;
    uint8_t *src_buf = malloc(src_pixels * 4u);
    uint8_t *dst_buf = malloc(dst_pixels * 4u);
    uint8_t *exp_buf = malloc(dst_pixels * 4u);
    if (!src_buf || !dst_buf || !exp_buf) {
        free(src_buf);
        free(dst_buf);
        free(exp_buf);
        fprintf(stderr, "FAIL: %s out of memory\n", name);
        return 1;
    }
    if (src_bgra) {
        rgba_to_bgra(src_rgba, src_buf, src_pixels);
    } else {
        memcpy(src_buf, src_rgba, src_pixels * 4u);
    }
    expected_present(exp_buf, src_rgba, DS_W, DS_H, rot, scale, dst_w, dst_h, dst_bgra);

    int rc = dust_gpu_present_framebuffer(
        gpu, src_buf, src_pixels * 4u, DS_W, DS_H,
        src_bgra ? DUST_GPU_PIXEL_BGRA8 : DUST_GPU_PIXEL_RGBA8,
        rot, scale,
        dst_buf, dst_pixels * 4u, dst_w, dst_h,
        dst_bgra ? DUST_GPU_PIXEL_BGRA8 : DUST_GPU_PIXEL_RGBA8);
    int failed;
    if (rc != 0) {
        failed = fail(name, gpu);
    } else {
        failed = compare_exact(name, dst_buf, exp_buf, dst_w, dst_h, gpu);
    }
    free(src_buf);
    free(dst_buf);
    free(exp_buf);
    return failed;
}

static void make_atlas(uint8_t *atlas) {
    for (uint32_t y = 0; y < 8u; y++) {
        for (uint32_t x = 0; x < 8u; x++) {
            uint8_t *p = atlas + ((size_t)y * 8u + x) * 4u;
            p[0] = (uint8_t)(x * 31u + y * 7u + 5u);
            p[1] = (uint8_t)(x * 11u + y * 29u + 3u);
            p[2] = (uint8_t)(x * 17u + y * 13u + 9u);
            p[3] = 255u;
        }
    }
    set_px(atlas, 8u, 0u, 0u, 200u, 10u, 20u, 0u);
    set_px(atlas, 8u, 1u, 0u, 30u, 220u, 40u, 255u);
    set_px(atlas, 8u, 6u, 0u, 250u, 240u, 230u, 0u);
    set_px(atlas, 8u, 7u, 7u, 240u, 200u, 100u, 128u);
}

static uint8_t round_to_u8(double v) {
    if (v <= 0.0) return 0u;
    if (v >= 255.0) return 255u;
    return (uint8_t)(v + 0.5);
}

static void cpu_render_tiles(
    uint8_t *out, uint32_t dst_w, uint32_t dst_h, uint32_t clear_rgba,
    const uint8_t *atlas, uint32_t atlas_w, uint32_t atlas_h,
    const dust_gpu_tile *tiles, size_t tile_count
) {
    uint8_t cr = (uint8_t)((clear_rgba >> 24) & 0xFFu);
    uint8_t cg = (uint8_t)((clear_rgba >> 16) & 0xFFu);
    uint8_t cb = (uint8_t)((clear_rgba >> 8) & 0xFFu);
    uint8_t ca = (uint8_t)(clear_rgba & 0xFFu);
    for (size_t i = 0; i < (size_t)dst_w * dst_h; i++) {
        out[i * 4u + 0u] = cr;
        out[i * 4u + 1u] = cg;
        out[i * 4u + 2u] = cb;
        out[i * 4u + 3u] = ca;
    }
    for (size_t ti = 0; ti < tile_count; ti++) {
        const dust_gpu_tile *t = &tiles[ti];
        for (uint32_t dy = 0; dy < t->h; dy++) {
            for (uint32_t dx = 0; dx < t->w; dx++) {
                uint32_t u = (uint32_t)(((double)dx + 0.5) * (double)t->sw / (double)t->w);
                uint32_t v = (uint32_t)(((double)dy + 0.5) * (double)t->sh / (double)t->h);
                if (u >= t->sw) u = t->sw - 1u;
                if (v >= t->sh) v = t->sh - 1u;
                if (t->sx + u >= atlas_w || t->sy + v >= atlas_h) continue;
                const uint8_t *s = atlas + ((size_t)(t->sy + v) * atlas_w + (t->sx + u)) * 4u;
                uint32_t px = (uint32_t)t->x + dx;
                uint32_t py = (uint32_t)t->y + dy;
                uint8_t *d = out + ((size_t)py * dst_w + px) * 4u;
                if (s[3] == 255u) {
                    d[0] = s[0];
                    d[1] = s[1];
                    d[2] = s[2];
                    d[3] = s[3];
                } else if (s[3] != 0u) {
                    double a = (double)s[3] / 255.0;
                    for (int c = 0; c < 3; c++) {
                        d[c] = round_to_u8((double)s[c] * a + (double)d[c] * (1.0 - a));
                    }
                    d[3] = round_to_u8((double)s[3] + (double)d[3] * (1.0 - a));
                }
            }
        }
    }
}

static int test_present(dust_gpu_handle gpu) {
    uint8_t *src = malloc((size_t)DS_W * DS_H * 4u);
    if (!src) {
        fprintf(stderr, "FAIL: out of memory for DS pattern\n");
        return 1;
    }
    make_ds_pattern(src, DS_W, DS_H);

    int failed = 0;
    failed |= run_present_case(gpu, src, "present 1x RGBA->RGBA", 0u, 1u, 256u, 384u, 0, 0);
    failed |= run_present_case(gpu, src, "present 1x BGRA->BGRA", 0u, 1u, 256u, 384u, 1, 1);
    failed |= run_present_case(gpu, src, "present 2x RGBA->RGBA", 0u, 2u, 512u, 768u, 0, 0);
    failed |= run_present_case(gpu, src, "present 2x BGRA->RGBA", 0u, 2u, 512u, 768u, 1, 0);
    failed |= run_present_case(gpu, src, "present 1x rot90", DUST_GPU_ROTATION_90, 1u, 384u, 256u, 0, 0);
    failed |= run_present_case(gpu, src, "present 1x rot180", DUST_GPU_ROTATION_180, 1u, 256u, 384u, 0, 0);
    failed |= run_present_case(gpu, src, "present 1x rot270", DUST_GPU_ROTATION_270, 1u, 384u, 256u, 0, 0);
    failed |= run_present_case(gpu, src, "present 2x rot90 BGRA->BGRA", DUST_GPU_ROTATION_90, 2u, 768u, 512u, 1, 1);
    failed |= run_present_case(gpu, src, "present 2x letterbox 600x800", 0u, 2u, 600u, 800u, 0, 0);
    failed |= run_present_case(gpu, src, "present 2x rot270 letterbox 800x600", DUST_GPU_ROTATION_270, 2u, 800u, 600u, 0, 0);

    uint8_t tiny_out[4u * 4u * 4u];
    if (dust_gpu_present_framebuffer(
            gpu, src, (size_t)DS_W * DS_H * 4u, DS_W, DS_H, DUST_GPU_PIXEL_RGBA8,
            0u, 0u, tiny_out, sizeof(tiny_out), 256u, 384u, DUST_GPU_PIXEL_RGBA8) == 0) {
        fprintf(stderr, "FAIL: present accepted scale 0\n");
        failed = 1;
    }
    if (dust_gpu_present_framebuffer(
            gpu, src, (size_t)DS_W * DS_H * 4u, DS_W, DS_H, DUST_GPU_PIXEL_RGBA8,
            0u, 2u, tiny_out, sizeof(tiny_out), 511u, 768u, DUST_GPU_PIXEL_RGBA8) == 0) {
        fprintf(stderr, "FAIL: present accepted non-fitting target\n");
        failed = 1;
    }
    if (dust_gpu_present_framebuffer(
            gpu, src, (size_t)DS_W * DS_H * 4u, DS_W, DS_H, DUST_GPU_PIXEL_RGBA8,
            4u, 1u, tiny_out, sizeof(tiny_out), 256u, 384u, DUST_GPU_PIXEL_RGBA8) == 0) {
        fprintf(stderr, "FAIL: present accepted invalid rotation\n");
        failed = 1;
    }
    if (dust_gpu_present_framebuffer(
            0u, src, (size_t)DS_W * DS_H * 4u, DS_W, DS_H, DUST_GPU_PIXEL_RGBA8,
            0u, 1u, tiny_out, sizeof(tiny_out), 256u, 384u, DUST_GPU_PIXEL_RGBA8) >= 0 ||
        dust_gpu_present_framebuffer(
            gpu, NULL, (size_t)DS_W * DS_H * 4u, DS_W, DS_H, DUST_GPU_PIXEL_RGBA8,
            0u, 1u, tiny_out, sizeof(tiny_out), 256u, 384u, DUST_GPU_PIXEL_RGBA8) >= 0 ||
        dust_gpu_present_framebuffer(
            gpu, src, (size_t)DS_W * DS_H * 4u, DS_W, DS_H, DUST_GPU_PIXEL_RGBA8,
            0u, 1u, NULL, sizeof(tiny_out), 256u, 384u, DUST_GPU_PIXEL_RGBA8) >= 0 ||
        dust_gpu_present_framebuffer(
            gpu, src, (size_t)DS_W * DS_H * 4u, DS_W, DS_H, DUST_GPU_PIXEL_RGBA8,
            0u, 1u, tiny_out, sizeof(tiny_out) - 1u, 256u, 384u, DUST_GPU_PIXEL_RGBA8) >= 0 ||
        dust_gpu_present_framebuffer(
            gpu, src, 0u, 0x80000000u, 0x80000000u, DUST_GPU_PIXEL_RGBA8,
            0u, 1u, tiny_out, sizeof(tiny_out), 4u, 4u, DUST_GPU_PIXEL_RGBA8) >= 0 ||
        dust_gpu_present_framebuffer(
            gpu, src, (size_t)DS_W * DS_H * 4u, DS_W, DS_H, DUST_GPU_PIXEL_RGBA8,
            0u, 1u, tiny_out, 0u, 0x80000000u, 0x80000000u,
            DUST_GPU_PIXEL_RGBA8) >= 0 ||
        dust_gpu_present_framebuffer(
            gpu, src, (size_t)DS_W * DS_H * 4u, DS_W, DS_H, DUST_GPU_PIXEL_RGBA8,
            0u, 1u, tiny_out, sizeof(tiny_out), 256u, 0u, DUST_GPU_PIXEL_RGBA8) >= 0 ||
        dust_gpu_present_framebuffer(
            gpu, src, (size_t)DS_W * DS_H * 4u, DS_W, DS_H, DUST_GPU_PIXEL_RGBA8,
            0u, 0xFFFFFFFFu, tiny_out, sizeof(tiny_out), 256u, 384u,
            DUST_GPU_PIXEL_RGBA8) >= 0 ||
        dust_gpu_render_fullscreen_quad(
            gpu, src, 0u, 0x80000000u, 0x80000000u, DUST_GPU_PIXEL_RGBA8,
            tiny_out, sizeof(tiny_out), 4u, 4u, DUST_GPU_PIXEL_RGBA8) >= 0 ||
        dust_gpu_render_fullscreen_quad(
            gpu, src, (size_t)DS_W * DS_H * 4u, DS_W, DS_H, DUST_GPU_PIXEL_RGBA8,
            tiny_out, 0u, 0x80000000u, 0x80000000u, DUST_GPU_PIXEL_RGBA8) >= 0) {
        fprintf(stderr, "FAIL: oversized/null/short present or quad input accepted\n");
        failed = 1;
    }
    free(src);
    return failed;
}

static int test_tiles(dust_gpu_handle gpu) {
    uint8_t atlas[8u * 8u * 4u];
    uint8_t atlas_bgra[8u * 8u * 4u];
    make_atlas(atlas);
    rgba_to_bgra(atlas, atlas_bgra, 8u * 8u);

    const dust_gpu_tile tiles[] = {
        { .x = 1, .y = 1, .w = 6, .h = 5, .sx = 0, .sy = 0, .sw = 6, .sh = 5 },
        { .x = 4, .y = 2, .w = 4, .h = 4, .sx = 3, .sy = 2, .sw = 4, .sh = 4 },
        { .x = 3, .y = 3, .w = 4, .h = 3, .sx = 3, .sy = 0, .sw = 4, .sh = 3 },
    };
    const size_t tile_count = sizeof(tiles) / sizeof(tiles[0]);
    const uint32_t dst_w = 12u;
    const uint32_t dst_h = 10u;
    const uint32_t clear_rgba = 0x102030FFu;
    uint8_t got[12u * 10u * 4u];
    uint8_t exp[12u * 10u * 4u];
    uint8_t exp_bgra[12u * 10u * 4u];
    cpu_render_tiles(exp, dst_w, dst_h, clear_rgba, atlas, 8u, 8u, tiles, tile_count);

    int failed = 0;
    if (dust_gpu_render_tiles(
            gpu, atlas, sizeof(atlas), 8u, 8u, DUST_GPU_PIXEL_RGBA8,
            tiles, tile_count, clear_rgba,
            got, sizeof(got), dst_w, dst_h, DUST_GPU_PIXEL_RGBA8) != 0) {
        return fail("tile scene RGBA", gpu);
    }
    failed |= compare_exact("tile scene RGBA (alpha 0/255)", got, exp, dst_w, dst_h, gpu);

    rgba_to_bgra(exp, exp_bgra, (size_t)dst_w * dst_h);
    if (dust_gpu_render_tiles(
            gpu, atlas_bgra, sizeof(atlas_bgra), 8u, 8u, DUST_GPU_PIXEL_BGRA8,
            tiles, tile_count, clear_rgba,
            got, sizeof(got), dst_w, dst_h, DUST_GPU_PIXEL_BGRA8) != 0) {
        return fail("tile scene BGRA", gpu);
    }
    failed |= compare_exact("tile scene BGRA (alpha 0/255)", got, exp_bgra, dst_w, dst_h, gpu);

    const dust_gpu_tile frac_tiles[] = {
        { .x = 1, .y = 1, .w = 6, .h = 6, .sx = 0, .sy = 0, .sw = 6, .sh = 6 },
        // Source rect includes atlas (7,7), alpha=128, mapping to dest (6,6).
        { .x = 2, .y = 2, .w = 5, .h = 5, .sx = 3, .sy = 3, .sw = 5, .sh = 5 },
    };
    const uint32_t fw = 10u;
    const uint32_t fh = 10u;
    const uint32_t fclear = 0x405060FFu;
    uint8_t fgot[10u * 10u * 4u];
    uint8_t fexp[10u * 10u * 4u];
    cpu_render_tiles(fexp, fw, fh, fclear, atlas, 8u, 8u, frac_tiles, 2u);
    if (dust_gpu_render_tiles(
            gpu, atlas, sizeof(atlas), 8u, 8u, DUST_GPU_PIXEL_RGBA8,
            frac_tiles, 2u, fclear,
            fgot, sizeof(fgot), fw, fh, DUST_GPU_PIXEL_RGBA8) != 0) {
        return fail("tile scene fractional alpha", gpu);
    }
    failed |= compare_tolerance("tile scene fractional alpha", fgot, fexp, fw, fh, 1, gpu);

    memset(got, 0xAA, sizeof(got));
    if (dust_gpu_render_tiles(
            gpu, atlas, sizeof(atlas), 8u, 8u, DUST_GPU_PIXEL_RGBA8,
            NULL, 0u, clear_rgba,
            got, sizeof(got), 4u, 3u, DUST_GPU_PIXEL_RGBA8) != 0) {
        return fail("tile scene clear only", gpu);
    }
    uint8_t clear_exp[4u * 3u * 4u];
    for (size_t i = 0; i < 4u * 3u; i++) {
        clear_exp[i * 4u + 0u] = 0x10u;
        clear_exp[i * 4u + 1u] = 0x20u;
        clear_exp[i * 4u + 2u] = 0x30u;
        clear_exp[i * 4u + 3u] = 0xFFu;
    }
    if (memcmp(got, clear_exp, sizeof(clear_exp)) != 0) {
        fprintf(stderr, "FAIL: clear-only tile scene mismatch\n");
        failed = 1;
    }

    const dust_gpu_tile bad_dest[] = {
        { .x = 10, .y = 0, .w = 4, .h = 4, .sx = 0, .sy = 0, .sw = 4, .sh = 4 },
    };
    if (dust_gpu_render_tiles(
            gpu, atlas, sizeof(atlas), 8u, 8u, DUST_GPU_PIXEL_RGBA8,
            bad_dest, 1u, clear_rgba,
            got, sizeof(got), dst_w, dst_h, DUST_GPU_PIXEL_RGBA8) == 0) {
        fprintf(stderr, "FAIL: tile dest outside target accepted\n");
        failed = 1;
    }
    const dust_gpu_tile bad_src[] = {
        { .x = 0, .y = 0, .w = 4, .h = 4, .sx = 6, .sy = 0, .sw = 4, .sh = 4 },
    };
    if (dust_gpu_render_tiles(
            gpu, atlas, sizeof(atlas), 8u, 8u, DUST_GPU_PIXEL_RGBA8,
            bad_src, 1u, clear_rgba,
            got, sizeof(got), dst_w, dst_h, DUST_GPU_PIXEL_RGBA8) == 0) {
        fprintf(stderr, "FAIL: tile source outside atlas accepted\n");
        failed = 1;
    }
    if (dust_gpu_render_tiles(
            gpu, atlas, sizeof(atlas) - 4u, 8u, 8u, DUST_GPU_PIXEL_RGBA8,
            tiles, tile_count, clear_rgba,
            got, sizeof(got), dst_w, dst_h, DUST_GPU_PIXEL_RGBA8) == 0) {
        fprintf(stderr, "FAIL: short tile atlas accepted\n");
        failed = 1;
    }
    return failed;
}

static uint8_t expand5(uint32_t v) {
    return (uint8_t)((v << 3u) | (v >> 2u));
}

static void decode_bgr555(uint16_t c, uint8_t *r, uint8_t *g, uint8_t *b) {
    *r = expand5(c & 31u);
    *g = expand5((c >> 5u) & 31u);
    *b = expand5((c >> 10u) & 31u);
}

static uint32_t mosaic_q(uint32_t p, uint32_t size) {
    return size > 1u ? p - p % size : p;
}

static uint32_t test_rng_state;

static uint32_t test_rng(void) {
    uint32_t x = test_rng_state;
    x ^= x << 13u;
    x ^= x >> 17u;
    x ^= x << 5u;
    test_rng_state = x;
    return x;
}

static void cpu_render_bg_tilemap_mode(
    uint8_t *out, uint32_t dst_w, uint32_t dst_h, int dst_bgra,
    const uint8_t *tile_data, uint32_t bpp,
    const uint16_t *palette,
    const uint16_t *map, uint32_t map_w, uint32_t map_h,
    uint32_t scroll_x, uint32_t scroll_y, uint16_t backdrop,
    uint32_t mosa_h, uint32_t mosa_v,
    int transparent_index0, const dust_gpu_blend *blend
) {
    uint32_t mw = map_w * 8u;
    uint32_t mh = map_h * 8u;
    uint32_t tile_bytes = bpp == 8u ? 64u : 32u;
    for (uint32_t y = 0; y < dst_h; y++) {
        for (uint32_t x = 0; x < dst_w; x++) {
            uint32_t sx = mosaic_q(x, mosa_h);
            uint32_t sy = mosaic_q(y, mosa_v);
            uint32_t wx = (sx + scroll_x % mw) % mw;
            uint32_t wy = (sy + scroll_y % mh) % mh;
            uint16_t entry = map[(size_t)(wy / 8u) * map_w + (wx / 8u)];
            uint32_t tile = entry & 0x3FFu;
            uint32_t lx = wx % 8u;
            uint32_t ly = wy % 8u;
            if (entry & 0x400u) lx = 7u - lx;
            if (entry & 0x800u) ly = 7u - ly;
            const uint8_t *td = tile_data + (size_t)tile * tile_bytes;
            uint32_t idx;
            if (bpp == 8u) {
                idx = td[ly * 8u + lx];
            } else {
                uint8_t byte = td[ly * 4u + (lx >> 1u)];
                idx = (lx & 1u) ? (uint32_t)(byte >> 4u) : (uint32_t)(byte & 0x0Fu);
            }
            uint16_t color;
            int backdrop_pixel = 0;
            if (idx == 0u) {
                if (transparent_index0) continue;
                color = backdrop;
                backdrop_pixel = 1;
            } else {
                uint32_t pal_idx = bpp == 4u
                    ? (((uint32_t)(entry >> 12u) & 15u) * 16u + idx)
                    : idx;
                color = palette[pal_idx];
            }
            uint8_t r, g, b;
            decode_bgr555(color, &r, &g, &b);
            uint8_t *p = out + ((size_t)y * dst_w + x) * 4u;
            uint8_t sr = dst_bgra ? b : r;
            uint8_t sb = dst_bgra ? r : b;
            if (blend && blend->enabled && !backdrop_pixel) {
                p[0] = cpu_blend_channel(sr, p[0], blend->eva, blend->evb);
                p[1] = cpu_blend_channel(g, p[1], blend->eva, blend->evb);
                p[2] = cpu_blend_channel(sb, p[2], blend->eva, blend->evb);
                p[3] = 255u;
            } else {
                p[0] = sr;
                p[1] = g;
                p[2] = sb;
                p[3] = 255u;
            }
        }
    }
}

static void cpu_render_bg_tilemap(
    uint8_t *out, uint32_t dst_w, uint32_t dst_h, int dst_bgra,
    const uint8_t *tile_data, uint32_t bpp,
    const uint16_t *palette,
    const uint16_t *map, uint32_t map_w, uint32_t map_h,
    uint32_t scroll_x, uint32_t scroll_y, uint16_t backdrop
) {
    cpu_render_bg_tilemap_mode(out, dst_w, dst_h, dst_bgra, tile_data, bpp,
                               palette, map, map_w, map_h, scroll_x, scroll_y,
                               backdrop, 0u, 0u, 0, NULL);
}

static void gen_bg_tiles(uint8_t *tile_data, uint32_t bpp, uint32_t tile_count) {
    uint32_t tile_bytes = bpp == 8u ? 64u : 32u;
    for (uint32_t i = 0; i < tile_count * tile_bytes; i++) {
        tile_data[i] = (uint8_t)(test_rng() & 0xFFu);
    }
    // Force known transparent pixels so backdrop handling is always exercised.
    for (uint32_t t = 0; t < tile_count; t++) {
        uint8_t *td = tile_data + (size_t)t * tile_bytes;
        if (bpp == 8u) {
            td[3u * 8u + 2u] = 0u;
            td[6u * 8u + 5u] = 0u;
        } else {
            td[3u * 4u + 1u] &= 0x0Fu; // left pixel (x=2) of row 3
            td[6u * 4u + 2u] &= 0x0Fu; // right pixel (x=5) of row 6
        }
    }
}

static void gen_bg_palette(uint16_t *palette) {
    for (uint32_t i = 0; i < 256u; i++) {
        palette[i] = (uint16_t)(test_rng() & 0x7FFFu);
    }
    // Palette index 0 is transparent; make every bank's slot 0 white so any
    // accidental draw of color 0 is visible against the backdrop.
    for (uint32_t bank = 0; bank < 16u; bank++) {
        palette[bank * 16u] = 0x7FFFu;
    }
    palette[0] = 0x7FFFu;
}

static void gen_bg_map(uint16_t *map, uint32_t map_w, uint32_t map_h, uint32_t tile_count) {
    for (uint32_t i = 0; i < map_w * map_h; i++) {
        uint32_t tile = test_rng() % tile_count;
        uint32_t hflip = (test_rng() & 1u) << 10u;
        uint32_t vflip = (test_rng() & 1u) << 11u;
        uint32_t bank = (test_rng() & 15u) << 12u;
        map[i] = (uint16_t)(tile | hflip | vflip | bank);
    }
    map[0] = (uint16_t)(1u | 0x400u | (1u << 12u));
    map[1] = (uint16_t)(2u | 0x800u | (2u << 12u));
    map[map_w] = (uint16_t)(3u | 0x400u | 0x800u | (5u << 12u));
    map[map_w + 1u] = (uint16_t)(4u | (0u << 12u));
}

static int run_bg_case(
    dust_gpu_handle gpu, const char *name,
    const uint8_t *tile_data, size_t tile_data_len, uint32_t bpp,
    const uint16_t *palette,
    const uint16_t *map, uint32_t map_w, uint32_t map_h,
    uint32_t scroll_x, uint32_t scroll_y, uint16_t backdrop,
    uint32_t dst_w, uint32_t dst_h, int dst_bgra
) {
    size_t pixels = (size_t)dst_w * dst_h;
    uint8_t *got = malloc(pixels * 4u);
    uint8_t *exp = malloc(pixels * 4u);
    if (!got || !exp) {
        free(got);
        free(exp);
        fprintf(stderr, "FAIL: %s out of memory\n", name);
        return 1;
    }
    cpu_render_bg_tilemap(
        exp, dst_w, dst_h, dst_bgra, tile_data, bpp, palette,
        map, map_w, map_h, scroll_x, scroll_y, backdrop);
    uint8_t br, bg, bb;
    decode_bgr555(backdrop, &br, &bg, &bb);
    const uint8_t br8 = dst_bgra ? bb : br;
    const uint8_t bb8 = dst_bgra ? br : bb;
    int backdrop_pixels = 0;
    for (size_t i = 0; i < pixels; i++) {
        const uint8_t *p = exp + i * 4u;
        if (p[0] == br8 && p[1] == bg && p[2] == bb8 && p[3] == 255u) {
            backdrop_pixels++;
        }
    }
    if (backdrop_pixels == 0) {
        fprintf(stderr, "FAIL: %s reference has no backdrop pixels\n", name);
        free(got);
        free(exp);
        return 1;
    }

    int rc = dust_gpu_render_bg_tilemap(
        gpu, tile_data, tile_data_len, bpp, palette, 256u, map,
        (size_t)map_w * map_h, map_w, map_h, scroll_x, scroll_y, backdrop,
        got, pixels * 4u, dst_w, dst_h,
        dst_bgra ? DUST_GPU_PIXEL_BGRA8 : DUST_GPU_PIXEL_RGBA8);
    int failed;
    if (rc != 0) {
        failed = fail(name, gpu);
    } else {
        failed = compare_exact(name, got, exp, dst_w, dst_h, gpu);
    }
    if (!failed) {
        printf("PASS bg tilemap: %s (backdrop pixels %d/%zu)\n",
               name, backdrop_pixels, pixels);
    }
    free(got);
    free(exp);
    return failed;
}

static int test_bg_tilemap(dust_gpu_handle gpu) {
    enum { BG_TILES = 16u };
    uint8_t tiles4[BG_TILES * 32u];
    uint8_t tiles8[BG_TILES * 64u];
    uint16_t palette[256];
    uint16_t map32[32u * 32u];
    uint16_t map16[16u * 16u];
    const uint16_t backdrop = 0x001Fu; // pure red, distinct from palette slot 0

    test_rng_state = 0x12345678u;
    gen_bg_tiles(tiles4, 4u, BG_TILES);
    gen_bg_tiles(tiles8, 8u, BG_TILES);
    gen_bg_palette(palette);
    gen_bg_map(map32, 32u, 32u, BG_TILES);
    gen_bg_map(map16, 16u, 16u, BG_TILES);

    int failed = 0;
    failed |= run_bg_case(
        gpu, "4bpp 32x32 scroll 0,0 256x192 RGBA",
        tiles4, sizeof(tiles4), 4u, palette, map32, 32u, 32u,
        0u, 0u, backdrop, 256u, 192u, 0);
    failed |= run_bg_case(
        gpu, "4bpp 32x32 scroll 37,211 256x192 RGBA",
        tiles4, sizeof(tiles4), 4u, palette, map32, 32u, 32u,
        37u, 211u, backdrop, 256u, 192u, 0);
    failed |= run_bg_case(
        gpu, "4bpp 32x32 scroll wrap 1000,777 256x192 RGBA",
        tiles4, sizeof(tiles4), 4u, palette, map32, 32u, 32u,
        1000u, 777u, backdrop, 256u, 192u, 0);
    failed |= run_bg_case(
        gpu, "8bpp 32x32 scroll 0,0 256x192 RGBA",
        tiles8, sizeof(tiles8), 8u, palette, map32, 32u, 32u,
        0u, 0u, backdrop, 256u, 192u, 0);
    failed |= run_bg_case(
        gpu, "8bpp 32x32 scroll 29,301 256x192 BGRA",
        tiles8, sizeof(tiles8), 8u, palette, map32, 32u, 32u,
        29u, 301u, backdrop, 256u, 192u, 1);
    failed |= run_bg_case(
        gpu, "4bpp 32x32 scroll 13,251 256x384 RGBA (vertical wrap)",
        tiles4, sizeof(tiles4), 4u, palette, map32, 32u, 32u,
        13u, 251u, backdrop, 256u, 384u, 0);
    failed |= run_bg_case(
        gpu, "8bpp 16x16 scroll 77,105 256x192 RGBA (small map wrap)",
        tiles8, sizeof(tiles8), 8u, palette, map16, 16u, 16u,
        77u, 105u, backdrop, 256u, 192u, 0);

    uint8_t out[16u * 16u * 4u];
    uint16_t bad_map[32u * 32u];
    memcpy(bad_map, map32, sizeof(bad_map));
    bad_map[5] = 1023u;
    if (dust_gpu_render_bg_tilemap(
            gpu, tiles4, sizeof(tiles4), 4u, palette, 256u, bad_map,
            32u * 32u, 32u, 32u, 0u, 0u, backdrop,
            out, sizeof(out), 16u, 16u, DUST_GPU_PIXEL_RGBA8) == 0) {
        fprintf(stderr, "FAIL: bg tilemap accepted out-of-range tile index\n");
        failed = 1;
    }
    if (dust_gpu_render_bg_tilemap(
            gpu, tiles4, sizeof(tiles4), 4u, palette, 255u, map32,
            32u * 32u, 32u, 32u, 0u, 0u, backdrop,
            out, sizeof(out), 16u, 16u, DUST_GPU_PIXEL_RGBA8) == 0) {
        fprintf(stderr, "FAIL: bg tilemap accepted short palette\n");
        failed = 1;
    }
    if (dust_gpu_render_bg_tilemap(
            gpu, tiles4, sizeof(tiles4), 2u, palette, 256u, map32,
            32u * 32u, 32u, 32u, 0u, 0u, backdrop,
            out, sizeof(out), 16u, 16u, DUST_GPU_PIXEL_RGBA8) == 0) {
        fprintf(stderr, "FAIL: bg tilemap accepted unsupported bpp\n");
        failed = 1;
    }
    if (dust_gpu_render_bg_tilemap(
            gpu, tiles4, sizeof(tiles4) - 1u, 4u, palette, 256u, map32,
            32u * 32u, 32u, 32u, 0u, 0u, backdrop,
            out, sizeof(out), 16u, 16u, DUST_GPU_PIXEL_RGBA8) == 0) {
        fprintf(stderr, "FAIL: bg tilemap accepted truncated tile data\n");
        failed = 1;
    }
    if (dust_gpu_render_bg_tilemap(
            gpu, tiles4, sizeof(tiles4), 4u, palette, 256u, map32,
            32u * 32u - 1u, 32u, 32u, 0u, 0u, backdrop,
            out, sizeof(out), 16u, 16u, DUST_GPU_PIXEL_RGBA8) == 0) {
        fprintf(stderr, "FAIL: bg tilemap accepted mismatched map length\n");
        failed = 1;
    }
    if (dust_gpu_render_bg_tilemap(
            gpu, tiles4, sizeof(tiles4), 4u, palette, 256u, map32,
            32u * 32u, 32u, 32u, 0u, 0u, backdrop,
            out, sizeof(out) - 4u, 16u, 16u, DUST_GPU_PIXEL_RGBA8) == 0) {
        fprintf(stderr, "FAIL: bg tilemap accepted short destination\n");
        failed = 1;
    }
    if (dust_gpu_render_bg_tilemap(
            gpu, tiles4, sizeof(tiles4), 4u, palette, 256u, map32,
            32u * 32u, 0u, 32u, 0u, 0u, backdrop,
            out, sizeof(out), 16u, 16u, DUST_GPU_PIXEL_RGBA8) == 0) {
        fprintf(stderr, "FAIL: bg tilemap accepted zero map width\n");
        failed = 1;
    }
    if (dust_gpu_render_bg_tilemap(
            gpu, tiles4, sizeof(tiles4), 4u, NULL, 256u, map32,
            32u * 32u, 32u, 32u, 0u, 0u, backdrop,
            out, sizeof(out), 16u, 16u, DUST_GPU_PIXEL_RGBA8) == 0) {
        fprintf(stderr, "FAIL: bg tilemap accepted null palette\n");
        failed = 1;
    }
    if (!failed) {
        printf("PASS bg tilemap: invalid input rejections\n");
    }
    return failed;
}

static int32_t affine_floor_div256(int32_t v) {
    if (v >= 0) return v / 256;
    return (int32_t)(-((-(int64_t)v + 255) / 256));
}

static void cpu_render_bg_affine_mode(
    uint8_t *out, uint32_t dst_w, uint32_t dst_h, int dst_bgra,
    const uint8_t *tile_data, uint32_t bpp,
    const uint16_t *palette, const uint16_t *map,
    uint32_t map_w, uint32_t map_h,
    int32_t pa, int32_t pb, int32_t pc, int32_t pd,
    int32_t ref_x, int32_t ref_y, uint32_t map_mode, uint16_t backdrop,
    uint32_t mosa_h, uint32_t mosa_v,
    int transparent_index0, const dust_gpu_blend *blend
) {
    uint32_t mw = map_w * 8u;
    uint32_t mh = map_h * 8u;
    uint32_t tile_bytes = bpp == 8u ? 64u : 32u;
    int32_t cx = (int32_t)(dst_w / 2u);
    int32_t cy = (int32_t)(dst_h / 2u);
    for (uint32_t y = 0; y < dst_h; y++) {
        for (uint32_t x = 0; x < dst_w; x++) {
            int32_t dx = (int32_t)mosaic_q(x, mosa_h) - cx;
            int32_t dy = (int32_t)mosaic_q(y, mosa_v) - cy;
            int32_t sx = affine_floor_div256(pa * dx + pb * dy + ref_x);
            int32_t sy = affine_floor_div256(pc * dx + pd * dy + ref_y);
            uint32_t wx, wy;
            if (map_mode == DUST_GPU_AFFINE_WRAP) {
                int32_t rx = sx % (int32_t)mw;
                int32_t ry = sy % (int32_t)mh;
                if (rx < 0) rx += (int32_t)mw;
                if (ry < 0) ry += (int32_t)mh;
                wx = (uint32_t)rx;
                wy = (uint32_t)ry;
            } else {
                if (sx < 0) sx = 0;
                if (sy < 0) sy = 0;
                if (sx > (int32_t)mw - 1) sx = (int32_t)mw - 1;
                if (sy > (int32_t)mh - 1) sy = (int32_t)mh - 1;
                wx = (uint32_t)sx;
                wy = (uint32_t)sy;
            }
            uint16_t entry = map[(size_t)(wy / 8u) * map_w + (wx / 8u)];
            uint32_t tile = entry & 0x3FFu;
            uint32_t lx = wx % 8u;
            uint32_t ly = wy % 8u;
            if (entry & 0x400u) lx = 7u - lx;
            if (entry & 0x800u) ly = 7u - ly;
            const uint8_t *td = tile_data + (size_t)tile * tile_bytes;
            uint32_t idx;
            if (bpp == 8u) {
                idx = td[ly * 8u + lx];
            } else {
                uint8_t byte = td[ly * 4u + (lx >> 1u)];
                idx = (lx & 1u) ? (uint32_t)(byte >> 4u) : (uint32_t)(byte & 0x0Fu);
            }
            uint16_t color;
            int backdrop_pixel = 0;
            if (idx == 0u) {
                if (transparent_index0) continue;
                color = backdrop;
                backdrop_pixel = 1;
            } else {
                uint32_t pal_idx = bpp == 4u
                    ? (((uint32_t)(entry >> 12u) & 15u) * 16u + idx)
                    : idx;
                color = palette[pal_idx];
            }
            uint8_t r, g, b;
            decode_bgr555(color, &r, &g, &b);
            uint8_t *p = out + ((size_t)y * dst_w + x) * 4u;
            uint8_t sr = dst_bgra ? b : r;
            uint8_t sb = dst_bgra ? r : b;
            if (blend && blend->enabled && !backdrop_pixel) {
                p[0] = cpu_blend_channel(sr, p[0], blend->eva, blend->evb);
                p[1] = cpu_blend_channel(g, p[1], blend->eva, blend->evb);
                p[2] = cpu_blend_channel(sb, p[2], blend->eva, blend->evb);
                p[3] = 255u;
            } else {
                p[0] = sr;
                p[1] = g;
                p[2] = sb;
                p[3] = 255u;
            }
        }
    }
}

static void cpu_render_bg_affine(
    uint8_t *out, uint32_t dst_w, uint32_t dst_h, int dst_bgra,
    const uint8_t *tile_data, uint32_t bpp,
    const uint16_t *palette, const uint16_t *map,
    uint32_t map_w, uint32_t map_h,
    int32_t pa, int32_t pb, int32_t pc, int32_t pd,
    int32_t ref_x, int32_t ref_y, uint32_t map_mode, uint16_t backdrop
) {
    cpu_render_bg_affine_mode(out, dst_w, dst_h, dst_bgra, tile_data, bpp,
                              palette, map, map_w, map_h, pa, pb, pc, pd,
                              ref_x, ref_y, map_mode, backdrop, 0u, 0u, 0, NULL);
}

static int run_bg_affine_case(
    dust_gpu_handle gpu, const char *name,
    const uint8_t *tile_data, size_t tile_data_len, uint32_t bpp,
    const uint16_t *palette,
    const uint16_t *map, uint32_t map_w, uint32_t map_h,
    int32_t pa, int32_t pb, int32_t pc, int32_t pd,
    int32_t ref_x, int32_t ref_y, uint32_t map_mode, uint16_t backdrop,
    uint32_t dst_w, uint32_t dst_h, int dst_bgra
) {
    size_t pixels = (size_t)dst_w * dst_h;
    uint8_t *got = malloc(pixels * 4u);
    uint8_t *exp = malloc(pixels * 4u);
    if (!got || !exp) {
        free(got);
        free(exp);
        fprintf(stderr, "FAIL: %s out of memory\n", name);
        return 1;
    }
    cpu_render_bg_affine(
        exp, dst_w, dst_h, dst_bgra, tile_data, bpp, palette,
        map, map_w, map_h, pa, pb, pc, pd, ref_x, ref_y, map_mode, backdrop);
    uint8_t br, bg, bb;
    decode_bgr555(backdrop, &br, &bg, &bb);
    const uint8_t br8 = dst_bgra ? bb : br;
    const uint8_t bb8 = dst_bgra ? br : bb;
    int backdrop_pixels = 0;
    for (size_t i = 0; i < pixels; i++) {
        const uint8_t *p = exp + i * 4u;
        if (p[0] == br8 && p[1] == bg && p[2] == bb8 && p[3] == 255u) {
            backdrop_pixels++;
        }
    }
    if (backdrop_pixels == 0) {
        fprintf(stderr, "FAIL: %s reference has no backdrop pixels\n", name);
        free(got);
        free(exp);
        return 1;
    }
    int rc = dust_gpu_render_bg_affine(
        gpu, tile_data, tile_data_len, bpp, palette, 256u, map,
        (size_t)map_w * map_h, map_w, map_h, pa, pb, pc, pd, ref_x, ref_y,
        map_mode, backdrop, got, pixels * 4u, dst_w, dst_h,
        dst_bgra ? DUST_GPU_PIXEL_BGRA8 : DUST_GPU_PIXEL_RGBA8);
    int failed;
    if (rc != 0) {
        failed = fail(name, gpu);
    } else {
        failed = compare_exact(name, got, exp, dst_w, dst_h, gpu);
    }
    if (!failed) {
        printf("PASS bg affine: %s (backdrop pixels %d/%zu)\n",
               name, backdrop_pixels, pixels);
    }
    free(got);
    free(exp);
    return failed;
}

static int test_bg_affine(dust_gpu_handle gpu) {
    enum { BG_TILES = 16u };
    uint8_t tiles4[BG_TILES * 32u];
    uint8_t tiles8[BG_TILES * 64u];
    uint16_t palette[256];
    uint16_t map32[32u * 32u];
    uint16_t map16[16u * 16u];
    const uint16_t backdrop = 0x001Fu; // pure red

    test_rng_state = 0x5AFF1E00u;
    gen_bg_tiles(tiles8, 8u, BG_TILES);
    gen_bg_tiles(tiles4, 4u, BG_TILES);
    gen_bg_palette(palette);
    gen_bg_map(map32, 32u, 32u, BG_TILES);
    gen_bg_map(map16, 16u, 16u, BG_TILES);

    const int32_t cx = 128;
    const int32_t cy = 96;
    const int32_t cy384 = 192;
    const int32_t m16_center = 64 * 256;
    int failed = 0;

    failed |= run_bg_affine_case(
        gpu, "4bpp 32x32 identity+scroll 37,211 wrap 256x192 RGBA",
        tiles4, sizeof(tiles4), 4u, palette, map32, 32u, 32u,
        256, 0, 0, 256, (cx + 37) * 256, (cy + 211) * 256,
        DUST_GPU_AFFINE_WRAP, backdrop, 256u, 192u, 0);
    failed |= run_bg_affine_case(
        gpu, "8bpp 32x32 identity+scroll 29,301 wrap 256x384 BGRA",
        tiles8, sizeof(tiles8), 8u, palette, map32, 32u, 32u,
        256, 0, 0, 256, (cx + 29) * 256, (cy384 + 301) * 256,
        DUST_GPU_AFFINE_WRAP, backdrop, 256u, 384u, 1);
    failed |= run_bg_affine_case(
        gpu, "4bpp scale 2x wrap 256x192 RGBA",
        tiles4, sizeof(tiles4), 4u, palette, map32, 32u, 32u,
        512, 0, 0, 512, cx * 256, cy * 256,
        DUST_GPU_AFFINE_WRAP, backdrop, 256u, 192u, 0);
    failed |= run_bg_affine_case(
        gpu, "4bpp scale 0.5x wrap 256x192 RGBA",
        tiles4, sizeof(tiles4), 4u, palette, map16, 16u, 16u,
        128, 0, 0, 128, m16_center, m16_center,
        DUST_GPU_AFFINE_WRAP, backdrop, 256u, 192u, 0);
    failed |= run_bg_affine_case(
        gpu, "4bpp rot90 wrap 256x192 RGBA",
        tiles4, sizeof(tiles4), 4u, palette, map16, 16u, 16u,
        0, 256, -256, 0, m16_center, m16_center,
        DUST_GPU_AFFINE_WRAP, backdrop, 256u, 192u, 0);
    failed |= run_bg_affine_case(
        gpu, "8bpp rot180 wrap 256x192 BGRA",
        tiles8, sizeof(tiles8), 8u, palette, map32, 32u, 32u,
        -256, 0, 0, -256, (cx + 40) * 256, (cy + 17) * 256,
        DUST_GPU_AFFINE_WRAP, backdrop, 256u, 192u, 1);
    failed |= run_bg_affine_case(
        gpu, "4bpp rot270 wrap 256x384 RGBA",
        tiles4, sizeof(tiles4), 4u, palette, map32, 32u, 32u,
        0, -256, 256, 0, (cx + 13) * 256, (cy384 + 251) * 256,
        DUST_GPU_AFFINE_WRAP, backdrop, 256u, 384u, 0);
    failed |= run_bg_affine_case(
        gpu, "4bpp arbitrary 30deg (222,-128,128,222) wrap 256x192 RGBA",
        tiles4, sizeof(tiles4), 4u, palette, map32, 32u, 32u,
        222, -128, 128, 222, (cx + 37) * 256, (cy + 211) * 256,
        DUST_GPU_AFFINE_WRAP, backdrop, 256u, 192u, 0);
    failed |= run_bg_affine_case(
        gpu, "8bpp fractional ref 8.8 offsets (100.5,200.25) wrap 256x192 RGBA",
        tiles8, sizeof(tiles8), 8u, palette, map32, 32u, 32u,
        256, 0, 0, 256, 100 * 256 + 128, 200 * 256 + 64,
        DUST_GPU_AFFINE_WRAP, backdrop, 256u, 192u, 0);
    failed |= run_bg_affine_case(
        gpu, "4bpp scale 2x clamp 16x16 map 256x192 RGBA",
        tiles4, sizeof(tiles4), 4u, palette, map16, 16u, 16u,
        512, 0, 0, 512, m16_center, m16_center,
        DUST_GPU_AFFINE_CLAMP, backdrop, 256u, 192u, 0);
    failed |= run_bg_affine_case(
        gpu, "8bpp rot90 clamp 16x16 map 256x384 BGRA",
        tiles8, sizeof(tiles8), 8u, palette, map16, 16u, 16u,
        0, 384, -384, 0, m16_center, m16_center,
        DUST_GPU_AFFINE_CLAMP, backdrop, 256u, 384u, 1);

    uint8_t out[16u * 12u * 4u];
    int rejected_all = 1;
#define EXPECT_AFFINE_REJECT(expr, desc) do { \
        if ((expr) == 0) { fprintf(stderr, "FAIL: affine accepted %s\n", desc); rejected_all = 0; } \
    } while (0)
    EXPECT_AFFINE_REJECT(dust_gpu_render_bg_affine(
        gpu, tiles4, sizeof(tiles4), 4u, palette, 256u, map32, 32u * 32u,
        32u, 32u, 256, 0, 0, 256, 0, 0, 2u, backdrop,
        out, sizeof(out), 16u, 12u, DUST_GPU_PIXEL_RGBA8),
        "bad map mode");
    EXPECT_AFFINE_REJECT(dust_gpu_render_bg_affine(
        gpu, NULL, sizeof(tiles4), 4u, palette, 256u, map32, 32u * 32u,
        32u, 32u, 256, 0, 0, 256, 0, 0, 0u, backdrop,
        out, sizeof(out), 16u, 12u, DUST_GPU_PIXEL_RGBA8),
        "null tile data");
    EXPECT_AFFINE_REJECT(dust_gpu_render_bg_affine(
        gpu, tiles4, sizeof(tiles4), 4u, NULL, 256u, map32, 32u * 32u,
        32u, 32u, 256, 0, 0, 256, 0, 0, 0u, backdrop,
        out, sizeof(out), 16u, 12u, DUST_GPU_PIXEL_RGBA8),
        "null palette");
    EXPECT_AFFINE_REJECT(dust_gpu_render_bg_affine(
        gpu, tiles4, sizeof(tiles4), 4u, palette, 256u, NULL, 32u * 32u,
        32u, 32u, 256, 0, 0, 256, 0, 0, 0u, backdrop,
        out, sizeof(out), 16u, 12u, DUST_GPU_PIXEL_RGBA8),
        "null map");
    EXPECT_AFFINE_REJECT(dust_gpu_render_bg_affine(
        gpu, tiles4, sizeof(tiles4), 2u, palette, 256u, map32, 32u * 32u,
        32u, 32u, 256, 0, 0, 256, 0, 0, 0u, backdrop,
        out, sizeof(out), 16u, 12u, DUST_GPU_PIXEL_RGBA8),
        "bad bpp");
    EXPECT_AFFINE_REJECT(dust_gpu_render_bg_affine(
        gpu, tiles4, sizeof(tiles4), 4u, palette, 255u, map32, 32u * 32u,
        32u, 32u, 256, 0, 0, 256, 0, 0, 0u, backdrop,
        out, sizeof(out), 16u, 12u, DUST_GPU_PIXEL_RGBA8),
        "short palette");
    EXPECT_AFFINE_REJECT(dust_gpu_render_bg_affine(
        gpu, tiles4, sizeof(tiles4) - 1u, 4u, palette, 256u, map32, 32u * 32u,
        32u, 32u, 256, 0, 0, 256, 0, 0, 0u, backdrop,
        out, sizeof(out), 16u, 12u, DUST_GPU_PIXEL_RGBA8),
        "truncated tile data");
    EXPECT_AFFINE_REJECT(dust_gpu_render_bg_affine(
        gpu, tiles4, sizeof(tiles4), 4u, palette, 256u, map32, 32u * 32u - 1u,
        32u, 32u, 256, 0, 0, 256, 0, 0, 0u, backdrop,
        out, sizeof(out), 16u, 12u, DUST_GPU_PIXEL_RGBA8),
        "mismatched map length");
    EXPECT_AFFINE_REJECT(dust_gpu_render_bg_affine(
        gpu, tiles4, sizeof(tiles4), 4u, palette, 256u, map32, 32u * 32u,
        0u, 32u, 256, 0, 0, 256, 0, 0, 0u, backdrop,
        out, sizeof(out), 16u, 12u, DUST_GPU_PIXEL_RGBA8),
        "zero map width");
    EXPECT_AFFINE_REJECT(dust_gpu_render_bg_affine(
        gpu, tiles4, sizeof(tiles4), 4u, palette, 256u, map32, 32u * 32u,
        32u, 32u, 256, 0, 0, 256, 0, 0, 0u, backdrop,
        out, sizeof(out) - 4u, 16u, 12u, DUST_GPU_PIXEL_RGBA8),
        "short destination");
    EXPECT_AFFINE_REJECT(dust_gpu_render_bg_affine(
        gpu, tiles4, sizeof(tiles4), 4u, palette, 256u, map32, 32u * 32u,
        32u, 32u, 256, 0, 0, 256, 0, 0, 0u, backdrop,
        NULL, sizeof(out), 16u, 12u, DUST_GPU_PIXEL_RGBA8),
        "null dst");
    EXPECT_AFFINE_REJECT(dust_gpu_render_bg_affine(
        gpu, tiles4, sizeof(tiles4), 4u, palette, 256u, map32, 32u * 32u,
        32u, 32u, 256, 0, 0, 256, 0, 0, 0u, backdrop,
        out, sizeof(out), 16u, 12u, (dust_gpu_pixel_format)7),
        "bad dst format");
    uint16_t bad_map[32u * 32u];
    memcpy(bad_map, map32, sizeof(bad_map));
    bad_map[0] = 1023u;
    EXPECT_AFFINE_REJECT(dust_gpu_render_bg_affine(
        gpu, tiles4, sizeof(tiles4), 4u, palette, 256u, bad_map, 32u * 32u,
        32u, 32u, 256, 0, 0, 256, 0, 0, 0u, backdrop,
        out, sizeof(out), 16u, 12u, DUST_GPU_PIXEL_RGBA8),
        "map tile index out of range");
#undef EXPECT_AFFINE_REJECT
    if (!rejected_all) {
        failed = 1;
    } else {
        printf("PASS bg affine: invalid input rejections\n");
    }
    return failed;
}

/* ---- 3D triangle pipeline helpers and CPU reference rasterizer ---- */

static void mat4_apply(const float m[4][4], const float in[4], float out[4]) {
    for (int r = 0; r < 4; r++) {
        out[r] = m[r][0] * in[0] + m[r][1] * in[1] +
                 m[r][2] * in[2] + m[r][3] * in[3];
    }
}

static void ortho_pixel_matrix(float m[4][4], float w, float h) {
    memset(m, 0, 16u * sizeof(float));
    m[0][0] = 2.0f / w;
    m[0][3] = -1.0f;
    m[1][1] = -2.0f / h;
    m[1][3] = 1.0f;
    m[2][2] = 1.0f;
    m[3][3] = 1.0f;
}

static dust_gpu_vertex_3d make_vertex(
    const float m[4][4], float x, float y, float z,
    float r, float g, float b, float a, float u, float v
) {
    float in[4] = { x, y, z, 1.0f };
    float clip[4];
    mat4_apply(m, in, clip);
    dust_gpu_vertex_3d out = {
        clip[0], clip[1], clip[2], clip[3],
        r, g, b, a, u, v,
    };
    return out;
}

static void push_quad(
    dust_gpu_vertex_3d *out, size_t *count, const float m[4][4],
    float x0, float y0, float x1, float y1, float z,
    const float rgba[4], float u0, float v0, float u1, float v1
) {
    const float wx[4] = { x0, x1, x0, x1 };
    const float wy[4] = { y0, y0, y1, y1 };
    const float wu[4] = { u0, u1, u0, u1 };
    const float wv[4] = { v0, v0, v1, v1 };
    static const int order[6] = { 0, 1, 2, 1, 3, 2 };
    for (int i = 0; i < 6; i++) {
        int k = order[i];
        out[(*count)++] = make_vertex(
            m, wx[k], wy[k], z,
            rgba[0], rgba[1], rgba[2], rgba[3], wu[k], wv[k]);
    }
}

static void clip_to_screen(
    const dust_gpu_vertex_3d *v, float w, float h, float *sx, float *sy
) {
    float nx = v->x / v->w;
    float ny = v->y / v->w;
    *sx = (nx * 0.5f + 0.5f) * w;
    *sy = (0.5f - ny * 0.5f) * h;
}

static float clamp01f(float v) {
    if (v < 0.0f) return 0.0f;
    if (v > 1.0f) return 1.0f;
    return v;
}

static void cpu_apply_fog(
    float *r, float *g, float *b, float z, const dust_gpu_fog *fog
) {
    if (!fog || fog->alpha <= 0.0f) return;
    float t = (z - fog->near_depth) / (fog->far_depth - fog->near_depth);
    if (t < 0.0f) t = 0.0f;
    if (t > 1.0f) t = 1.0f;
    t *= fog->alpha;
    uint8_t fr, fg, fb;
    decode_bgr555((uint16_t)(fog->color_bgr555 & 0x7FFFu), &fr, &fg, &fb);
    float fog_r = (float)fr / 255.0f;
    float fog_g = (float)fg / 255.0f;
    float fog_b = (float)fb / 255.0f;
    *r = *r * (1.0f - t) + fog_r * t;
    *g = *g * (1.0f - t) + fog_g * t;
    *b = *b * (1.0f - t) + fog_b * t;
}

static bool cpu_triangle_culled(float area, uint32_t cull_mode) {
    // Front faces are CCW in clip space (x right, y up). Top-left framebuffer
    // coordinates are y-down with positive x, so clip-CCW maps to area < 0.
    // Cull BACK drops back-facing (clip-CW -> area > 0); cull FRONT drops
    // front-facing (clip-CCW -> area < 0).
    if (cull_mode == DUST_GPU_CULL_BACK) return area > 0.0f;
    if (cull_mode == DUST_GPU_CULL_FRONT) return area < 0.0f;
    return false;
}

static void cpu_raster_3d(
    uint8_t *out, float *depth, uint32_t w, uint32_t h,
    const dust_gpu_vertex_3d *verts, size_t vcount,
    const uint8_t *tex_rgba, uint32_t tw, uint32_t th, int blend,
    const dust_gpu_fog *fog, uint32_t cull_mode
) {
    for (size_t t = 0; t + 2u < vcount; t += 3u) {
        const dust_gpu_vertex_3d *tv[3] = { &verts[t], &verts[t + 1], &verts[t + 2] };
        float sx[3], sy[3], sz[3], iw[3];
        float cr[3], cg[3], cb[3], ca[3], tu[3], tvv[3];
        for (int i = 0; i < 3; i++) {
            const dust_gpu_vertex_3d *v = tv[i];
            float invw = 1.0f / v->w;
            iw[i] = invw;
            sz[i] = v->z * invw;
            sx[i] = (v->x * invw * 0.5f + 0.5f) * (float)w;
            sy[i] = (0.5f - v->y * invw * 0.5f) * (float)h;
            cr[i] = v->r;
            cg[i] = v->g;
            cb[i] = v->b;
            ca[i] = v->a;
            tu[i] = v->u;
            tvv[i] = v->v;
        }
        float area = (sx[1] - sx[0]) * (sy[2] - sy[0]) -
                     (sy[1] - sy[0]) * (sx[2] - sx[0]);
        if (fabsf(area) < 1e-9f) continue;
        if (cpu_triangle_culled(area, cull_mode)) continue;
        for (uint32_t py = 0; py < h; py++) {
            for (uint32_t px = 0; px < w; px++) {
                float fx = (float)px + 0.5f;
                float fy = (float)py + 0.5f;
                float l0 = ((sx[1] - fx) * (sy[2] - fy) -
                            (sy[1] - fy) * (sx[2] - fx)) / area;
                float l1 = ((sx[2] - fx) * (sy[0] - fy) -
                            (sy[2] - fy) * (sx[0] - fx)) / area;
                float l2 = 1.0f - l0 - l1;
                if (l0 < 0.0f || l1 < 0.0f || l2 < 0.0f) continue;
                float z = l0 * sz[0] + l1 * sz[1] + l2 * sz[2];
                size_t idx = (size_t)py * w + px;
                if (!(z < depth[idx])) continue;
                float p0 = l0 * iw[0];
                float p1 = l1 * iw[1];
                float p2 = l2 * iw[2];
                float psum = p0 + p1 + p2;
                if (psum == 0.0f) continue;
                float a0 = p0 / psum;
                float a1 = p1 / psum;
                float a2 = p2 / psum;
                float r = a0 * cr[0] + a1 * cr[1] + a2 * cr[2];
                float g = a0 * cg[0] + a1 * cg[1] + a2 * cg[2];
                float b = a0 * cb[0] + a1 * cb[1] + a2 * cb[2];
                float a = a0 * ca[0] + a1 * ca[1] + a2 * ca[2];
                if (tex_rgba) {
                    float u = a0 * tu[0] + a1 * tu[1] + a2 * tu[2];
                    float v = a0 * tvv[0] + a1 * tvv[1] + a2 * tvv[2];
                    int tx = (int)floorf(u * (float)tw);
                    int ty = (int)floorf(v * (float)th);
                    if (tx < 0) tx = 0;
                    if (tx >= (int)tw) tx = (int)tw - 1;
                    if (ty < 0) ty = 0;
                    if (ty >= (int)th) ty = (int)th - 1;
                    const uint8_t *tp = tex_rgba + ((size_t)ty * tw + (size_t)tx) * 4u;
                    r *= (float)tp[0] / 255.0f;
                    g *= (float)tp[1] / 255.0f;
                    b *= (float)tp[2] / 255.0f;
                    a *= (float)tp[3] / 255.0f;
                }
                cpu_apply_fog(&r, &g, &b, z, fog);
                r = clamp01f(r);
                g = clamp01f(g);
                b = clamp01f(b);
                a = clamp01f(a);
                uint8_t *d = out + idx * 4u;
                if (blend) {
                    double sa = (double)a;
                    d[0] = round_to_u8((double)r * 255.0 * sa + (double)d[0] * (1.0 - sa));
                    d[1] = round_to_u8((double)g * 255.0 * sa + (double)d[1] * (1.0 - sa));
                    d[2] = round_to_u8((double)b * 255.0 * sa + (double)d[2] * (1.0 - sa));
                    d[3] = round_to_u8((double)a * 255.0 + (double)d[3] * (1.0 - sa));
                } else {
                    d[0] = round_to_u8((double)r * 255.0);
                    d[1] = round_to_u8((double)g * 255.0);
                    d[2] = round_to_u8((double)b * 255.0);
                    d[3] = round_to_u8((double)a * 255.0);
                }
                depth[idx] = z;
            }
        }
    }
}

static int cpu_render_3d_fog_cull(
    uint8_t *out, uint32_t w, uint32_t h, uint32_t clear_rgba,
    const dust_gpu_vertex_3d *verts, size_t vcount,
    const uint8_t *tex_rgba, uint32_t tw, uint32_t th, int blend,
    const dust_gpu_fog *fog, uint32_t cull_mode
) {
    float *depth = malloc((size_t)w * h * sizeof(float));
    if (!depth) return -1;
    uint8_t cl[4] = {
        (uint8_t)(clear_rgba >> 24), (uint8_t)(clear_rgba >> 16),
        (uint8_t)(clear_rgba >> 8), (uint8_t)clear_rgba,
    };
    for (size_t i = 0; i < (size_t)w * h; i++) {
        memcpy(out + i * 4u, cl, 4u);
        depth[i] = 1.0f;
    }
    cpu_raster_3d(out, depth, w, h, verts, vcount, tex_rgba, tw, th,
                  blend, fog, cull_mode);
    free(depth);
    return 0;
}

static int cpu_render_3d_fog(
    uint8_t *out, uint32_t w, uint32_t h, uint32_t clear_rgba,
    const dust_gpu_vertex_3d *verts, size_t vcount,
    const uint8_t *tex_rgba, uint32_t tw, uint32_t th, int blend,
    const dust_gpu_fog *fog
) {
    return cpu_render_3d_fog_cull(
        out, w, h, clear_rgba, verts, vcount, tex_rgba, tw, th, blend,
        fog, DUST_GPU_CULL_NONE);
}

static int cpu_render_3d_cull(
    uint8_t *out, uint32_t w, uint32_t h, uint32_t clear_rgba,
    const dust_gpu_vertex_3d *verts, size_t vcount,
    const uint8_t *tex_rgba, uint32_t tw, uint32_t th, int blend,
    uint32_t cull_mode
) {
    return cpu_render_3d_fog_cull(
        out, w, h, clear_rgba, verts, vcount, tex_rgba, tw, th, blend,
        NULL, cull_mode);
}

static int cpu_render_3d(
    uint8_t *out, uint32_t w, uint32_t h, uint32_t clear_rgba,
    const dust_gpu_vertex_3d *verts, size_t vcount,
    const uint8_t *tex_rgba, uint32_t tw, uint32_t th, int blend
) {
    return cpu_render_3d_fog(
        out, w, h, clear_rgba, verts, vcount, tex_rgba, tw, th, blend, NULL);
}

static int compare_masked_polygon(
    const char *name, const uint8_t *got, const uint8_t *want,
    uint32_t w, uint32_t h, const float *qx, const float *qy, int nverts,
    float margin, int tolerance, uint32_t clear_rgba, dust_gpu_handle gpu
) {
    double area2 = 0.0;
    for (int i = 0; i < nverts; i++) {
        int j = (i + 1) % nverts;
        area2 += (double)qx[i] * qy[j] - (double)qx[j] * qy[i];
    }
    double sign = area2 >= 0.0 ? 1.0 : -1.0;
    uint8_t cl[4] = {
        (uint8_t)(clear_rgba >> 24), (uint8_t)(clear_rgba >> 16),
        (uint8_t)(clear_rgba >> 8), (uint8_t)clear_rgba,
    };
    int inside = 0, outside = 0, skipped = 0;
    for (uint32_t y = 0; y < h; y++) {
        for (uint32_t x = 0; x < w; x++) {
            double px = (double)x + 0.5;
            double py = (double)y + 0.5;
            double min_d = 1e30;
            for (int i = 0; i < nverts; i++) {
                int j = (i + 1) % nverts;
                double ex = (double)qx[j] - qx[i];
                double ey = (double)qy[j] - qy[i];
                double len = sqrt(ex * ex + ey * ey);
                if (len < 1e-9) continue;
                double cross = ex * (py - qy[i]) - ey * (px - qx[i]);
                double d = sign * cross / len;
                if (d < min_d) min_d = d;
            }
            if (min_d > -(double)margin && min_d < (double)margin) {
                skipped++;
                continue;
            }
            int is_in = min_d > 0.0;
            if (is_in) inside++; else outside++;
            size_t off = ((size_t)y * w + x) * 4u;
            const uint8_t *ref = is_in ? want + off : cl;
            for (int c = 0; c < 4; c++) {
                int diff = (int)got[off + (size_t)c] - (int)ref[c];
                if (diff < 0) diff = -diff;
                if (diff > tolerance) {
                    fprintf(stderr,
                            "FAIL: 3D %s pixel (%u,%u) channel %d got %u want %u tol %d (%s)\n",
                            name, x, y, c, (unsigned)got[off + (size_t)c],
                            (unsigned)ref[c], tolerance, dust_gpu_last_error(gpu));
                    return 1;
                }
            }
        }
    }
    if (inside == 0 || outside == 0) {
        fprintf(stderr, "FAIL: 3D %s mask had %d interior / %d exterior pixels\n",
                name, inside, outside);
        return 1;
    }
    printf("PASS 3D %s (interior %d, exterior %d, edge-skipped %d, tol %d)\n",
           name, inside, outside, skipped, tolerance);
    return 0;
}

static void make_tex3d(uint8_t *tex, uint32_t tw, uint32_t th) {
    for (uint32_t y = 0; y < th; y++) {
        for (uint32_t x = 0; x < tw; x++) {
            uint8_t *p = tex + ((size_t)y * tw + x) * 4u;
            p[0] = (uint8_t)(x * 16u + 8u);
            p[1] = (uint8_t)(y * 16u + 8u);
            p[2] = (uint8_t)((x * 37u + y * 53u + 11u) & 0xFFu);
            p[3] = 255u;
        }
    }
}

static int test_render_3d(dust_gpu_handle gpu) {
    const uint32_t W = 256u;
    const uint32_t H = 192u;
    const size_t pixels = (size_t)W * H;
    const uint32_t clear = 0x101820FFu;
    int failed = 0;
    uint8_t *got = malloc(pixels * 4u);
    uint8_t *exp = malloc(pixels * 4u);
    uint8_t *exp_swap = malloc(pixels * 4u);
    if (!got || !exp || !exp_swap) {
        free(got);
        free(exp);
        free(exp_swap);
        fprintf(stderr, "FAIL: 3D out of memory\n");
        return 1;
    }
    float ortho[4][4];
    ortho_pixel_matrix(ortho, (float)W, (float)H);

    // Clear-only draw.
    if (dust_gpu_render_3d(
            gpu, NULL, 0u, NULL, 0u, 0u, 0u, DUST_GPU_PIXEL_RGBA8,
            0u, clear, got, pixels * 4u, W, H, DUST_GPU_PIXEL_RGBA8) != 0) {
        failed |= fail("3D clear only", gpu);
    } else {
        uint8_t cl[4] = {
            (uint8_t)(clear >> 24), (uint8_t)(clear >> 16),
            (uint8_t)(clear >> 8), (uint8_t)clear,
        };
        for (size_t i = 0; i < pixels; i++) memcpy(exp + i * 4u, cl, 4u);
        failed |= compare_exact("3D clear only", got, exp, W, H, gpu);
    }

    // Solid axis-aligned quad via CPU ortho MVP, RGBA and BGRA output.
    dust_gpu_vertex_3d quad[6];
    size_t nquad = 0;
    const float qcol[4] = { 255.0f / 255.0f, 128.0f / 255.0f, 64.0f / 255.0f, 1.0f };
    push_quad(quad, &nquad, ortho, 16.0f, 16.0f, 96.0f, 80.0f, 0.5f, qcol, 0, 0, 1, 1);
    if (dust_gpu_render_3d(
            gpu, quad, nquad, NULL, 0u, 0u, 0u, DUST_GPU_PIXEL_RGBA8,
            0u, clear, got, pixels * 4u, W, H, DUST_GPU_PIXEL_RGBA8) != 0) {
        failed |= fail("3D solid quad RGBA", gpu);
    } else {
        if (cpu_render_3d(exp, W, H, clear, quad, nquad, NULL, 0u, 0u, 0) != 0) {
            fprintf(stderr, "FAIL: 3D solid quad CPU reference OOM\n");
            failed = 1;
        } else {
            failed |= compare_exact("3D solid quad ortho RGBA", got, exp, W, H, gpu);
        }
    }
    if (dust_gpu_render_3d(
            gpu, quad, nquad, NULL, 0u, 0u, 0u, DUST_GPU_PIXEL_RGBA8,
            0u, clear, got, pixels * 4u, W, H, DUST_GPU_PIXEL_BGRA8) != 0) {
        failed |= fail("3D solid quad BGRA", gpu);
    } else {
        cpu_render_3d(exp, W, H, clear, quad, nquad, NULL, 0u, 0u, 0);
        rgba_to_bgra(exp, exp_swap, pixels);
        failed |= compare_exact("3D solid quad ortho BGRA", got, exp_swap, W, H, gpu);
    }

    // Solid right triangle: compare interior/exterior away from diagonal edges.
    dust_gpu_vertex_3d tri[3];
    tri[0] = make_vertex(ortho, 64.0f, 96.0f, 0.4f,
                         255.0f / 255.0f, 200.0f / 255.0f, 30.0f / 255.0f, 1.0f, 0.0f, 0.0f);
    tri[1] = make_vertex(ortho, 192.0f, 96.0f, 0.4f,
                         255.0f / 255.0f, 200.0f / 255.0f, 30.0f / 255.0f, 1.0f, 1.0f, 0.0f);
    tri[2] = make_vertex(ortho, 64.0f, 176.0f, 0.4f,
                         255.0f / 255.0f, 200.0f / 255.0f, 30.0f / 255.0f, 1.0f, 0.0f, 1.0f);
    if (dust_gpu_render_3d(
            gpu, tri, 3u, NULL, 0u, 0u, 0u, DUST_GPU_PIXEL_RGBA8,
            0u, clear, got, pixels * 4u, W, H, DUST_GPU_PIXEL_RGBA8) != 0) {
        failed |= fail("3D solid triangle", gpu);
    } else {
        cpu_render_3d(exp, W, H, clear, tri, 3u, NULL, 0u, 0u, 0);
        float qx[3], qy[3];
        for (int i = 0; i < 3; i++) clip_to_screen(&tri[i], (float)W, (float)H, &qx[i], &qy[i]);
        failed |= compare_masked_polygon(
            "solid triangle ortho", got, exp, W, H, qx, qy, 3,
            1.5f, 0, clear, gpu);
    }

    // Textured quad, nearest scaling 16x16 -> 32x32, RGBA and BGRA.
    uint8_t tex[16u * 16u * 4u];
    uint8_t tex_bgra[16u * 16u * 4u];
    make_tex3d(tex, 16u, 16u);
    rgba_to_bgra(tex, tex_bgra, 16u * 16u);
    const float white[4] = { 1.0f, 1.0f, 1.0f, 1.0f };
    dust_gpu_vertex_3d tquad[6];
    size_t ntquad = 0;
    push_quad(tquad, &ntquad, ortho, 40.0f, 30.0f, 72.0f, 62.0f, 0.5f,
              white, 0.0f, 0.0f, 1.0f, 1.0f);
    if (dust_gpu_render_3d(
            gpu, tquad, ntquad, tex, sizeof(tex), 16u, 16u, DUST_GPU_PIXEL_RGBA8,
            0u, clear, got, pixels * 4u, W, H, DUST_GPU_PIXEL_RGBA8) != 0) {
        failed |= fail("3D textured quad RGBA", gpu);
    } else {
        cpu_render_3d(exp, W, H, clear, tquad, ntquad, tex, 16u, 16u, 0);
        failed |= compare_exact("3D textured quad nearest RGBA", got, exp, W, H, gpu);
    }
    if (dust_gpu_render_3d(
            gpu, tquad, ntquad, tex_bgra, sizeof(tex_bgra), 16u, 16u, DUST_GPU_PIXEL_BGRA8,
            0u, clear, got, pixels * 4u, W, H, DUST_GPU_PIXEL_BGRA8) != 0) {
        failed |= fail("3D textured quad BGRA", gpu);
    } else {
        cpu_render_3d(exp, W, H, clear, tquad, ntquad, tex, 16u, 16u, 0);
        rgba_to_bgra(exp, exp_swap, pixels);
        failed |= compare_exact("3D textured quad nearest BGRA", got, exp_swap, W, H, gpu);
    }

    // Depth test: near quad occludes far quad in either draw order.
    dust_gpu_vertex_3d dfar[6];
    dust_gpu_vertex_3d dnear[6];
    dust_gpu_vertex_3d dfar_first[12];
    dust_gpu_vertex_3d dnear_first[12];
    size_t ntmp = 0, nfar = 0, nnear = 0;
    const float far_col[4] = { 64.0f / 255.0f, 160.0f / 255.0f, 255.0f / 255.0f, 1.0f };
    const float near_col[4] = { 255.0f / 255.0f, 96.0f / 255.0f, 32.0f / 255.0f, 1.0f };
    push_quad(dfar, &ntmp, ortho, 24.0f, 24.0f, 200.0f, 150.0f, 0.75f,
              far_col, 0, 0, 1, 1);
    nfar += ntmp;
    memcpy(dfar_first, dfar, nfar * sizeof(*dfar));
    ntmp = 0;
    push_quad(dnear, &ntmp, ortho, 72.0f, 56.0f, 152.0f, 120.0f, 0.25f,
              near_col, 0, 0, 1, 1);
    nnear += ntmp;
    memcpy(dfar_first + nfar, dnear, nnear * sizeof(*dnear));
    memcpy(dnear_first, dnear, nnear * sizeof(*dnear));
    memcpy(dnear_first + nnear, dfar, nfar * sizeof(*dfar));
    if (dust_gpu_render_3d(
            gpu, dfar_first, nfar + nnear, NULL, 0u, 0u, 0u, DUST_GPU_PIXEL_RGBA8,
            0u, clear, got, pixels * 4u, W, H, DUST_GPU_PIXEL_RGBA8) != 0) {
        failed |= fail("3D depth far-first", gpu);
    } else {
        cpu_render_3d(exp, W, H, clear, dfar_first, nfar + nnear, NULL, 0u, 0u, 0);
        failed |= compare_exact("3D depth far-then-near", got, exp, W, H, gpu);
    }
    if (dust_gpu_render_3d(
            gpu, dnear_first, nfar + nnear, NULL, 0u, 0u, 0u, DUST_GPU_PIXEL_RGBA8,
            0u, clear, got, pixels * 4u, W, H, DUST_GPU_PIXEL_RGBA8) != 0) {
        failed |= fail("3D depth near-first", gpu);
    } else {
        cpu_render_3d(exp, W, H, clear, dnear_first, nfar + nnear, NULL, 0u, 0u, 0);
        failed |= compare_exact("3D depth near-then-far", got, exp, W, H, gpu);
    }

    // Alpha blending (SrcAlpha/OneMinusSrcAlpha) and opaque flag.
    dust_gpu_vertex_3d bverts[12];
    size_t nb = 0;
    const float bg_col[4] = { 32.0f / 255.0f, 64.0f / 255.0f, 96.0f / 255.0f, 1.0f };
    const float fg_col[4] = { 200.0f / 255.0f, 100.0f / 255.0f, 50.0f / 255.0f, 128.0f / 255.0f };
    push_quad(bverts, &nb, ortho, 16.0f, 16.0f, 112.0f, 96.0f, 0.8f, bg_col, 0, 0, 1, 1);
    push_quad(bverts, &nb, ortho, 48.0f, 40.0f, 96.0f, 80.0f, 0.3f, fg_col, 0, 0, 1, 1);
    if (dust_gpu_render_3d(
            gpu, bverts, nb, NULL, 0u, 0u, 0u, DUST_GPU_PIXEL_RGBA8,
            1u, clear, got, pixels * 4u, W, H, DUST_GPU_PIXEL_RGBA8) != 0) {
        failed |= fail("3D alpha blend", gpu);
    } else {
        cpu_render_3d(exp, W, H, clear, bverts, nb, NULL, 0u, 0u, 1);
        failed |= compare_tolerance("3D alpha blend", got, exp, W, H, 1, gpu);
    }
    dust_gpu_vertex_3d overts[6];
    size_t no = 0;
    push_quad(overts, &no, ortho, 30.0f, 30.0f, 90.0f, 80.0f, 0.5f, fg_col, 0, 0, 1, 1);
    if (dust_gpu_render_3d(
            gpu, overts, no, NULL, 0u, 0u, 0u, DUST_GPU_PIXEL_RGBA8,
            0u, clear, got, pixels * 4u, W, H, DUST_GPU_PIXEL_RGBA8) != 0) {
        failed |= fail("3D opaque alpha passthrough", gpu);
    } else {
        cpu_render_3d(exp, W, H, clear, overts, no, NULL, 0u, 0u, 0);
        failed |= compare_exact("3D opaque alpha passthrough", got, exp, W, H, gpu);
    }

    // Perspective trapezoid from CPU MVP with varying w and color gradient:
    // mask out edge pixels within 2 px and allow +-2 UNORM8 interpolation drift.
    const float persp[4][4] = {
        { 1.0f, 0.0f, 0.0f, 0.0f },
        { 0.0f, 1.0f, 0.0f, 0.0f },
        { 0.0f, 0.0f, 0.4f, 0.1f },
        { 0.0f, 0.0f, 1.0f, 0.0f },
    };
    const float wc[4][3] = {
        { -3.2f, 2.0f, 4.0f },
        { 3.2f, 2.0f, 4.0f },
        { 0.5f, -0.75f, 1.0f },
        { -0.5f, -0.75f, 1.0f },
    };
    const float pc[4][4] = {
        { 1.0f, 0.0f, 0.0f, 1.0f },
        { 0.0f, 1.0f, 0.0f, 1.0f },
        { 0.0f, 0.0f, 1.0f, 1.0f },
        { 1.0f, 1.0f, 0.0f, 1.0f },
    };
    dust_gpu_vertex_3d pquad[6];
    dust_gpu_vertex_3d corners[4];
    for (int i = 0; i < 4; i++) {
        corners[i] = make_vertex(
            persp, wc[i][0], wc[i][1], wc[i][2],
            pc[i][0], pc[i][1], pc[i][2], pc[i][3],
            (i == 1 || i == 2) ? 1.0f : 0.0f,
            (i >= 2) ? 1.0f : 0.0f);
    }
    pquad[0] = corners[0];
    pquad[1] = corners[1];
    pquad[2] = corners[3];
    pquad[3] = corners[1];
    pquad[4] = corners[2];
    pquad[5] = corners[3];
    if (dust_gpu_render_3d(
            gpu, pquad, 6u, NULL, 0u, 0u, 0u, DUST_GPU_PIXEL_RGBA8,
            0u, clear, got, pixels * 4u, W, H, DUST_GPU_PIXEL_RGBA8) != 0) {
        failed |= fail("3D perspective trapezoid", gpu);
    } else {
        cpu_render_3d(exp, W, H, clear, pquad, 6u, NULL, 0u, 0u, 0);
        float qx[4], qy[4];
        for (int i = 0; i < 4; i++) clip_to_screen(&corners[i], (float)W, (float)H, &qx[i], &qy[i]);
        failed |= compare_masked_polygon(
            "perspective trapezoid gradient", got, exp, W, H, qx, qy, 4,
            2.0f, 2, clear, gpu);
    }

    // Invalid input rejection.
    struct {
        const char *name;
        dust_gpu_vertex_3d *verts;
        size_t count;
        const uint8_t *tex;
        size_t tlen;
        uint32_t tw;
        uint32_t th;
        uint32_t blend;
        uint8_t *dst;
        size_t dlen;
        uint32_t dw;
        uint32_t dh;
        dust_gpu_pixel_format fmt;
    } bad[] = {
        { "odd vertex count", quad, 2u, NULL, 0u, 0u, 0u, 0u, got, pixels * 4u, W, H, DUST_GPU_PIXEL_RGBA8 },
        { "null vertices", NULL, 3u, NULL, 0u, 0u, 0u, 0u, got, pixels * 4u, W, H, DUST_GPU_PIXEL_RGBA8 },
        { "null dst", quad, 6u, NULL, 0u, 0u, 0u, 0u, NULL, pixels * 4u, W, H, DUST_GPU_PIXEL_RGBA8 },
        { "zero dst width", quad, 6u, NULL, 0u, 0u, 0u, 0u, got, pixels * 4u, 0u, H, DUST_GPU_PIXEL_RGBA8 },
        { "short dst", quad, 6u, NULL, 0u, 0u, 0u, 0u, got, pixels * 4u - 4u, W, H, DUST_GPU_PIXEL_RGBA8 },
        { "bad dst format", quad, 6u, NULL, 0u, 0u, 0u, 0u, got, pixels * 4u, W, H, (dust_gpu_pixel_format)7 },
        { "bad blend mode", quad, 6u, NULL, 0u, 0u, 0u, 2u, got, pixels * 4u, W, H, DUST_GPU_PIXEL_RGBA8 },
        { "half texture dims", tquad, 6u, tex, sizeof(tex), 16u, 0u, 0u, got, pixels * 4u, W, H, DUST_GPU_PIXEL_RGBA8 },
        { "short texture", tquad, 6u, tex, 16u, 16u, 16u, 0u, got, pixels * 4u, W, H, DUST_GPU_PIXEL_RGBA8 },
        { "null texture", tquad, 6u, NULL, 0u, 16u, 16u, 0u, got, pixels * 4u, W, H, DUST_GPU_PIXEL_RGBA8 },
    };
    for (size_t i = 0; i < sizeof(bad) / sizeof(bad[0]); i++) {
        int rc = dust_gpu_render_3d(
            gpu, bad[i].verts, bad[i].count, bad[i].tex, bad[i].tlen,
            bad[i].tw, bad[i].th, DUST_GPU_PIXEL_RGBA8, bad[i].blend,
            clear, bad[i].dst, bad[i].dlen, bad[i].dw, bad[i].dh, bad[i].fmt);
        if (rc == 0) {
            fprintf(stderr, "FAIL: 3D accepted %s\n", bad[i].name);
            failed = 1;
        }
    }

    free(got);
    free(exp);
    free(exp_swap);
    return failed;
}

/* ---- 3D paletted texture CPU reference and pixel-diff gate ---- */

static const uint8_t PAL3D_EVEN5[16] = {
    0u, 1u, 2u, 3u, 8u, 9u, 10u, 11u,
    16u, 17u, 18u, 19u, 24u, 25u, 26u, 27u,
};

static void gen_pal3d_palette(uint16_t *palette) {
    for (uint32_t i = 0; i < 256u; i++) {
        uint32_t r5 = PAL3D_EVEN5[i & 15u];
        uint32_t g5 = PAL3D_EVEN5[(i >> 4u) & 15u];
        uint32_t b5 = PAL3D_EVEN5[(i * 5u + 7u) & 15u];
        palette[i] = (uint16_t)(r5 | (g5 << 5u) | (b5 << 10u));
    }
    // Index 0 is discarded; make every bank's slot 0 an obvious non-black
    // gray so accidentally sampling it is visible against the clear color.
    for (uint32_t bank = 0; bank < 16u; bank++) {
        palette[bank * 16u] = 0x6F7Bu;
    }
}

static void pal3d_set_pixel(
    uint8_t *data, uint32_t tw, uint32_t bpp, uint32_t x, uint32_t y, uint8_t idx
) {
    if (bpp == 8u) {
        data[(size_t)y * tw + x] = idx;
    } else {
        size_t row = ((size_t)tw + 1u) / 2u;
        size_t off = (size_t)y * row + (x >> 1u);
        if (x & 1u) {
            data[off] = (uint8_t)((data[off] & 0x0Fu) | (idx << 4u));
        } else {
            data[off] = (uint8_t)((data[off] & 0xF0u) | (idx & 0x0Fu));
        }
    }
}

static void gen_pal3d_texture(uint8_t *data, uint32_t tw, uint32_t th, uint32_t bpp) {
    uint32_t row = bpp == 8u ? tw : (tw + 1u) / 2u;
    for (size_t i = 0; i < (size_t)row * th; i++) {
        data[i] = (uint8_t)(test_rng() & 0xFFu);
    }
    pal3d_set_pixel(data, tw, bpp, 0u, 0u, 0u);
    if (tw > 1u && th > 1u) pal3d_set_pixel(data, tw, bpp, 1u, 1u, 0u);
    if (tw > 3u && th > 3u) {
        pal3d_set_pixel(data, tw, bpp, 2u, 2u, 0u);
        pal3d_set_pixel(data, tw, bpp, 3u, 2u, 0u);
        pal3d_set_pixel(data, tw, bpp, 2u, 3u, 0u);
    }
}

static int cpu_render_3d_paletted_cull(
    uint8_t *out, uint32_t w, uint32_t h, uint32_t clear_rgba,
    const dust_gpu_vertex_3d *verts, size_t vcount,
    const uint8_t *tex_data, uint32_t tw, uint32_t th, uint32_t bpp,
    const uint16_t *palette, uint32_t bank, uint32_t tex_wrap, int blend,
    const dust_gpu_fog *fog, uint32_t cull_mode
) {
    float *depth = malloc((size_t)w * h * sizeof(float));
    if (!depth) return -1;
    uint8_t cl[4] = {
        (uint8_t)(clear_rgba >> 24), (uint8_t)(clear_rgba >> 16),
        (uint8_t)(clear_rgba >> 8), (uint8_t)clear_rgba,
    };
    for (size_t i = 0; i < (size_t)w * h; i++) {
        memcpy(out + i * 4u, cl, 4u);
        depth[i] = 1.0f;
    }
    size_t row_bytes = bpp == 8u ? tw : ((size_t)tw + 1u) / 2u;
    for (size_t t = 0; t + 2u < vcount; t += 3u) {
        const dust_gpu_vertex_3d *tv[3] = { &verts[t], &verts[t + 1], &verts[t + 2] };
        float sx[3], sy[3], sz[3], iw[3];
        float cr[3], cg[3], cb[3], ca[3], tu[3], tvv[3];
        for (int i = 0; i < 3; i++) {
            const dust_gpu_vertex_3d *v = tv[i];
            float invw = 1.0f / v->w;
            iw[i] = invw;
            sz[i] = v->z * invw;
            sx[i] = (v->x * invw * 0.5f + 0.5f) * (float)w;
            sy[i] = (0.5f - v->y * invw * 0.5f) * (float)h;
            cr[i] = v->r;
            cg[i] = v->g;
            cb[i] = v->b;
            ca[i] = v->a;
            tu[i] = v->u;
            tvv[i] = v->v;
        }
        float area = (sx[1] - sx[0]) * (sy[2] - sy[0]) -
                     (sy[1] - sy[0]) * (sx[2] - sx[0]);
        if (fabsf(area) < 1e-9f) continue;
        if (cpu_triangle_culled(area, cull_mode)) continue;
        for (uint32_t py = 0; py < h; py++) {
            for (uint32_t px = 0; px < w; px++) {
                float fx = (float)px + 0.5f;
                float fy = (float)py + 0.5f;
                float l0 = ((sx[1] - fx) * (sy[2] - fy) -
                            (sy[1] - fy) * (sx[2] - fx)) / area;
                float l1 = ((sx[2] - fx) * (sy[0] - fy) -
                            (sy[2] - fy) * (sx[0] - fx)) / area;
                float l2 = 1.0f - l0 - l1;
                if (l0 < 0.0f || l1 < 0.0f || l2 < 0.0f) continue;
                float z = l0 * sz[0] + l1 * sz[1] + l2 * sz[2];
                size_t idx_px = (size_t)py * w + px;
                if (!(z < depth[idx_px])) continue;
                float p0 = l0 * iw[0];
                float p1 = l1 * iw[1];
                float p2 = l2 * iw[2];
                float psum = p0 + p1 + p2;
                if (psum == 0.0f) continue;
                float a0 = p0 / psum;
                float a1 = p1 / psum;
                float a2 = p2 / psum;
                float u = a0 * tu[0] + a1 * tu[1] + a2 * tu[2];
                float v = a0 * tvv[0] + a1 * tvv[1] + a2 * tvv[2];
                int32_t rx = (int32_t)floorf(u * (float)tw);
                int32_t ry = (int32_t)floorf(v * (float)th);
                int32_t ix, iy;
                if (tex_wrap) {
                    ix = rx % (int32_t)tw;
                    if (ix < 0) ix += (int32_t)tw;
                    iy = ry % (int32_t)th;
                    if (iy < 0) iy += (int32_t)th;
                } else {
                    ix = rx < 0 ? 0 : (rx >= (int32_t)tw ? (int32_t)tw - 1 : rx);
                    iy = ry < 0 ? 0 : (ry >= (int32_t)th ? (int32_t)th - 1 : ry);
                }
                uint32_t ci;
                if (bpp == 8u) {
                    ci = tex_data[(size_t)iy * tw + (size_t)ix];
                } else {
                    uint8_t byte = tex_data[(size_t)iy * row_bytes + ((size_t)ix >> 1u)];
                    ci = (ix & 1) ? (uint32_t)(byte >> 4u) : (uint32_t)(byte & 0x0Fu);
                }
                if (ci == 0u) continue;
                uint32_t pal_idx = bpp == 8u ? ci : bank * 16u + ci;
                uint8_t pr, pg, pb;
                decode_bgr555(palette[pal_idx], &pr, &pg, &pb);
                float r = (float)pr / 255.0f;
                float g = (float)pg / 255.0f;
                float b = (float)pb / 255.0f;
                float a = 1.0f;
                r = a0 * cr[0] * r + a1 * cr[1] * r + a2 * cr[2] * r;
                g = a0 * cg[0] * g + a1 * cg[1] * g + a2 * cg[2] * g;
                b = a0 * cb[0] * b + a1 * cb[1] * b + a2 * cb[2] * b;
                a = a0 * ca[0] + a1 * ca[1] + a2 * ca[2];
                cpu_apply_fog(&r, &g, &b, z, fog);
                r = clamp01f(r);
                g = clamp01f(g);
                b = clamp01f(b);
                a = clamp01f(a);
                uint8_t *d = out + idx_px * 4u;
                if (blend) {
                    double sa = (double)a;
                    d[0] = round_to_u8((double)r * 255.0 * sa + (double)d[0] * (1.0 - sa));
                    d[1] = round_to_u8((double)g * 255.0 * sa + (double)d[1] * (1.0 - sa));
                    d[2] = round_to_u8((double)b * 255.0 * sa + (double)d[2] * (1.0 - sa));
                    d[3] = round_to_u8((double)a * 255.0 + (double)d[3] * (1.0 - sa));
                } else {
                    d[0] = round_to_u8((double)r * 255.0);
                    d[1] = round_to_u8((double)g * 255.0);
                    d[2] = round_to_u8((double)b * 255.0);
                    d[3] = round_to_u8((double)a * 255.0);
                }
                depth[idx_px] = z;
            }
        }
    }
    free(depth);
    return 0;
}

static int cpu_render_3d_paletted(
    uint8_t *out, uint32_t w, uint32_t h, uint32_t clear_rgba,
    const dust_gpu_vertex_3d *verts, size_t vcount,
    const uint8_t *tex_data, uint32_t tw, uint32_t th, uint32_t bpp,
    const uint16_t *palette, uint32_t bank, uint32_t tex_wrap, int blend,
    const dust_gpu_fog *fog
) {
    return cpu_render_3d_paletted_cull(
        out, w, h, clear_rgba, verts, vcount, tex_data, tw, th, bpp,
        palette, bank, tex_wrap, blend, fog, DUST_GPU_CULL_NONE);
}

static int run_pal_case(
    dust_gpu_handle gpu, const char *name,
    const dust_gpu_vertex_3d *verts, size_t vcount,
    const uint8_t *tex, size_t tlen, uint32_t tw, uint32_t th, uint32_t bpp,
    const uint16_t *palette, uint32_t bank, uint32_t wrap, uint32_t blend,
    uint32_t clear, uint32_t dst_w, uint32_t dst_h, int dst_bgra, int tolerance
) {
    size_t pixels = (size_t)dst_w * dst_h;
    uint8_t *got = malloc(pixels * 4u);
    uint8_t *exp = malloc(pixels * 4u);
    uint8_t *exp_swap = malloc(pixels * 4u);
    if (!got || !exp || !exp_swap) {
        free(got);
        free(exp);
        free(exp_swap);
        fprintf(stderr, "FAIL: %s out of memory\n", name);
        return 1;
    }
    if (cpu_render_3d_paletted(
            exp, dst_w, dst_h, clear, verts, vcount,
            tex, tw, th, bpp, palette, bank, wrap, blend ? 1 : 0, NULL) != 0) {
        free(got);
        free(exp);
        free(exp_swap);
        fprintf(stderr, "FAIL: %s CPU reference OOM\n", name);
        return 1;
    }
    const uint8_t *want = exp;
    if (dst_bgra) {
        rgba_to_bgra(exp, exp_swap, pixels);
        want = exp_swap;
    }
    int rc = dust_gpu_render_3d_paletted(
        gpu, verts, vcount, tex, tlen, tw, th, bpp, palette, 256u,
        bank, wrap, blend, clear, got, pixels * 4u, dst_w, dst_h,
        dst_bgra ? DUST_GPU_PIXEL_BGRA8 : DUST_GPU_PIXEL_RGBA8);
    int failed;
    if (rc != 0) {
        failed = fail(name, gpu);
    } else if (tolerance > 0) {
        failed = compare_tolerance(name, got, want, dst_w, dst_h, tolerance, gpu);
    } else {
        failed = compare_exact(name, got, want, dst_w, dst_h, gpu);
    }
    if (!failed) {
        uint8_t cl[4] = {
            (uint8_t)(clear >> 24), (uint8_t)(clear >> 16),
            (uint8_t)(clear >> 8), (uint8_t)clear,
        };
        size_t shown = 0;
        for (size_t i = 0; i < pixels; i++) {
            if (memcmp(want + i * 4u, cl, 4u) == 0) shown++;
        }
        printf("PASS 3D paletted %s (clear-visible pixels %zu/%zu, tol %d)\n",
               name, shown, pixels, tolerance);
    }
    free(got);
    free(exp);
    free(exp_swap);
    return failed;
}

static int uv_near_pal_boundary(
    const dust_gpu_vertex_3d *tri, float w, float h,
    float px, float py, uint32_t tw, uint32_t th, float eps_texels
) {
    float sx[3], sy[3], iw[3], tu[3], tv[3];
    for (int i = 0; i < 3; i++) {
        float invw = 1.0f / tri[i].w;
        iw[i] = invw;
        sx[i] = (tri[i].x * invw * 0.5f + 0.5f) * w;
        sy[i] = (0.5f - tri[i].y * invw * 0.5f) * h;
        tu[i] = tri[i].u;
        tv[i] = tri[i].v;
    }
    float area = (sx[1] - sx[0]) * (sy[2] - sy[0]) -
                 (sy[1] - sy[0]) * (sx[2] - sx[0]);
    if (fabsf(area) < 1e-9f) return 0;
    float l0 = ((sx[1] - px) * (sy[2] - py) - (sy[1] - py) * (sx[2] - px)) / area;
    float l1 = ((sx[2] - px) * (sy[0] - py) - (sy[2] - py) * (sx[0] - px)) / area;
    float l2 = 1.0f - l0 - l1;
    if (l0 < 0.0f || l1 < 0.0f || l2 < 0.0f) return 0;
    float p0 = l0 * iw[0], p1 = l1 * iw[1], p2 = l2 * iw[2];
    float psum = p0 + p1 + p2;
    if (psum == 0.0f) return 0;
    float u = (p0 * tu[0] + p1 * tu[1] + p2 * tu[2]) / psum;
    float v = (p0 * tv[0] + p1 * tv[1] + p2 * tv[2]) / psum;
    float fx = u * (float)tw;
    float fy = v * (float)th;
    float du = fabsf(fx - roundf(fx));
    float dv = fabsf(fy - roundf(fy));
    return du < eps_texels || dv < eps_texels;
}

static int compare_masked_pal_perspective(
    const char *name, const uint8_t *got, const uint8_t *want,
    const dust_gpu_vertex_3d *verts, uint32_t w, uint32_t h,
    const float *qx, const float *qy, int nverts,
    uint32_t tw, uint32_t th, float margin, int tolerance,
    uint32_t clear_rgba, dust_gpu_handle gpu
) {
    double area2 = 0.0;
    for (int i = 0; i < nverts; i++) {
        int j = (i + 1) % nverts;
        area2 += (double)qx[i] * qy[j] - (double)qx[j] * qy[i];
    }
    double sign = area2 >= 0.0 ? 1.0 : -1.0;
    uint8_t cl[4] = {
        (uint8_t)(clear_rgba >> 24), (uint8_t)(clear_rgba >> 16),
        (uint8_t)(clear_rgba >> 8), (uint8_t)clear_rgba,
    };
    int inside = 0, outside = 0, skipped = 0;
    for (uint32_t y = 0; y < h; y++) {
        for (uint32_t x = 0; x < w; x++) {
            double px = (double)x + 0.5;
            double py = (double)y + 0.5;
            double min_d = 1e30;
            for (int i = 0; i < nverts; i++) {
                int j = (i + 1) % nverts;
                double ex = (double)qx[j] - qx[i];
                double ey = (double)qy[j] - qy[i];
                double len = sqrt(ex * ex + ey * ey);
                if (len < 1e-9) continue;
                double cross = ex * (py - qy[i]) - ey * (px - qx[i]);
                double d = sign * cross / len;
                if (d < min_d) min_d = d;
            }
            if (min_d > -(double)margin && min_d < (double)margin) {
                skipped++;
                continue;
            }
            int is_in = min_d > 0.0;
            if (is_in) {
                if (uv_near_pal_boundary(verts, (float)w, (float)h,
                                         (float)px, (float)py, tw, th, 0.05f) ||
                    uv_near_pal_boundary(verts + 3, (float)w, (float)h,
                                         (float)px, (float)py, tw, th, 0.05f)) {
                    skipped++;
                    continue;
                }
                inside++;
            } else {
                outside++;
            }
            size_t off = ((size_t)y * w + x) * 4u;
            const uint8_t *ref = is_in ? want + off : cl;
            for (int c = 0; c < 4; c++) {
                int diff = (int)got[off + (size_t)c] - (int)ref[c];
                if (diff < 0) diff = -diff;
                if (diff > tolerance) {
                    fprintf(stderr,
                            "FAIL: 3D paletted %s pixel (%u,%u) channel %d got %u want %u tol %d (%s)\n",
                            name, x, y, c, (unsigned)got[off + (size_t)c],
                            (unsigned)ref[c], tolerance, dust_gpu_last_error(gpu));
                    return 1;
                }
            }
        }
    }
    if (inside == 0 || outside == 0) {
        fprintf(stderr, "FAIL: 3D paletted %s mask had %d interior / %d exterior\n",
                name, inside, outside);
        return 1;
    }
    printf("PASS 3D paletted %s (interior %d, exterior %d, edge/texel-skipped %d, tol %d)\n",
           name, inside, outside, skipped, tolerance);
    return 0;
}

static int test_render_3d_paletted(dust_gpu_handle gpu) {
    const uint32_t W = 256u;
    const uint32_t H = 192u;
    const uint32_t clear = 0x101820FFu;
    int failed = 0;
    float ortho[4][4];
    ortho_pixel_matrix(ortho, (float)W, (float)H);

    uint16_t palette[256];
    gen_pal3d_palette(palette);

    uint8_t tex4[16u * 8u];
    uint8_t tex8[16u * 16u];
    test_rng_state = 0x9E3779B9u;
    gen_pal3d_texture(tex4, 16u, 16u, 4u);
    gen_pal3d_texture(tex8, 16u, 16u, 8u);
    const float white[4] = { 1.0f, 1.0f, 1.0f, 1.0f };

    // Clear-only paletted draw with valid inputs.
    failed |= run_pal_case(
        gpu, "clear only", NULL, 0u, tex4, sizeof(tex4), 16u, 16u, 4u,
        palette, 0u, DUST_GPU_3D_TEX_CLAMP, 0u, clear, W, H, 0, 0);

    // Axis-aligned 4bpp quad, palette bank 2, RGBA and BGRA exact.
    dust_gpu_vertex_3d q4[6];
    size_t nq4 = 0;
    push_quad(q4, &nq4, ortho, 40.0f, 30.0f, 72.0f, 62.0f, 0.5f,
              white, 0.0f, 0.0f, 1.0f, 1.0f);
    failed |= run_pal_case(
        gpu, "4bpp axis quad bank 2 RGBA", q4, nq4, tex4, sizeof(tex4),
        16u, 16u, 4u, palette, 2u, DUST_GPU_3D_TEX_CLAMP, 0u, clear,
        W, H, 0, 0);
    failed |= run_pal_case(
        gpu, "4bpp axis quad bank 2 BGRA", q4, nq4, tex4, sizeof(tex4),
        16u, 16u, 4u, palette, 2u, DUST_GPU_3D_TEX_CLAMP, 0u, clear,
        W, H, 1, 0);

    // Axis-aligned 8bpp quad with a nonzero bank (ignored for 8bpp), RGBA/BGRA.
    dust_gpu_vertex_3d q8[6];
    size_t nq8 = 0;
    push_quad(q8, &nq8, ortho, 72.0f, 48.0f, 104.0f, 80.0f, 0.5f,
              white, 0.0f, 0.0f, 1.0f, 1.0f);
    failed |= run_pal_case(
        gpu, "8bpp axis quad bank ignored RGBA", q8, nq8, tex8, sizeof(tex8),
        16u, 16u, 8u, palette, 7u, DUST_GPU_3D_TEX_CLAMP, 0u, clear,
        W, H, 0, 0);
    failed |= run_pal_case(
        gpu, "8bpp axis quad bank ignored BGRA", q8, nq8, tex8, sizeof(tex8),
        16u, 16u, 8u, palette, 7u, DUST_GPU_3D_TEX_CLAMP, 0u, clear,
        W, H, 1, 0);

    // 4bpp odd width (5x3) nibble order / packed row stride.
    uint8_t tex4odd[3u * 9u];
    gen_pal3d_texture(tex4odd, 5u, 3u, 4u);
    dust_gpu_vertex_3d qodd[6];
    size_t nqodd = 0;
    push_quad(qodd, &nqodd, ortho, 120.0f, 100.0f, 140.0f, 112.0f, 0.5f,
              white, 0.0f, 0.0f, 1.0f, 1.0f);
    failed |= run_pal_case(
        gpu, "4bpp odd 5x3 nibble order", qodd, nqodd, tex4odd, sizeof(tex4odd),
        5u, 3u, 4u, palette, 5u, DUST_GPU_3D_TEX_CLAMP, 0u, clear,
        W, H, 0, 0);

    // Hflip via texcoords (u 1 -> 0).
    dust_gpu_vertex_3d qhf[6];
    size_t nqhf = 0;
    push_quad(qhf, &nqhf, ortho, 40.0f, 96.0f, 72.0f, 128.0f, 0.5f,
              white, 1.0f, 0.0f, 0.0f, 1.0f);
    failed |= run_pal_case(
        gpu, "hflip via texcoords 4bpp", qhf, nqhf, tex4, sizeof(tex4),
        16u, 16u, 4u, palette, 1u, DUST_GPU_3D_TEX_CLAMP, 0u, clear,
        W, H, 0, 0);

    // Negative UV: clamp vs wrap.
    dust_gpu_vertex_3d qneg[6];
    size_t nqneg = 0;
    push_quad(qneg, &nqneg, ortho, 112.0f, 32.0f, 144.0f, 64.0f, 0.5f,
              white, -0.5f, -0.5f, 0.5f, 0.5f);
    failed |= run_pal_case(
        gpu, "negative UV clamp 8bpp", qneg, nqneg, tex8, sizeof(tex8),
        16u, 16u, 8u, palette, 0u, DUST_GPU_3D_TEX_CLAMP, 0u, clear,
        W, H, 0, 0);
    failed |= run_pal_case(
        gpu, "negative UV wrap 8bpp", qneg, nqneg, tex8, sizeof(tex8),
        16u, 16u, 8u, palette, 0u, DUST_GPU_3D_TEX_WRAP, 0u, clear,
        W, H, 0, 0);

    // Wrap/clamp at edges: uv 0..2 (repeat) vs -0.5..1.5 (edge stretch).
    dust_gpu_vertex_3d qwrap[6];
    size_t nqwrap = 0;
    push_quad(qwrap, &nqwrap, ortho, 160.0f, 96.0f, 192.0f, 128.0f, 0.5f,
              white, 0.0f, 0.0f, 2.0f, 2.0f);
    failed |= run_pal_case(
        gpu, "edge wrap 2x2 repeats 4bpp", qwrap, nqwrap, tex4, sizeof(tex4),
        16u, 16u, 4u, palette, 3u, DUST_GPU_3D_TEX_WRAP, 0u, clear,
        W, H, 0, 0);
    dust_gpu_vertex_3d qclamp[6];
    size_t nqclamp = 0;
    push_quad(qclamp, &nqclamp, ortho, 160.0f, 32.0f, 192.0f, 64.0f, 0.5f,
              white, -0.5f, -0.5f, 1.5f, 1.5f);
    failed |= run_pal_case(
        gpu, "edge clamp 8bpp", qclamp, nqclamp, tex8, sizeof(tex8),
        16u, 16u, 8u, palette, 0u, DUST_GPU_3D_TEX_CLAMP, 0u, clear,
        W, H, 0, 0);

    // Vertex color modulation (even palette channels keep 0.5 exact).
    dust_gpu_vertex_3d qmod[6];
    size_t nqmod = 0;
    const float modcol[4] = { 0.5f, 1.0f, 0.5f, 1.0f };
    push_quad(qmod, &nqmod, ortho, 16.0f, 128.0f, 48.0f, 160.0f, 0.5f,
              modcol, 0.0f, 0.0f, 1.0f, 1.0f);
    failed |= run_pal_case(
        gpu, "vertex color modulation 4bpp", qmod, nqmod, tex4, sizeof(tex4),
        16u, 16u, 4u, palette, 4u, DUST_GPU_3D_TEX_CLAMP, 0u, clear,
        W, H, 0, 0);

    // Blended pipeline with palette texture + fractional vertex alpha.
    dust_gpu_vertex_3d qblend[6];
    size_t nqblend = 0;
    const float blendcol[4] = { 1.0f, 0.5f, 0.5f, 128.0f / 255.0f };
    push_quad(qblend, &nqblend, ortho, 64.0f, 112.0f, 128.0f, 160.0f, 0.5f,
              blendcol, 0.0f, 0.0f, 1.0f, 1.0f);
    failed |= run_pal_case(
        gpu, "blended 4bpp index0 discard", qblend, nqblend, tex4, sizeof(tex4),
        16u, 16u, 4u, palette, 6u, DUST_GPU_3D_TEX_CLAMP, 1u, clear,
        W, H, 0, 1);

    // Depth-tested overlapping palette quads, far-first and near-first.
    dust_gpu_vertex_3d far_q[6], near_q[6], far_first[12], near_first[12];
    size_t ntmp = 0, nfar = 0, nnear = 0;
    push_quad(far_q, &ntmp, ortho, 24.0f, 24.0f, 136.0f, 104.0f, 0.75f,
              white, 0.0f, 0.0f, 1.0f, 1.0f);
    nfar = ntmp;
    ntmp = 0;
    push_quad(near_q, &ntmp, ortho, 72.0f, 48.0f, 152.0f, 120.0f, 0.25f,
              white, 0.0f, 0.25f, 1.0f, 0.75f);
    nnear = ntmp;
    memcpy(far_first, far_q, nfar * sizeof(*far_q));
    memcpy(far_first + nfar, near_q, nnear * sizeof(*near_q));
    memcpy(near_first, near_q, nnear * sizeof(*near_q));
    memcpy(near_first + nnear, far_q, nfar * sizeof(*far_q));
    failed |= run_pal_case(
        gpu, "depth far-then-near 4bpp", far_first, nfar + nnear,
        tex4, sizeof(tex4), 16u, 16u, 4u, palette, 2u,
        DUST_GPU_3D_TEX_CLAMP, 0u, clear, W, H, 0, 0);
    failed |= run_pal_case(
        gpu, "depth near-then-far 4bpp", near_first, nfar + nnear,
        tex4, sizeof(tex4), 16u, 16u, 4u, palette, 2u,
        DUST_GPU_3D_TEX_CLAMP, 0u, clear, W, H, 0, 0);

    // 256x384 target with 4bpp RGBA and 8bpp BGRA.
    const uint32_t TWH = 384u;
    float ortho_tall[4][4];
    ortho_pixel_matrix(ortho_tall, (float)W, (float)TWH);
    dust_gpu_vertex_3d qtall[6];
    size_t nqtall = 0;
    push_quad(qtall, &nqtall, ortho_tall, 48.0f, 200.0f, 112.0f, 264.0f, 0.5f,
              white, 0.0f, 0.0f, 1.0f, 1.0f);
    failed |= run_pal_case(
        gpu, "256x384 4bpp RGBA", qtall, nqtall, tex4, sizeof(tex4),
        16u, 16u, 4u, palette, 8u, DUST_GPU_3D_TEX_CLAMP, 0u, clear,
        W, TWH, 0, 0);
    failed |= run_pal_case(
        gpu, "256x384 8bpp BGRA", qtall, nqtall, tex8, sizeof(tex8),
        16u, 16u, 8u, palette, 0u, DUST_GPU_3D_TEX_CLAMP, 0u, clear,
        W, TWH, 1, 0);

    // Perspective trapezoid with paletted nearest texture; edge pixels and
    // pixels within 0.05 texel of a texel boundary are masked out.
    const float persp[4][4] = {
        { 1.0f, 0.0f, 0.0f, 0.0f },
        { 0.0f, 1.0f, 0.0f, 0.0f },
        { 0.0f, 0.0f, 0.4f, 0.1f },
        { 0.0f, 0.0f, 1.0f, 0.0f },
    };
    const float wc[4][3] = {
        { -3.2f, 2.0f, 4.0f },
        { 3.2f, 2.0f, 4.0f },
        { 0.5f, -0.75f, 1.0f },
        { -0.5f, -0.75f, 1.0f },
    };
    dust_gpu_vertex_3d pquad[6];
    dust_gpu_vertex_3d corners[4];
    for (int i = 0; i < 4; i++) {
        corners[i] = make_vertex(
            persp, wc[i][0], wc[i][1], wc[i][2],
            white[0], white[1], white[2], white[3],
            (i == 1 || i == 2) ? 1.0f : 0.0f,
            (i >= 2) ? 1.0f : 0.0f);
    }
    pquad[0] = corners[0];
    pquad[1] = corners[1];
    pquad[2] = corners[3];
    pquad[3] = corners[1];
    pquad[4] = corners[2];
    pquad[5] = corners[3];
    uint8_t tex4x4[8u * 4u];
    test_rng_state = 0xA5A5A5A5u;
    gen_pal3d_texture(tex4x4, 4u, 4u, 4u);
    {
        size_t pixels = (size_t)W * H;
        uint8_t *got = malloc(pixels * 4u);
        uint8_t *exp = malloc(pixels * 4u);
        if (!got || !exp) {
            fprintf(stderr, "FAIL: 3D paletted perspective OOM\n");
            failed = 1;
        } else {
            if (cpu_render_3d_paletted(
                    exp, W, H, clear, pquad, 6u, tex4x4, 4u, 4u, 4u,
                    palette, 1u, DUST_GPU_3D_TEX_CLAMP, 0, NULL) != 0) {
                fprintf(stderr, "FAIL: 3D paletted perspective CPU OOM\n");
                failed = 1;
            } else if (dust_gpu_render_3d_paletted(
                           gpu, pquad, 6u, tex4x4, sizeof(tex4x4), 4u, 4u, 4u,
                           palette, 256u, 1u, DUST_GPU_3D_TEX_CLAMP, 0u, clear,
                           got, pixels * 4u, W, H, DUST_GPU_PIXEL_RGBA8) != 0) {
                failed |= fail("3D paletted perspective", gpu);
            } else {
                float qx[4], qy[4];
                for (int i = 0; i < 4; i++) {
                    clip_to_screen(&corners[i], (float)W, (float)H, &qx[i], &qy[i]);
                }
                failed |= compare_masked_pal_perspective(
                    "perspective trapezoid 4bpp", got, exp, pquad, W, H,
                    qx, qy, 4, 4u, 4u, 2.0f, 0, clear, gpu);
            }
            free(got);
            free(exp);
        }
    }

    // Invalid input rejection.
    uint8_t *scratch = malloc((size_t)W * H * 4u);
    if (!scratch) {
        fprintf(stderr, "FAIL: 3D paletted invalid-input OOM\n");
        return 1;
    }
    struct {
        const char *name;
        const dust_gpu_vertex_3d *verts;
        size_t count;
        const uint8_t *tex;
        size_t tlen;
        uint32_t tw;
        uint32_t th;
        uint32_t bpp;
        const uint16_t *pal;
        size_t plen;
        uint32_t bank;
        uint32_t wrap;
        uint32_t blend;
        uint8_t *dst;
        size_t dlen;
        uint32_t dw;
        uint32_t dh;
        dust_gpu_pixel_format fmt;
    } bad[] = {
        { "odd vertex count", q4, 2u, tex4, sizeof(tex4), 16u, 16u, 4u, palette, 256u, 0u, DUST_GPU_3D_TEX_CLAMP, 0u, scratch, (size_t)W * H * 4u, W, H, DUST_GPU_PIXEL_RGBA8 },
        { "null vertices", NULL, 3u, tex4, sizeof(tex4), 16u, 16u, 4u, palette, 256u, 0u, DUST_GPU_3D_TEX_CLAMP, 0u, scratch, (size_t)W * H * 4u, W, H, DUST_GPU_PIXEL_RGBA8 },
        { "null dst", q4, 6u, tex4, sizeof(tex4), 16u, 16u, 4u, palette, 256u, 0u, DUST_GPU_3D_TEX_CLAMP, 0u, NULL, (size_t)W * H * 4u, W, H, DUST_GPU_PIXEL_RGBA8 },
        { "null texture", q4, 6u, NULL, 0u, 16u, 16u, 4u, palette, 256u, 0u, DUST_GPU_3D_TEX_CLAMP, 0u, scratch, (size_t)W * H * 4u, W, H, DUST_GPU_PIXEL_RGBA8 },
        { "null palette", q4, 6u, tex4, sizeof(tex4), 16u, 16u, 4u, NULL, 256u, 0u, DUST_GPU_3D_TEX_CLAMP, 0u, scratch, (size_t)W * H * 4u, W, H, DUST_GPU_PIXEL_RGBA8 },
        { "palette length", q4, 6u, tex4, sizeof(tex4), 16u, 16u, 4u, palette, 255u, 0u, DUST_GPU_3D_TEX_CLAMP, 0u, scratch, (size_t)W * H * 4u, W, H, DUST_GPU_PIXEL_RGBA8 },
        { "bad bpp", q4, 6u, tex4, sizeof(tex4), 16u, 16u, 2u, palette, 256u, 0u, DUST_GPU_3D_TEX_CLAMP, 0u, scratch, (size_t)W * H * 4u, W, H, DUST_GPU_PIXEL_RGBA8 },
        { "bank 16", q4, 6u, tex4, sizeof(tex4), 16u, 16u, 4u, palette, 256u, 16u, DUST_GPU_3D_TEX_CLAMP, 0u, scratch, (size_t)W * H * 4u, W, H, DUST_GPU_PIXEL_RGBA8 },
        { "bad wrap", q4, 6u, tex4, sizeof(tex4), 16u, 16u, 4u, palette, 256u, 0u, 2u, 0u, scratch, (size_t)W * H * 4u, W, H, DUST_GPU_PIXEL_RGBA8 },
        { "bad blend", q4, 6u, tex4, sizeof(tex4), 16u, 16u, 4u, palette, 256u, 0u, DUST_GPU_3D_TEX_CLAMP, 2u, scratch, (size_t)W * H * 4u, W, H, DUST_GPU_PIXEL_RGBA8 },
        { "zero texture width", q4, 6u, tex4, sizeof(tex4), 0u, 16u, 4u, palette, 256u, 0u, DUST_GPU_3D_TEX_CLAMP, 0u, scratch, (size_t)W * H * 4u, W, H, DUST_GPU_PIXEL_RGBA8 },
        { "zero texture height", q4, 6u, tex4, sizeof(tex4), 16u, 0u, 4u, palette, 256u, 0u, DUST_GPU_3D_TEX_CLAMP, 0u, scratch, (size_t)W * H * 4u, W, H, DUST_GPU_PIXEL_RGBA8 },
        { "short texture 4bpp", q4, 6u, tex4, sizeof(tex4) - 1u, 16u, 16u, 4u, palette, 256u, 0u, DUST_GPU_3D_TEX_CLAMP, 0u, scratch, (size_t)W * H * 4u, W, H, DUST_GPU_PIXEL_RGBA8 },
        { "short texture 8bpp", q8, 6u, tex8, sizeof(tex8) - 1u, 16u, 16u, 8u, palette, 256u, 0u, DUST_GPU_3D_TEX_CLAMP, 0u, scratch, (size_t)W * H * 4u, W, H, DUST_GPU_PIXEL_RGBA8 },
        { "zero dst width", q4, 6u, tex4, sizeof(tex4), 16u, 16u, 4u, palette, 256u, 0u, DUST_GPU_3D_TEX_CLAMP, 0u, scratch, (size_t)W * H * 4u, 0u, H, DUST_GPU_PIXEL_RGBA8 },
        { "short dst", q4, 6u, tex4, sizeof(tex4), 16u, 16u, 4u, palette, 256u, 0u, DUST_GPU_3D_TEX_CLAMP, 0u, scratch, (size_t)W * H * 4u - 4u, W, H, DUST_GPU_PIXEL_RGBA8 },
        { "bad dst format", q4, 6u, tex4, sizeof(tex4), 16u, 16u, 4u, palette, 256u, 0u, DUST_GPU_3D_TEX_CLAMP, 0u, scratch, (size_t)W * H * 4u, W, H, (dust_gpu_pixel_format)7 },
    };
    for (size_t i = 0; i < sizeof(bad) / sizeof(bad[0]); i++) {
        int rc = dust_gpu_render_3d_paletted(
            gpu, bad[i].verts, bad[i].count, bad[i].tex, bad[i].tlen,
            bad[i].tw, bad[i].th, bad[i].bpp, bad[i].pal, bad[i].plen,
            bad[i].bank, bad[i].wrap, bad[i].blend, clear,
            bad[i].dst, bad[i].dlen, bad[i].dw, bad[i].dh, bad[i].fmt);
        if (rc == 0) {
            fprintf(stderr, "FAIL: 3D paletted accepted %s\n", bad[i].name);
            failed = 1;
        }
    }
    free(scratch);

    return failed;
}

/* ---- 3D face culling CPU reference helpers and pixel-diff gate ---- */

static int compare_culled_tris(
    const char *name, const uint8_t *got, const uint8_t *want,
    const dust_gpu_vertex_3d *verts, size_t vcount,
    uint32_t w, uint32_t h, float margin, int tolerance,
    dust_gpu_handle gpu
) {
    int compared = 0, skipped = 0;
    for (uint32_t y = 0; y < h; y++) {
        for (uint32_t x = 0; x < w; x++) {
            float px = (float)x + 0.5f;
            float py = (float)y + 0.5f;
            bool near_edge = false;
            for (size_t t = 0; t + 2u < vcount && !near_edge; t += 3u) {
                float sx[3], sy[3];
                for (int i = 0; i < 3; i++) {
                    clip_to_screen(&verts[t + (size_t)i], (float)w, (float)h,
                                   &sx[i], &sy[i]);
                }
                float area = (sx[1] - sx[0]) * (sy[2] - sy[0]) -
                             (sy[1] - sy[0]) * (sx[2] - sx[0]);
                if (fabsf(area) < 1e-9f) continue;
                for (int i = 0; i < 3; i++) {
                    int j = (i + 1) % 3;
                    float ex = sx[j] - sx[i];
                    float ey = sy[j] - sy[i];
                    float len = sqrtf(ex * ex + ey * ey);
                    if (len < 1e-9f) continue;
                    float d = fabsf(ex * (py - sy[i]) - ey * (px - sx[i])) / len;
                    if (d < margin) { near_edge = true; break; }
                }
            }
            size_t off = ((size_t)y * w + x) * 4u;
            if (near_edge) { skipped++; continue; }
            compared++;
            for (int c = 0; c < 4; c++) {
                int diff = (int)got[off + (size_t)c] - (int)want[off + (size_t)c];
                if (diff < 0) diff = -diff;
                if (diff > tolerance) {
                    fprintf(stderr,
                            "FAIL: 3D cull %s pixel (%u,%u) channel %d got %u want %u tol %d (%s)\n",
                            name, x, y, c, (unsigned)got[off + (size_t)c],
                            (unsigned)want[off + (size_t)c], tolerance,
                            dust_gpu_last_error(gpu));
                    return 1;
                }
            }
        }
    }
    if (compared == 0) {
        fprintf(stderr, "FAIL: 3D cull %s compared 0 pixels\n", name);
        return 1;
    }
    printf("PASS 3D cull %s (compared %d, edge-skipped %d, tol %d)\n",
           name, compared, skipped, tolerance);
    return 0;
}

static int run_cull_case(
    dust_gpu_handle gpu, const char *name,
    const dust_gpu_vertex_3d *verts, size_t vcount,
    const uint8_t *tex, size_t tlen, uint32_t tw, uint32_t th,
    dust_gpu_pixel_format tex_fmt, uint32_t blend, uint32_t clear,
    uint32_t cull_mode, uint32_t dst_w, uint32_t dst_h, int dst_bgra
) {
    size_t pixels = (size_t)dst_w * dst_h;
    uint8_t *got = malloc(pixels * 4u);
    uint8_t *exp = malloc(pixels * 4u);
    uint8_t *exp_swap = malloc(pixels * 4u);
    if (!got || !exp || !exp_swap) {
        free(got); free(exp); free(exp_swap);
        fprintf(stderr, "FAIL: %s out of memory\n", name);
        return 1;
    }
    if (cpu_render_3d_cull(
            exp, dst_w, dst_h, clear, verts, vcount, tex, tw, th,
            blend ? 1 : 0, cull_mode) != 0) {
        free(got); free(exp); free(exp_swap);
        fprintf(stderr, "FAIL: %s CPU reference OOM\n", name);
        return 1;
    }
    const uint8_t *want = exp;
    if (dst_bgra) {
        rgba_to_bgra(exp, exp_swap, pixels);
        want = exp_swap;
    }
    int rc = dust_gpu_render_3d_cull(
        gpu, verts, vcount, tex, tlen, tw, th, tex_fmt, blend, clear,
        got, pixels * 4u, dst_w, dst_h,
        dst_bgra ? DUST_GPU_PIXEL_BGRA8 : DUST_GPU_PIXEL_RGBA8, cull_mode);
    int failed;
    if (rc != 0) {
        failed = fail(name, gpu);
    } else {
        failed = compare_culled_tris(
            name, got, want, verts, vcount, dst_w, dst_h, 2.0f,
            blend ? 1 : 0, gpu);
    }
    free(got); free(exp); free(exp_swap);
    return failed;
}

static int run_pal_cull_case(
    dust_gpu_handle gpu, const char *name,
    const dust_gpu_vertex_3d *verts, size_t vcount,
    const uint8_t *tex, size_t tlen, uint32_t tw, uint32_t th, uint32_t bpp,
    const uint16_t *palette, uint32_t bank, uint32_t wrap,
    uint32_t blend, uint32_t clear, uint32_t cull_mode,
    uint32_t dst_w, uint32_t dst_h, int dst_bgra
) {
    size_t pixels = (size_t)dst_w * dst_h;
    uint8_t *got = malloc(pixels * 4u);
    uint8_t *exp = malloc(pixels * 4u);
    uint8_t *exp_swap = malloc(pixels * 4u);
    if (!got || !exp || !exp_swap) {
        free(got); free(exp); free(exp_swap);
        fprintf(stderr, "FAIL: %s out of memory\n", name);
        return 1;
    }
    if (cpu_render_3d_paletted_cull(
            exp, dst_w, dst_h, clear, verts, vcount,
            tex, tw, th, bpp, palette, bank, wrap, blend ? 1 : 0,
            NULL, cull_mode) != 0) {
        free(got); free(exp); free(exp_swap);
        fprintf(stderr, "FAIL: %s CPU reference OOM\n", name);
        return 1;
    }
    const uint8_t *want = exp;
    if (dst_bgra) {
        rgba_to_bgra(exp, exp_swap, pixels);
        want = exp_swap;
    }
    int rc = dust_gpu_render_3d_paletted_cull(
        gpu, verts, vcount, tex, tlen, tw, th, bpp, palette, 256u,
        bank, wrap, blend, clear, got, pixels * 4u, dst_w, dst_h,
        dst_bgra ? DUST_GPU_PIXEL_BGRA8 : DUST_GPU_PIXEL_RGBA8, cull_mode);
    int failed;
    if (rc != 0) {
        failed = fail(name, gpu);
    } else {
        failed = compare_culled_tris(
            name, got, want, verts, vcount, dst_w, dst_h, 2.0f,
            blend ? 1 : 0, gpu);
    }
    free(got); free(exp); free(exp_swap);
    return failed;
}

static void tri_screen_centroid(
    const dust_gpu_vertex_3d *tri, uint32_t w, uint32_t h,
    uint32_t *out_x, uint32_t *out_y
) {
    float sx[3], sy[3], ax = 0.0f, ay = 0.0f;
    for (int i = 0; i < 3; i++) {
        clip_to_screen(&tri[i], (float)w, (float)h, &sx[i], &sy[i]);
        ax += sx[i];
        ay += sy[i];
    }
    *out_x = (uint32_t)(ax / 3.0f);
    *out_y = (uint32_t)(ay / 3.0f);
}

static int test_render_3d_cull(dust_gpu_handle gpu) {
    const uint32_t W = 256u;
    const uint32_t H = 192u;
    const uint32_t H384 = 384u;
    const uint32_t clear = 0x101821FFu; // BGR555 0x1062 decodes exactly
    int failed = 0;

    // Left triangle is CCW in clip space (front), right is CW (back).
    // Clip y-up: left bottom-left -> bottom-right -> top.
    dust_gpu_vertex_3d tris[6] = {
        { -0.8f, -0.5f, 0.5f, 1.0f, 1.0f, 0.0f, 0.0f, 1.0f, 0.0f, 0.0f },
        { -0.1f, -0.5f, 0.5f, 1.0f, 1.0f, 0.0f, 0.0f, 1.0f, 1.0f, 0.0f },
        { -0.45f, 0.5f, 0.5f, 1.0f, 1.0f, 0.0f, 0.0f, 1.0f, 0.0f, 1.0f },
        {  0.1f, -0.5f, 0.5f, 1.0f, 0.0f, 0.0f, 1.0f, 1.0f, 0.0f, 0.0f },
        {  0.45f, 0.5f, 0.5f, 1.0f, 0.0f, 0.0f, 1.0f, 1.0f, 1.0f, 0.0f },
        {  0.8f, -0.5f, 0.5f, 1.0f, 0.0f, 0.0f, 1.0f, 1.0f, 0.0f, 1.0f },
    };
    dust_gpu_vertex_3d cw_tri[3];
    dust_gpu_vertex_3d ccw_tri[3];
    memcpy(ccw_tri, &tris[0], sizeof(ccw_tri));
    memcpy(cw_tri, &tris[3], sizeof(cw_tri));

    // Winding orientation sanity: explicit GPU sample checks on 256x192 RGBA.
    uint32_t lx, ly, rx, ry;
    tri_screen_centroid(ccw_tri, W, H, &lx, &ly);
    tri_screen_centroid(cw_tri, W, H, &rx, &ry);
    const uint32_t modes[3] = {
        DUST_GPU_CULL_NONE, DUST_GPU_CULL_BACK, DUST_GPU_CULL_FRONT,
    };
    const bool left_visible[3] = { true, true, false };
    const bool right_visible[3] = { true, false, true };
    const char *mode_names[3] = { "none", "back", "front" };
    size_t pixels192 = (size_t)W * H;
    uint8_t *buf = malloc(pixels192 * 4u);
    if (!buf) {
        fprintf(stderr, "FAIL: 3D cull test OOM\n");
        return 1;
    }
    for (int m = 0; m < 3; m++) {
        if (dust_gpu_render_3d_cull(
                gpu, tris, 6u, NULL, 0u, 0u, 0u, DUST_GPU_PIXEL_RGBA8,
                0u, clear, buf, pixels192 * 4u, W, H,
                DUST_GPU_PIXEL_RGBA8, modes[m]) != 0) {
            failed |= fail("3D cull sample draw", gpu);
            continue;
        }
        const uint8_t cl[4] = {
            (uint8_t)(clear >> 24), (uint8_t)(clear >> 16),
            (uint8_t)(clear >> 8), (uint8_t)clear,
        };
        const uint8_t red[4] = { 255u, 0u, 0u, 255u };
        const uint8_t blue[4] = { 0u, 0u, 255u, 255u };
        const uint8_t *lp = buf + ((size_t)ly * W + lx) * 4u;
        const uint8_t *rp = buf + ((size_t)ry * W + rx) * 4u;
        const uint8_t *lwant = left_visible[m] ? red : cl;
        const uint8_t *rwant = right_visible[m] ? blue : cl;
        if (memcmp(lp, lwant, 4u) != 0 || memcmp(rp, rwant, 4u) != 0) {
            fprintf(stderr,
                    "FAIL: 3D cull winding %s: left=%02x%02x%02x%02x right=%02x%02x%02x%02x\n",
                    mode_names[m], lp[0], lp[1], lp[2], lp[3],
                    rp[0], rp[1], rp[2], rp[3]);
            failed = 1;
        }
    }
    if (!failed) {
        printf("PASS 3D cull winding: none both, back keeps clip-CCW, front keeps clip-CW\n");
    }
    free(buf);

    // Solid cull modes, CPU reference diff, 256x192/256x384 RGBA/BGRA.
    for (int m = 0; m < 3; m++) {
        char name[96];
        snprintf(name, sizeof(name), "solid %s 256x192 RGBA", mode_names[m]);
        failed |= run_cull_case(
            gpu, name, tris, 6u, NULL, 0u, 0u, 0u,
            DUST_GPU_PIXEL_RGBA8, 0u, clear, modes[m], W, H, 0);
        snprintf(name, sizeof(name), "solid %s 256x384 BGRA", mode_names[m]);
        failed |= run_cull_case(
            gpu, name, tris, 6u, NULL, 0u, 0u, 0u,
            DUST_GPU_PIXEL_RGBA8, 0u, clear, modes[m], W, H384, 1);
    }

    // Textured variant (solid texel so nearest sampling stays exact).
    uint8_t tex[16u * 16u * 4u];
    for (size_t i = 0; i < 16u * 16u; i++) {
        tex[i * 4u + 0u] = 200u;
        tex[i * 4u + 1u] = 150u;
        tex[i * 4u + 2u] = 100u;
        tex[i * 4u + 3u] = 255u;
    }
    for (int m = 0; m < 3; m++) {
        char name[96];
        snprintf(name, sizeof(name), "textured %s 256x192 RGBA", mode_names[m]);
        failed |= run_cull_case(
            gpu, name, tris, 6u, tex, sizeof(tex), 16u, 16u,
            DUST_GPU_PIXEL_RGBA8, 0u, clear, modes[m], W, H, 0);
    }
    failed |= run_cull_case(
        gpu, "textured back 256x384 BGRA", tris, 6u, tex, sizeof(tex),
        16u, 16u, DUST_GPU_PIXEL_RGBA8, 1u, clear, DUST_GPU_CULL_BACK,
        W, H384, 1);

    // Paletted 4bpp/8bpp variants with constant nonzero index textures.
    uint16_t palette[256];
    gen_pal3d_palette(palette);
    uint8_t tex4[16u * 8u];
    uint8_t tex8[16u * 16u];
    memset(tex4, 0x11, sizeof(tex4));
    memset(tex8, 1, sizeof(tex8));
    for (int m = 0; m < 3; m++) {
        char name[96];
        snprintf(name, sizeof(name), "paletted 4bpp %s 256x192 RGBA", mode_names[m]);
        failed |= run_pal_cull_case(
            gpu, name, tris, 6u, tex4, sizeof(tex4), 16u, 16u, 4u,
            palette, 2u, DUST_GPU_3D_TEX_CLAMP, 0u, clear, modes[m],
            W, H, 0);
    }
    failed |= run_pal_cull_case(
        gpu, "paletted 8bpp back 256x384 BGRA", tris, 6u, tex8, sizeof(tex8),
        16u, 16u, 8u, palette, 0u, DUST_GPU_3D_TEX_CLAMP, 1u, clear,
        DUST_GPU_CULL_BACK, W, H384, 1);

    // Depth interaction: near CCW triangle over far CW triangle. Culling the
    // near CCW triangle must leave the far CW triangle visible (no depth write).
    dust_gpu_vertex_3d depth_tris[6];
    memcpy(&depth_tris[0], cw_tri, sizeof(cw_tri)); // far CW back
    for (int i = 0; i < 3; i++) {
        depth_tris[i].x = -0.5f + (cw_tri[i].x - 0.1f) * 0.8f;
        depth_tris[i].y = cw_tri[i].y;
        depth_tris[i].z = 0.75f; // far
        depth_tris[i].r = 0.0f; depth_tris[i].g = 1.0f; depth_tris[i].b = 0.0f;
    }
    memcpy(&depth_tris[3], ccw_tri, sizeof(ccw_tri)); // near CCW front
    for (int i = 3; i < 6; i++) {
        depth_tris[i].x = -0.5f + (ccw_tri[i - 3].x + 0.8f) * 0.8f;
        depth_tris[i].y = ccw_tri[i - 3].y;
        depth_tris[i].z = 0.25f; // near
        depth_tris[i].r = 1.0f; depth_tris[i].g = 0.0f; depth_tris[i].b = 0.0f;
    }
    failed |= run_cull_case(
        gpu, "depth none near-front wins", depth_tris, 6u, NULL, 0u, 0u, 0u,
        DUST_GPU_PIXEL_RGBA8, 0u, clear, DUST_GPU_CULL_NONE, W, H, 0);
    failed |= run_cull_case(
        gpu, "depth back leaves far-back", depth_tris, 6u, NULL, 0u, 0u, 0u,
        DUST_GPU_PIXEL_RGBA8, 0u, clear, DUST_GPU_CULL_BACK, W, H, 0);
    failed |= run_cull_case(
        gpu, "depth front keeps near-front", depth_tris, 6u, NULL, 0u, 0u, 0u,
        DUST_GPU_PIXEL_RGBA8, 0u, clear, DUST_GPU_CULL_FRONT, W, H, 0);

    // Blend interaction: two overlapping half-alpha triangles (CW back alpha
    // 128, CCW front alpha 128) exercised under all cull modes.
    dust_gpu_vertex_3d blend_tris[6];
    memcpy(&blend_tris[0], cw_tri, sizeof(cw_tri));
    for (int i = 0; i < 3; i++) {
        blend_tris[i].x = -0.3f + (cw_tri[i].x - 0.1f) * 0.8f;
        blend_tris[i].r = 0.0f; blend_tris[i].g = 1.0f; blend_tris[i].b = 0.0f;
        blend_tris[i].a = 128.0f / 255.0f;
    }
    memcpy(&blend_tris[3], ccw_tri, sizeof(ccw_tri));
    for (int i = 3; i < 6; i++) {
        blend_tris[i].x = -0.3f + (ccw_tri[i - 3].x + 0.8f) * 0.8f;
        blend_tris[i].z = 0.4f; // nearer so it passes depth and blends
        blend_tris[i].a = 128.0f / 255.0f;
    }
    for (int m = 0; m < 3; m++) {
        char name[96];
        snprintf(name, sizeof(name), "blend %s 256x192 RGBA", mode_names[m]);
        failed |= run_cull_case(
            gpu, name, blend_tris, 6u, NULL, 0u, 0u, 0u,
            DUST_GPU_PIXEL_RGBA8, 1u, clear, modes[m], W, H, 0);
    }
    failed |= run_cull_case(
        gpu, "blend back 256x384 BGRA", blend_tris, 6u, NULL, 0u, 0u, 0u,
        DUST_GPU_PIXEL_RGBA8, 1u, clear, DUST_GPU_CULL_BACK, W, H384, 1);

    // Scene descriptor cull field + ex4 flat FFI equivalence and invalid enums.
    {
        dust_gpu_scene_desc sd;
        memset(&sd, 0, sizeof(sd));
        sd.layer_order = DUST_GPU_SCENE_BG_3D_OBJ;
        sd.bg_mode = DUST_GPU_SCENE_BG_NONE;
        sd.vertices = tris;
        sd.vertex_count = 6u;
        sd.texture_format = DUST_GPU_PIXEL_RGBA8;
        // Decodes to 0x101820FF so scene clear matches standalone clear.
        sd.backdrop_bgr555 = 0x1062u;
        uint8_t *a = malloc(pixels192 * 4u);
        uint8_t *b = malloc(pixels192 * 4u);
        uint8_t *c = malloc(pixels192 * 4u);
        if (!a || !b || !c) {
            fprintf(stderr, "FAIL: scene cull test OOM\n");
            failed = 1;
        } else {
            for (int m = 0; m < 3; m++) {
                sd.cull_mode = modes[m];
                int rc1 = dust_gpu_render_scene(
                    gpu, &sd, a, pixels192 * 4u, W, H,
                    DUST_GPU_PIXEL_RGBA8);
                int rc2 = dust_gpu_render_scene_ex4_ffi(
                    gpu, NULL, 0u, DUST_GPU_SCENE_BG_NONE, 0u,
                    NULL, 0u, NULL, 0u, 0u, 0u, 0u, 0u,
                    0, 0, 0, 0, 0, 0, 0,
                    tris, 6u, NULL, 0u, 0u, 0u, DUST_GPU_PIXEL_RGBA8,
                    0u, 0u, 0u, NULL, 0u, 0u, 0u,
                    0u, NULL, 0u, NULL, NULL, 0u,
                    NULL, 0u, 0u, NULL, 0u, NULL, 0u,
                    DUST_GPU_SCENE_BG_3D_OBJ, 0x1062u,
                    b, pixels192 * 4u, W, H, DUST_GPU_PIXEL_RGBA8,
                    0u, NULL, NULL, modes[m]);
                int rc3 = dust_gpu_render_3d_cull(
                    gpu, tris, 6u, NULL, 0u, 0u, 0u, DUST_GPU_PIXEL_RGBA8,
                    0u, clear, c, pixels192 * 4u, W, H,
                    DUST_GPU_PIXEL_RGBA8, modes[m]);
                if (rc1 != 0 || rc2 != 0 || rc3 != 0) {
                    fprintf(stderr, "FAIL: scene cull %s draw (%s)\n",
                            mode_names[m], dust_gpu_last_error(gpu));
                    failed = 1;
                    continue;
                }
                if (memcmp(a, b, pixels192 * 4u) != 0) {
                    fprintf(stderr, "FAIL: scene cull %s struct/ex4 mismatch\n",
                            mode_names[m]);
                    failed = 1;
                }
                if (memcmp(a, c, pixels192 * 4u) != 0) {
                    fprintf(stderr, "FAIL: scene cull %s differs from standalone\n",
                            mode_names[m]);
                    failed = 1;
                }
            }
            if (!failed) {
                printf("PASS scene: cull_mode struct API matches ex4 FFI and standalone\n");
            }
            // Invalid cull enum rejection on all new entry points.
            int all_rejected = 1;
            const uint32_t bad_culls[2] = { 3u, 0xFFFFFFFFu };
            for (int bi = 0; bi < 2; bi++) {
                if (dust_gpu_render_3d_cull(
                        gpu, tris, 6u, NULL, 0u, 0u, 0u, DUST_GPU_PIXEL_RGBA8,
                        0u, clear, a, pixels192 * 4u, W, H,
                        DUST_GPU_PIXEL_RGBA8, bad_culls[bi]) == 0) {
                    fprintf(stderr, "FAIL: 3D cull accepted bad enum %u\n",
                            bad_culls[bi]);
                    all_rejected = 0;
                }
                if (dust_gpu_render_3d_paletted_cull(
                        gpu, tris, 6u, tex4, sizeof(tex4), 16u, 16u, 4u,
                        palette, 256u, 0u, DUST_GPU_3D_TEX_CLAMP, 0u, clear,
                        a, pixels192 * 4u, W, H, DUST_GPU_PIXEL_RGBA8,
                        bad_culls[bi]) == 0) {
                    fprintf(stderr, "FAIL: 3D paletted cull accepted bad enum %u\n",
                            bad_culls[bi]);
                    all_rejected = 0;
                }
                dust_gpu_scene_desc bad_sd = sd;
                bad_sd.cull_mode = bad_culls[bi];
                if (dust_gpu_render_scene(
                        gpu, &bad_sd, a, pixels192 * 4u, W, H,
                        DUST_GPU_PIXEL_RGBA8) == 0) {
                    fprintf(stderr, "FAIL: scene accepted bad cull enum %u\n",
                            bad_culls[bi]);
                    all_rejected = 0;
                }
                if (dust_gpu_render_scene_ex4_ffi(
                        gpu, NULL, 0u, DUST_GPU_SCENE_BG_NONE, 0u,
                        NULL, 0u, NULL, 0u, 0u, 0u, 0u, 0u,
                        0, 0, 0, 0, 0, 0, 0,
                        tris, 6u, NULL, 0u, 0u, 0u, DUST_GPU_PIXEL_RGBA8,
                        0u, 0u, 0u, NULL, 0u, 0u, 0u,
                        0u, NULL, 0u, NULL, NULL, 0u,
                        NULL, 0u, 0u, NULL, 0u, NULL, 0u,
                        DUST_GPU_SCENE_BG_3D_OBJ, 0x1062u,
                        a, pixels192 * 4u, W, H, DUST_GPU_PIXEL_RGBA8,
                        0u, NULL, NULL, bad_culls[bi]) == 0) {
                    fprintf(stderr, "FAIL: scene ex4 accepted bad cull enum %u\n",
                            bad_culls[bi]);
                    all_rejected = 0;
                }
            }
            if (all_rejected) {
                printf("PASS 3D cull invalid enum rejections\n");
            } else {
                failed = 1;
            }
        }
        free(a); free(b); free(c);
    }

    return failed;
}

/* ---- 3D linear fog CPU reference and pixel-diff gate ---- */

static int run_3d_fog_case(
    dust_gpu_handle gpu, const char *name,
    const dust_gpu_vertex_3d *verts, size_t vcount,
    const uint8_t *gpu_tex, size_t gpu_tlen, uint32_t tw, uint32_t th,
    dust_gpu_pixel_format gpu_tex_fmt, const uint8_t *cpu_tex,
    uint32_t blend, uint32_t clear, const dust_gpu_fog *fog,
    uint32_t dst_w, uint32_t dst_h, int dst_bgra, int tolerance
) {
    size_t pixels = (size_t)dst_w * dst_h;
    uint8_t *got = malloc(pixels * 4u);
    uint8_t *exp = malloc(pixels * 4u);
    uint8_t *exp_swap = malloc(pixels * 4u);
    if (!got || !exp || !exp_swap) {
        free(got);
        free(exp);
        free(exp_swap);
        fprintf(stderr, "FAIL: %s out of memory\n", name);
        return 1;
    }
    if (cpu_render_3d_fog(
            exp, dst_w, dst_h, clear, verts, vcount,
            cpu_tex, tw, th, blend ? 1 : 0, fog) != 0) {
        free(got);
        free(exp);
        free(exp_swap);
        fprintf(stderr, "FAIL: %s CPU reference OOM\n", name);
        return 1;
    }
    const uint8_t *want = exp;
    if (dst_bgra) {
        rgba_to_bgra(exp, exp_swap, pixels);
        want = exp_swap;
    }
    int rc = dust_gpu_render_3d_fog(
        gpu, verts, vcount, gpu_tex, gpu_tlen, tw, th, gpu_tex_fmt,
        blend, clear, fog, got, pixels * 4u, dst_w, dst_h,
        dst_bgra ? DUST_GPU_PIXEL_BGRA8 : DUST_GPU_PIXEL_RGBA8);
    int failed;
    if (rc != 0) {
        failed = fail(name, gpu);
    } else if (tolerance > 0) {
        failed = compare_tolerance(name, got, want, dst_w, dst_h, tolerance, gpu);
    } else {
        failed = compare_exact(name, got, want, dst_w, dst_h, gpu);
    }
    if (!failed) printf("PASS 3D fog %s (tol %d)\n", name, tolerance);
    free(got);
    free(exp);
    free(exp_swap);
    return failed;
}

static int run_3d_pal_fog_case(
    dust_gpu_handle gpu, const char *name,
    const dust_gpu_vertex_3d *verts, size_t vcount,
    const uint8_t *tex, size_t tlen, uint32_t tw, uint32_t th, uint32_t bpp,
    const uint16_t *palette, uint32_t bank, uint32_t wrap, uint32_t blend,
    uint32_t clear, const dust_gpu_fog *fog,
    uint32_t dst_w, uint32_t dst_h, int dst_bgra, int tolerance
) {
    size_t pixels = (size_t)dst_w * dst_h;
    uint8_t *got = malloc(pixels * 4u);
    uint8_t *exp = malloc(pixels * 4u);
    uint8_t *exp_swap = malloc(pixels * 4u);
    if (!got || !exp || !exp_swap) {
        free(got);
        free(exp);
        free(exp_swap);
        fprintf(stderr, "FAIL: %s out of memory\n", name);
        return 1;
    }
    if (cpu_render_3d_paletted(
            exp, dst_w, dst_h, clear, verts, vcount,
            tex, tw, th, bpp, palette, bank, wrap, blend ? 1 : 0, fog) != 0) {
        free(got);
        free(exp);
        free(exp_swap);
        fprintf(stderr, "FAIL: %s CPU reference OOM\n", name);
        return 1;
    }
    const uint8_t *want = exp;
    if (dst_bgra) {
        rgba_to_bgra(exp, exp_swap, pixels);
        want = exp_swap;
    }
    int rc = dust_gpu_render_3d_paletted_fog(
        gpu, verts, vcount, tex, tlen, tw, th, bpp, palette, 256u,
        bank, wrap, blend, clear, fog, got, pixels * 4u, dst_w, dst_h,
        dst_bgra ? DUST_GPU_PIXEL_BGRA8 : DUST_GPU_PIXEL_RGBA8);
    int failed;
    if (rc != 0) {
        failed = fail(name, gpu);
    } else if (tolerance > 0) {
        failed = compare_tolerance(name, got, want, dst_w, dst_h, tolerance, gpu);
    } else {
        failed = compare_exact(name, got, want, dst_w, dst_h, gpu);
    }
    if (!failed) printf("PASS 3D paletted fog %s (tol %d)\n", name, tolerance);
    free(got);
    free(exp);
    free(exp_swap);
    return failed;
}

static int test_render_3d_fog(dust_gpu_handle gpu) {
    const uint32_t W = 256u;
    const uint32_t H = 192u;
    const uint32_t clear = 0x101820FFu;
    int failed = 0;
    float ortho[4][4];
    ortho_pixel_matrix(ortho, (float)W, (float)H);
    const float base_col[4] = {
        200.0f / 255.0f, 100.0f / 255.0f, 50.0f / 255.0f, 1.0f,
    };
    const float white[4] = { 1.0f, 1.0f, 1.0f, 1.0f };

    dust_gpu_vertex_3d quad[6];
    size_t nquad = 0;
    push_quad(quad, &nquad, ortho, 48.0f, 32.0f, 208.0f, 160.0f, 0.5f,
              base_col, 0.0f, 0.0f, 1.0f, 1.0f);

    // Disabled fog and clamped endpoints are byte-exact.
    dust_gpu_fog fzero = { 0x7FFFu, 0.0f, 0.2f, 0.8f };
    failed |= run_3d_fog_case(
        gpu, "solid alpha0 disabled", quad, nquad, NULL, 0u, 0u, 0u,
        DUST_GPU_PIXEL_RGBA8, NULL, 0u, clear, &fzero, W, H, 0, 0);
    dust_gpu_fog fnear = { 0x001Fu, 1.0f, 0.2f, 0.8f };
    dust_gpu_vertex_3d qnear[6];
    size_t nqnear = 0;
    push_quad(qnear, &nqnear, ortho, 48.0f, 32.0f, 208.0f, 160.0f, 0.2f,
              base_col, 0.0f, 0.0f, 1.0f, 1.0f);
    failed |= run_3d_fog_case(
        gpu, "solid near start exact", qnear, nqnear, NULL, 0u, 0u, 0u,
        DUST_GPU_PIXEL_RGBA8, NULL, 0u, clear, &fnear, W, H, 0, 0);

    dust_gpu_vertex_3d qfar[6];
    size_t nqfar = 0;
    push_quad(qfar, &nqfar, ortho, 48.0f, 32.0f, 208.0f, 160.0f, 0.8f,
              base_col, 0.0f, 0.0f, 1.0f, 1.0f);
    failed |= run_3d_fog_case(
        gpu, "solid full fog exact", qfar, nqfar, NULL, 0u, 0u, 0u,
        DUST_GPU_PIXEL_RGBA8, NULL, 0u, clear, &fnear, W, H, 0, 0);

    // Multiple fog colors (including BGR555 high-bit ignore) at full fog.
    const uint32_t fog_colors[] = {
        0x001Fu, 0x03E0u, 0x7C00u, 0x7FFFu, 0x0000u, 0xBC00u,
    };
    for (size_t i = 0; i < sizeof(fog_colors) / sizeof(fog_colors[0]); i++) {
        dust_gpu_fog fc = { fog_colors[i], 1.0f, 0.2f, 0.8f };
        char name[64];
        snprintf(name, sizeof(name), "solid color 0x%04x exact",
                 (unsigned)fog_colors[i]);
        failed |= run_3d_fog_case(
            gpu, name, qfar, nqfar, NULL, 0u, 0u, 0u,
            DUST_GPU_PIXEL_RGBA8, NULL, 0u, clear, &fc, W, H, 0, 0);
    }

    // Fractional fog factors and alpha strengths (float mix tolerance +-1).
    for (int zi = 0; zi < 2; zi++) {
        float z = zi == 0 ? 0.5f : 0.65f;
        dust_gpu_vertex_3d qm[6];
        size_t nqm = 0;
        push_quad(qm, &nqm, ortho, 48.0f, 32.0f, 208.0f, 160.0f, z,
                  base_col, 0.0f, 0.0f, 1.0f, 1.0f);
        const float alphas[] = { 0.25f, 0.5f, 1.0f };
        for (size_t ai = 0; ai < sizeof(alphas) / sizeof(alphas[0]); ai++) {
            dust_gpu_fog fc = { 0x03E0u, alphas[ai], 0.2f, 0.8f };
            char name[64];
            snprintf(name, sizeof(name), "solid z=%.2f alpha=%.2f",
                     (double)z, (double)alphas[ai]);
            failed |= run_3d_fog_case(
                gpu, name, qm, nqm, NULL, 0u, 0u, 0u,
                DUST_GPU_PIXEL_RGBA8, NULL, 0u, clear, &fc, W, H, 0, 1);
        }
    }

    // Beyond near/far clamps: z below start and above end.
    dust_gpu_fog flate = { 0x7C00u, 1.0f, 0.6f, 0.9f };
    failed |= run_3d_fog_case(
        gpu, "solid below near exact", quad, nquad, NULL, 0u, 0u, 0u,
        DUST_GPU_PIXEL_RGBA8, NULL, 0u, clear, &flate, W, H, 0, 0);
    dust_gpu_fog fearly = { 0x7C00u, 1.0f, 0.1f, 0.4f };
    failed |= run_3d_fog_case(
        gpu, "solid past far exact", quad, nquad, NULL, 0u, 0u, 0u,
        DUST_GPU_PIXEL_RGBA8, NULL, 0u, clear, &fearly, W, H, 0, 0);

    // Textured RGBA8/BGRA8 quads with fog.
    uint8_t tex[16u * 16u * 4u];
    uint8_t tex_bgra[16u * 16u * 4u];
    make_tex3d(tex, 16u, 16u);
    rgba_to_bgra(tex, tex_bgra, 16u * 16u);
    dust_gpu_vertex_3d tquad[6];
    size_t ntquad = 0;
    push_quad(tquad, &ntquad, ortho, 40.0f, 30.0f, 168.0f, 158.0f, 0.5f,
              white, 0.0f, 0.0f, 1.0f, 1.0f);
    dust_gpu_fog ftex = { 0x7E00u, 0.8f, 0.1f, 0.9f };
    failed |= run_3d_fog_case(
        gpu, "textured RGBA8", tquad, ntquad, tex, sizeof(tex), 16u, 16u,
        DUST_GPU_PIXEL_RGBA8, tex, 0u, clear, &ftex, W, H, 0, 1);
    failed |= run_3d_fog_case(
        gpu, "textured BGRA8", tquad, ntquad, tex_bgra, sizeof(tex_bgra),
        16u, 16u, DUST_GPU_PIXEL_BGRA8, tex, 0u, clear, &ftex, W, H, 1, 1);

    // Paletted 4bpp/8bpp fog, RGBA8/BGRA8, 256x192 and 256x384.
    uint16_t palette[256];
    test_rng_state = 0xF06F00D1u;
    gen_pal3d_palette(palette);
    uint8_t pal4[16u * 8u];
    uint8_t pal8[16u * 16u];
    gen_pal3d_texture(pal4, 16u, 16u, 4u);
    gen_pal3d_texture(pal8, 16u, 16u, 8u);
    dust_gpu_vertex_3d pquad[6];
    size_t npquad = 0;
    push_quad(pquad, &npquad, ortho, 40.0f, 30.0f, 168.0f, 158.0f, 0.5f,
              white, 0.0f, 0.0f, 1.0f, 1.0f);
    dust_gpu_fog fpal = { 0x001Fu, 0.75f, 0.15f, 0.85f };
    failed |= run_3d_pal_fog_case(
        gpu, "paletted 4bpp RGBA8", pquad, npquad,
        pal4, sizeof(pal4), 16u, 16u, 4u, palette, 2u,
        DUST_GPU_3D_TEX_CLAMP, 0u, clear, &fpal, W, H, 0, 1);
    failed |= run_3d_pal_fog_case(
        gpu, "paletted 8bpp BGRA8", pquad, npquad,
        pal8, sizeof(pal8), 16u, 16u, 8u, palette, 0u,
        DUST_GPU_3D_TEX_CLAMP, 0u, clear, &fpal, W, H, 1, 1);

    const uint32_t W2 = 256u, H2 = 384u;
    float ortho2[4][4];
    ortho_pixel_matrix(ortho2, (float)W2, (float)H2);
    dust_gpu_vertex_3d q384[6];
    size_t nq384 = 0;
    push_quad(q384, &nq384, ortho2, 16.0f, 20.0f, 240.0f, 356.0f, 0.55f,
              white, 0.0f, 0.0f, 1.0f, 1.0f);
    failed |= run_3d_fog_case(
        gpu, "textured 256x384 BGRA8", q384, nq384, tex_bgra,
        sizeof(tex_bgra), 16u, 16u, DUST_GPU_PIXEL_BGRA8, tex, 0u,
        clear, &ftex, W2, H2, 1, 1);
    failed |= run_3d_pal_fog_case(
        gpu, "paletted 256x384 BGRA8", q384, nq384,
        pal4, sizeof(pal4), 16u, 16u, 4u, palette, 1u,
        DUST_GPU_3D_TEX_CLAMP, 0u, clear, &fpal, W2, H2, 1, 1);

    // Depth + alpha blend interaction: near translucent quad over far quad,
    // drawn near-first so the depth test must reject the far pixels under it.
    dust_gpu_vertex_3d blendq[12];
    size_t nblend = 0;
    const float far_col[4] = { 60.0f / 255.0f, 180.0f / 255.0f, 90.0f / 255.0f, 1.0f };
    const float fg_col[4] = { 220.0f / 255.0f, 80.0f / 255.0f, 40.0f / 255.0f, 128.0f / 255.0f };
    push_quad(blendq, &nblend, ortho, 32.0f, 24.0f, 224.0f, 168.0f, 0.75f,
              far_col, 0.0f, 0.0f, 1.0f, 1.0f);
    push_quad(blendq, &nblend, ortho, 72.0f, 52.0f, 184.0f, 140.0f, 0.35f,
              fg_col, 0.0f, 0.0f, 1.0f, 1.0f);
    dust_gpu_fog fblend = { 0x7FE0u, 1.0f, 0.2f, 0.9f };
    failed |= run_3d_fog_case(
        gpu, "depth + alpha blend far-first", blendq, nblend, NULL, 0u,
        0u, 0u, DUST_GPU_PIXEL_RGBA8, NULL, 1u, clear, &fblend, W, H, 0, 1);
    dust_gpu_vertex_3d blendq_rev[12];
    memcpy(blendq_rev, blendq + 6, 6u * sizeof(*blendq));
    memcpy(blendq_rev + 6, blendq, 6u * sizeof(*blendq));
    failed |= run_3d_fog_case(
        gpu, "depth + alpha blend near-first", blendq_rev, nblend, NULL, 0u,
        0u, 0u, DUST_GPU_PIXEL_RGBA8, NULL, 1u, clear, &fblend, W, H, 0, 1);

    // Per-fragment interpolated depth fog: masked interior, +-2 tolerance.
    dust_gpu_vertex_3d tri[3];
    tri[0] = make_vertex(ortho, 32.0f, 32.0f, 0.2f,
                         1.0f, 1.0f, 1.0f, 1.0f, 0.0f, 0.0f);
    tri[1] = make_vertex(ortho, 224.0f, 32.0f, 0.6f,
                         1.0f, 1.0f, 1.0f, 1.0f, 1.0f, 0.0f);
    tri[2] = make_vertex(ortho, 128.0f, 160.0f, 0.9f,
                         1.0f, 1.0f, 1.0f, 1.0f, 0.5f, 1.0f);
    dust_gpu_fog fgrad = { 0x0000u, 1.0f, 0.1f, 0.9f };
    uint8_t *got = malloc((size_t)W * H * 4u);
    uint8_t *exp = malloc((size_t)W * H * 4u);
    if (!got || !exp) {
        free(got);
        free(exp);
        return fail("3D fog gradient OOM", gpu);
    }
    cpu_render_3d_fog(exp, W, H, clear, tri, 3u, NULL, 0u, 0u, 0, &fgrad);
    if (dust_gpu_render_3d_fog(
            gpu, tri, 3u, NULL, 0u, 0u, 0u, DUST_GPU_PIXEL_RGBA8,
            0u, clear, &fgrad, got, (size_t)W * H * 4u, W, H,
            DUST_GPU_PIXEL_RGBA8) != 0) {
        failed |= fail("3D fog gradient triangle", gpu);
    } else {
        float qx[3], qy[3];
        for (int i = 0; i < 3; i++) {
            clip_to_screen(&tri[i], (float)W, (float)H, &qx[i], &qy[i]);
        }
        failed |= compare_masked_polygon(
            "fog interpolated depth gradient", got, exp, W, H, qx, qy, 3,
            1.5f, 2, clear, gpu);
    }
    free(got);
    free(exp);

    // Invalid fog inputs.
    const dust_gpu_fog bad_fogs[] = {
        { 0x7FFFu, -0.01f, 0.2f, 0.8f },
        { 0x7FFFu, 1.01f, 0.2f, 0.8f },
        { 0x7FFFu, NAN, 0.2f, 0.8f },
        { 0x7FFFu, 0.5f, NAN, 0.8f },
        { 0x7FFFu, 0.5f, 0.2f, INFINITY },
        { 0x7FFFu, 0.5f, 0.5f, 0.5f },
        { 0x7FFFu, 0.5f, 0.8f, 0.2f },
    };
    size_t pixels = (size_t)W * H;
    uint8_t *scratch = malloc(pixels * 4u);
    if (!scratch) {
        fprintf(stderr, "FAIL: 3D fog invalid-input OOM\n");
        return 1;
    }
    if (dust_gpu_render_3d_fog(
            gpu, quad, nquad, NULL, 0u, 0u, 0u, DUST_GPU_PIXEL_RGBA8,
            0u, clear, NULL, scratch, pixels * 4u, W, H,
            DUST_GPU_PIXEL_RGBA8) == 0) {
        fprintf(stderr, "FAIL: 3D fog accepted null fog descriptor\n");
        failed = 1;
    }
    for (size_t i = 0; i < sizeof(bad_fogs) / sizeof(bad_fogs[0]); i++) {
        if (dust_gpu_render_3d_fog(
                gpu, quad, nquad, NULL, 0u, 0u, 0u, DUST_GPU_PIXEL_RGBA8,
                0u, clear, &bad_fogs[i], scratch, pixels * 4u, W, H,
                DUST_GPU_PIXEL_RGBA8) == 0) {
            fprintf(stderr, "FAIL: 3D fog accepted invalid fog %zu\n", i);
            failed = 1;
        }
    }
    if (dust_gpu_render_3d_paletted_fog(
            gpu, pquad, npquad, pal4, sizeof(pal4), 16u, 16u, 4u,
            palette, 256u, 0u, DUST_GPU_3D_TEX_CLAMP, 0u, clear, NULL,
            scratch, pixels * 4u, W, H, DUST_GPU_PIXEL_RGBA8) == 0) {
        fprintf(stderr, "FAIL: paletted fog accepted null fog descriptor\n");
        failed = 1;
    }
    for (size_t i = 0; i < sizeof(bad_fogs) / sizeof(bad_fogs[0]); i++) {
        if (dust_gpu_render_3d_paletted_fog(
                gpu, pquad, npquad, pal4, sizeof(pal4), 16u, 16u, 4u,
                palette, 256u, 0u, DUST_GPU_3D_TEX_CLAMP, 0u, clear,
                &bad_fogs[i], scratch, pixels * 4u, W, H,
                DUST_GPU_PIXEL_RGBA8) == 0) {
            fprintf(stderr, "FAIL: paletted fog accepted invalid fog %zu\n", i);
            failed = 1;
        }
    }
    if (!failed) printf("PASS 3D fog: invalid input rejections\n");
    free(scratch);
    return failed;
}

/* ---- 3D edge marking CPU reference and pixel-diff gate ---- */

static void cpu_raster_3d_edge(
    uint8_t *out, float *depth, uint32_t *ids, uint32_t w, uint32_t h,
    const dust_gpu_vertex_3d *verts, size_t vcount,
    const uint32_t *poly_ids, const uint8_t *tex_rgba,
    uint32_t tw, uint32_t th, const uint8_t *pal_data, uint32_t pal_bpp,
    const uint16_t *palette, uint32_t bank, uint32_t tex_wrap, int blend,
    const dust_gpu_fog *fog
) {
    size_t row_bytes = pal_bpp == 8u ? tw : ((size_t)tw + 1u) / 2u;
    for (size_t t = 0; t + 2u < vcount; t += 3u) {
        uint32_t pid = poly_ids ? poly_ids[t / 3u] : 1u;
        const dust_gpu_vertex_3d *tv[3] = { &verts[t], &verts[t + 1], &verts[t + 2] };
        float sx[3], sy[3], sz[3], iw[3];
        float cr[3], cg[3], cb[3], ca[3], tu[3], tvv[3];
        for (int i = 0; i < 3; i++) {
            const dust_gpu_vertex_3d *v = tv[i];
            float invw = 1.0f / v->w;
            iw[i] = invw;
            sz[i] = v->z * invw;
            sx[i] = (v->x * invw * 0.5f + 0.5f) * (float)w;
            sy[i] = (0.5f - v->y * invw * 0.5f) * (float)h;
            cr[i] = v->r;
            cg[i] = v->g;
            cb[i] = v->b;
            ca[i] = v->a;
            tu[i] = v->u;
            tvv[i] = v->v;
        }
        float area = (sx[1] - sx[0]) * (sy[2] - sy[0]) -
                     (sy[1] - sy[0]) * (sx[2] - sx[0]);
        if (fabsf(area) < 1e-9f) continue;
        for (uint32_t py = 0; py < h; py++) {
            for (uint32_t px = 0; px < w; px++) {
                float fx = (float)px + 0.5f;
                float fy = (float)py + 0.5f;
                float l0 = ((sx[1] - fx) * (sy[2] - fy) -
                            (sy[1] - fy) * (sx[2] - fx)) / area;
                float l1 = ((sx[2] - fx) * (sy[0] - fy) -
                            (sy[2] - fy) * (sx[0] - fx)) / area;
                float l2 = 1.0f - l0 - l1;
                if (l0 < 0.0f || l1 < 0.0f || l2 < 0.0f) continue;
                float z = l0 * sz[0] + l1 * sz[1] + l2 * sz[2];
                size_t idx = (size_t)py * w + px;
                if (!(z < depth[idx])) continue;
                float p0 = l0 * iw[0];
                float p1 = l1 * iw[1];
                float p2 = l2 * iw[2];
                float psum = p0 + p1 + p2;
                if (psum == 0.0f) continue;
                float a0 = p0 / psum;
                float a1 = p1 / psum;
                float a2 = p2 / psum;
                float r, g, b, a;
                if (pal_data) {
                    float u = a0 * tu[0] + a1 * tu[1] + a2 * tu[2];
                    float v = a0 * tvv[0] + a1 * tvv[1] + a2 * tvv[2];
                    int32_t rx = (int32_t)floorf(u * (float)tw);
                    int32_t ry = (int32_t)floorf(v * (float)th);
                    int32_t ix, iy;
                    if (tex_wrap) {
                        ix = rx % (int32_t)tw;
                        if (ix < 0) ix += (int32_t)tw;
                        iy = ry % (int32_t)th;
                        if (iy < 0) iy += (int32_t)th;
                    } else {
                        ix = rx < 0 ? 0 : (rx >= (int32_t)tw ? (int32_t)tw - 1 : rx);
                        iy = ry < 0 ? 0 : (ry >= (int32_t)th ? (int32_t)th - 1 : ry);
                    }
                    uint32_t ci;
                    if (pal_bpp == 8u) {
                        ci = pal_data[(size_t)iy * tw + (size_t)ix];
                    } else {
                        uint8_t byte = pal_data[(size_t)iy * row_bytes + ((size_t)ix >> 1u)];
                        ci = (ix & 1) ? (uint32_t)(byte >> 4u) : (uint32_t)(byte & 0x0Fu);
                    }
                    if (ci == 0u) continue;
                    uint32_t pal_idx = pal_bpp == 8u ? ci : bank * 16u + ci;
                    uint8_t pr, pg, pb;
                    decode_bgr555(palette[pal_idx], &pr, &pg, &pb);
                    float prf = (float)pr / 255.0f;
                    float pgf = (float)pg / 255.0f;
                    float pbf = (float)pb / 255.0f;
                    r = a0 * cr[0] * prf + a1 * cr[1] * prf + a2 * cr[2] * prf;
                    g = a0 * cg[0] * pgf + a1 * cg[1] * pgf + a2 * cg[2] * pgf;
                    b = a0 * cb[0] * pbf + a1 * cb[1] * pbf + a2 * cb[2] * pbf;
                    a = a0 * ca[0] + a1 * ca[1] + a2 * ca[2];
                } else {
                    r = a0 * cr[0] + a1 * cr[1] + a2 * cr[2];
                    g = a0 * cg[0] + a1 * cg[1] + a2 * cg[2];
                    b = a0 * cb[0] + a1 * cb[1] + a2 * cb[2];
                    a = a0 * ca[0] + a1 * ca[1] + a2 * ca[2];
                    if (tex_rgba) {
                        float u = a0 * tu[0] + a1 * tu[1] + a2 * tu[2];
                        float v = a0 * tvv[0] + a1 * tvv[1] + a2 * tvv[2];
                        int tx = (int)floorf(u * (float)tw);
                        int ty = (int)floorf(v * (float)th);
                        if (tx < 0) tx = 0;
                        if (tx >= (int)tw) tx = (int)tw - 1;
                        if (ty < 0) ty = 0;
                        if (ty >= (int)th) ty = (int)th - 1;
                        const uint8_t *tp = tex_rgba + ((size_t)ty * tw + (size_t)tx) * 4u;
                        r *= (float)tp[0] / 255.0f;
                        g *= (float)tp[1] / 255.0f;
                        b *= (float)tp[2] / 255.0f;
                        a *= (float)tp[3] / 255.0f;
                    }
                }
                cpu_apply_fog(&r, &g, &b, z, fog);
                r = clamp01f(r);
                g = clamp01f(g);
                b = clamp01f(b);
                a = clamp01f(a);
                uint8_t *d = out + idx * 4u;
                if (blend) {
                    double sa = (double)a;
                    d[0] = round_to_u8((double)r * 255.0 * sa + (double)d[0] * (1.0 - sa));
                    d[1] = round_to_u8((double)g * 255.0 * sa + (double)d[1] * (1.0 - sa));
                    d[2] = round_to_u8((double)b * 255.0 * sa + (double)d[2] * (1.0 - sa));
                    d[3] = round_to_u8((double)a * 255.0 + (double)d[3] * (1.0 - sa));
                } else {
                    d[0] = round_to_u8((double)r * 255.0);
                    d[1] = round_to_u8((double)g * 255.0);
                    d[2] = round_to_u8((double)b * 255.0);
                    d[3] = round_to_u8((double)a * 255.0);
                }
                depth[idx] = z;
                if (ids) ids[idx] = pid;
            }
        }
    }
}

static void cpu_apply_edge_post(
    uint8_t *out, const uint32_t *ids, const float *depth,
    uint32_t w, uint32_t h, const dust_gpu_edge *edge
) {
    if (!edge || edge->enabled == 0u) return;
    float er = (float)((edge->color_rgb8 >> 16u) & 0xFFu) / 255.0f;
    float eg = (float)((edge->color_rgb8 >> 8u) & 0xFFu) / 255.0f;
    float eb = (float)(edge->color_rgb8 & 0xFFu) / 255.0f;
    static const int dx[4] = { -1, 1, 0, 0 };
    static const int dy[4] = { 0, 0, -1, 1 };
    for (uint32_t y = 0; y < h; y++) {
        for (uint32_t x = 0; x < w; x++) {
            size_t p = (size_t)y * w + x;
            uint32_t cid = ids[p];
            if (cid == 0u) continue;
            float cd = depth[p];
            uint32_t diff = 0u;
            for (int n = 0; n < 4; n++) {
                int nx = (int)x + dx[n];
                int ny = (int)y + dy[n];
                if (nx < 0 || nx >= (int)w || ny < 0 || ny >= (int)h) continue;
                size_t np = (size_t)ny * w + (size_t)nx;
                uint32_t nid = ids[np];
                if (nid == 0u || nid != cid) {
                    diff++;
                } else if (fabsf(depth[np] - cd) > edge->depth_threshold) {
                    diff++;
                }
            }
            if (diff == 0u) continue;
            float coverage = (float)diff * 0.25f;
            float eff = clamp01f(edge->alpha * coverage);
            uint8_t *d = out + p * 4u;
            float br = (float)d[0] / 255.0f;
            float bg = (float)d[1] / 255.0f;
            float bb = (float)d[2] / 255.0f;
            float ba = (float)d[3] / 255.0f;
            d[0] = round_to_u8((double)(br * (1.0f - eff) + er * eff) * 255.0);
            d[1] = round_to_u8((double)(bg * (1.0f - eff) + eg * eff) * 255.0);
            d[2] = round_to_u8((double)(bb * (1.0f - eff) + eb * eff) * 255.0);
            float na = ba + eff * (1.0f - ba);
            d[3] = round_to_u8((double)clamp01f(na) * 255.0);
        }
    }
}

static int cpu_render_3d_edge_impl(
    uint8_t *out, uint32_t w, uint32_t h, uint32_t clear_rgba,
    const dust_gpu_vertex_3d *verts, size_t vcount,
    const uint32_t *poly_ids, const uint8_t *tex_rgba,
    uint32_t tw, uint32_t th, const uint8_t *pal_data, uint32_t pal_bpp,
    const uint16_t *palette, uint32_t bank, uint32_t tex_wrap, int blend,
    const dust_gpu_edge *edge
) {
    float *depth = malloc((size_t)w * h * sizeof(float));
    uint32_t *ids = malloc((size_t)w * h * sizeof(uint32_t));
    if (!depth || !ids) {
        free(depth);
        free(ids);
        return -1;
    }
    uint8_t cl[4] = {
        (uint8_t)(clear_rgba >> 24), (uint8_t)(clear_rgba >> 16),
        (uint8_t)(clear_rgba >> 8), (uint8_t)clear_rgba,
    };
    for (size_t i = 0; i < (size_t)w * h; i++) {
        memcpy(out + i * 4u, cl, 4u);
        depth[i] = 1.0f;
        ids[i] = 0u;
    }
    if (vcount > 0u) {
        cpu_raster_3d_edge(out, depth, ids, w, h, verts, vcount, poly_ids,
                           tex_rgba, tw, th, pal_data, pal_bpp, palette,
                           bank, tex_wrap, blend, NULL);
    }
    cpu_apply_edge_post(out, ids, depth, w, h, edge);
    free(depth);
    free(ids);
    return 0;
}

static int cpu_render_3d_edge(
    uint8_t *out, uint32_t w, uint32_t h, uint32_t clear_rgba,
    const dust_gpu_vertex_3d *verts, size_t vcount,
    const uint32_t *poly_ids, const uint8_t *tex_rgba,
    uint32_t tw, uint32_t th, int blend, const dust_gpu_edge *edge
) {
    return cpu_render_3d_edge_impl(
        out, w, h, clear_rgba, verts, vcount, poly_ids, tex_rgba, tw, th,
        NULL, 0u, NULL, 0u, 0u, blend, edge);
}

static int cpu_render_3d_paletted_edge(
    uint8_t *out, uint32_t w, uint32_t h, uint32_t clear_rgba,
    const dust_gpu_vertex_3d *verts, size_t vcount,
    const uint32_t *poly_ids, const uint8_t *tex_data,
    uint32_t tw, uint32_t th, uint32_t bpp, const uint16_t *palette,
    uint32_t bank, uint32_t tex_wrap, int blend, const dust_gpu_edge *edge
) {
    return cpu_render_3d_edge_impl(
        out, w, h, clear_rgba, verts, vcount, poly_ids, NULL, tw, th,
        tex_data, bpp, palette, bank, tex_wrap, blend, edge);
}

static int run_3d_edge_case(
    dust_gpu_handle gpu, const char *name,
    const dust_gpu_vertex_3d *verts, size_t vcount, const uint32_t *poly_ids,
    const uint8_t *gpu_tex, size_t gpu_tlen, uint32_t tw, uint32_t th,
    dust_gpu_pixel_format gpu_tex_fmt, const uint8_t *cpu_tex,
    uint32_t blend, uint32_t clear, const dust_gpu_edge *edge,
    uint32_t dst_w, uint32_t dst_h, int dst_bgra, int tolerance
) {
    size_t pixels = (size_t)dst_w * dst_h;
    uint8_t *got = malloc(pixels * 4u);
    uint8_t *exp = malloc(pixels * 4u);
    uint8_t *exp_swap = malloc(pixels * 4u);
    if (!got || !exp || !exp_swap) {
        free(got);
        free(exp);
        free(exp_swap);
        fprintf(stderr, "FAIL: %s out of memory\n", name);
        return 1;
    }
    if (cpu_render_3d_edge(
            exp, dst_w, dst_h, clear, verts, vcount, poly_ids,
            cpu_tex, tw, th, blend ? 1 : 0, edge) != 0) {
        free(got);
        free(exp);
        free(exp_swap);
        fprintf(stderr, "FAIL: %s CPU reference OOM\n", name);
        return 1;
    }
    const uint8_t *want = exp;
    if (dst_bgra) {
        rgba_to_bgra(exp, exp_swap, pixels);
        want = exp_swap;
    }
    int rc = dust_gpu_render_3d_edge(
        gpu, verts, vcount, poly_ids, vcount / 3u, gpu_tex, gpu_tlen,
        tw, th, gpu_tex_fmt, blend, clear, edge, got, pixels * 4u,
        dst_w, dst_h, dst_bgra ? DUST_GPU_PIXEL_BGRA8 : DUST_GPU_PIXEL_RGBA8);
    int failed;
    if (rc != 0) {
        failed = fail(name, gpu);
    } else if (tolerance > 0) {
        failed = compare_tolerance(name, got, want, dst_w, dst_h, tolerance, gpu);
    } else {
        failed = compare_exact(name, got, want, dst_w, dst_h, gpu);
    }
    if (!failed) printf("PASS 3D edge %s (tol %d)\n", name, tolerance);
    free(got);
    free(exp);
    free(exp_swap);
    return failed;
}

static int run_3d_pal_edge_case(
    dust_gpu_handle gpu, const char *name,
    const dust_gpu_vertex_3d *verts, size_t vcount, const uint32_t *poly_ids,
    const uint8_t *tex, size_t tlen, uint32_t tw, uint32_t th, uint32_t bpp,
    const uint16_t *palette, uint32_t bank, uint32_t wrap, uint32_t blend,
    uint32_t clear, const dust_gpu_edge *edge,
    uint32_t dst_w, uint32_t dst_h, int dst_bgra, int tolerance
) {
    size_t pixels = (size_t)dst_w * dst_h;
    uint8_t *got = malloc(pixels * 4u);
    uint8_t *exp = malloc(pixels * 4u);
    uint8_t *exp_swap = malloc(pixels * 4u);
    if (!got || !exp || !exp_swap) {
        free(got);
        free(exp);
        free(exp_swap);
        fprintf(stderr, "FAIL: %s out of memory\n", name);
        return 1;
    }
    if (cpu_render_3d_paletted_edge(
            exp, dst_w, dst_h, clear, verts, vcount, poly_ids,
            tex, tw, th, bpp, palette, bank, wrap, blend ? 1 : 0, edge) != 0) {
        free(got);
        free(exp);
        free(exp_swap);
        fprintf(stderr, "FAIL: %s CPU reference OOM\n", name);
        return 1;
    }
    const uint8_t *want = exp;
    if (dst_bgra) {
        rgba_to_bgra(exp, exp_swap, pixels);
        want = exp_swap;
    }
    int rc = dust_gpu_render_3d_paletted_edge(
        gpu, verts, vcount, poly_ids, vcount / 3u, tex, tlen, tw, th, bpp,
        palette, 256u, bank, wrap, blend, clear, edge, got, pixels * 4u,
        dst_w, dst_h, dst_bgra ? DUST_GPU_PIXEL_BGRA8 : DUST_GPU_PIXEL_RGBA8);
    int failed;
    if (rc != 0) {
        failed = fail(name, gpu);
    } else if (tolerance > 0) {
        failed = compare_tolerance(name, got, want, dst_w, dst_h, tolerance, gpu);
    } else {
        failed = compare_exact(name, got, want, dst_w, dst_h, gpu);
    }
    if (!failed) printf("PASS 3D paletted edge %s (tol %d)\n", name, tolerance);
    free(got);
    free(exp);
    free(exp_swap);
    return failed;
}

static double seg_dist(
    double px, double py, double ax, double ay, double bx, double by
) {
    double dx = bx - ax, dy = by - ay;
    double len2 = dx * dx + dy * dy;
    double t = len2 > 1e-12 ? ((px - ax) * dx + (py - ay) * dy) / len2 : 0.0;
    if (t < 0.0) t = 0.0;
    if (t > 1.0) t = 1.0;
    double cx = ax + t * dx, cy = ay + t * dy;
    return hypot(px - cx, py - cy);
}

static int compare_skip_segments(
    const char *name, const uint8_t *got, const uint8_t *want,
    uint32_t w, uint32_t h, const double seg[2][4], int nseg,
    double margin, int tolerance, dust_gpu_handle gpu
) {
    for (uint32_t y = 0; y < h; y++) {
        for (uint32_t x = 0; x < w; x++) {
            double px = (double)x + 0.5, py = (double)y + 0.5;
            int skip = 0;
            for (int s = 0; s < nseg; s++) {
                if (seg_dist(px, py, seg[s][0], seg[s][1],
                             seg[s][2], seg[s][3]) < margin) {
                    skip = 1;
                    break;
                }
            }
            if (skip) continue;
            size_t off = ((size_t)y * w + x) * 4u;
            for (int c = 0; c < 4; c++) {
                int diff = (int)got[off + (size_t)c] - (int)want[off + (size_t)c];
                if (diff < 0) diff = -diff;
                if (diff > tolerance) {
                    fprintf(stderr,
                            "FAIL: %s pixel (%u,%u) channel %d got %u want %u tol %d (%s)\n",
                            name, x, y, c, (unsigned)got[off + (size_t)c],
                            (unsigned)want[off + (size_t)c], tolerance,
                            dust_gpu_last_error(gpu));
                    return 1;
                }
            }
        }
    }
    return 0;
}

static int test_render_3d_edge(dust_gpu_handle gpu) {
    const uint32_t W = 256u, H = 192u;
    const uint32_t clear = 0x101820FFu;
    int failed = 0;
    float ortho[4][4];
    ortho_pixel_matrix(ortho, (float)W, (float)H);
    const float base_col[4] = {
        200.0f / 255.0f, 100.0f / 255.0f, 50.0f / 255.0f, 1.0f,
    };
    const float green_col[4] = {
        40.0f / 255.0f, 180.0f / 255.0f, 80.0f / 255.0f, 1.0f,
    };
    const float white[4] = { 1.0f, 1.0f, 1.0f, 1.0f };

    dust_gpu_vertex_3d quad[6];
    size_t nquad = 0;
    push_quad(quad, &nquad, ortho, 48.0f, 32.0f, 208.0f, 160.0f, 0.5f,
              base_col, 0.0f, 0.0f, 1.0f, 1.0f);
    uint32_t qid[2] = { 1u, 1u };
    dust_gpu_edge edge = { 0xFF8000u, 1.0f, 0.05f, 1u };
    dust_gpu_edge edge_half = { 0xFF8000u, 0.5f, 0.05f, 1u };
    dust_gpu_edge edge_zero = { 0xFF8000u, 0.0f, 0.05f, 1u };
    dust_gpu_edge edge_off = { 0xFF8000u, 1.0f, 0.05f, 0u };

    // Clear only with edge marking enabled.
    failed |= run_3d_edge_case(
        gpu, "clear only", NULL, 0u, NULL, NULL, 0u, 0u, 0u,
        DUST_GPU_PIXEL_RGBA8, NULL, 0u, clear, &edge, W, H, 0, 0);

    // Single-pixel quad: all 4 neighbors are background => coverage 1.0.
    dust_gpu_vertex_3d dot[6];
    size_t ndot = 0;
    push_quad(dot, &ndot, ortho, 32.0f, 32.0f, 33.0f, 33.0f, 0.5f,
              base_col, 0.0f, 0.0f, 1.0f, 1.0f);
    uint32_t dot_id[2] = { 4u, 4u };
    failed |= run_3d_edge_case(
        gpu, "single pixel coverage1 RGBA8", dot, ndot, dot_id,
        NULL, 0u, 0u, 0u, DUST_GPU_PIXEL_RGBA8, NULL, 0u, clear,
        &edge, W, H, 0, 0);
    failed |= run_3d_edge_case(
        gpu, "single pixel coverage1 BGRA8", dot, ndot, dot_id,
        NULL, 0u, 0u, 0u, DUST_GPU_PIXEL_RGBA8, NULL, 0u, clear,
        &edge, W, H, 1, 0);

    // Quad silhouettes, RGBA8/BGRA8, 256x192/256x384, alpha/coverage, disabled.
    failed |= run_3d_edge_case(
        gpu, "quad silhouette RGBA8 alpha1", quad, nquad, qid,
        NULL, 0u, 0u, 0u, DUST_GPU_PIXEL_RGBA8, NULL, 0u, clear,
        &edge, W, H, 0, 1);
    failed |= run_3d_edge_case(
        gpu, "quad silhouette BGRA8 alpha1", quad, nquad, qid,
        NULL, 0u, 0u, 0u, DUST_GPU_PIXEL_RGBA8, NULL, 0u, clear,
        &edge, W, H, 1, 1);
    failed |= run_3d_edge_case(
        gpu, "quad silhouette RGBA8 alpha0.5", quad, nquad, qid,
        NULL, 0u, 0u, 0u, DUST_GPU_PIXEL_RGBA8, NULL, 0u, clear,
        &edge_half, W, H, 0, 1);
    failed |= run_3d_edge_case(
        gpu, "quad silhouette alpha0 unchanged", quad, nquad, qid,
        NULL, 0u, 0u, 0u, DUST_GPU_PIXEL_RGBA8, NULL, 0u, clear,
        &edge_zero, W, H, 0, 0);
    failed |= run_3d_edge_case(
        gpu, "quad disabled unchanged", quad, nquad, qid,
        NULL, 0u, 0u, 0u, DUST_GPU_PIXEL_RGBA8, NULL, 0u, clear,
        &edge_off, W, H, 0, 0);

    // Single diagonal triangle vs background: skip only the hypotenuse band.
    dust_gpu_vertex_3d tri[3];
    tri[0] = make_vertex(ortho, 40.0f, 40.0f, 0.5f,
                         base_col[0], base_col[1], base_col[2], 1.0f, 0.0f, 0.0f);
    tri[1] = make_vertex(ortho, 200.0f, 40.0f, 0.5f,
                         base_col[0], base_col[1], base_col[2], 1.0f, 1.0f, 0.0f);
    tri[2] = make_vertex(ortho, 40.0f, 152.0f, 0.5f,
                         base_col[0], base_col[1], base_col[2], 1.0f, 0.0f, 1.0f);
    uint32_t tri_id[1] = { 9u };
    {
        size_t pixels = (size_t)W * H;
        uint8_t *got = malloc(pixels * 4u);
        uint8_t *exp = malloc(pixels * 4u);
        if (!got || !exp) {
            free(got);
            free(exp);
            return fail("3D edge triangle OOM", gpu);
        }
        if (cpu_render_3d_edge(exp, W, H, clear, tri, 3u, tri_id,
                               NULL, 0u, 0u, 0, &edge) != 0) {
            free(got);
            free(exp);
            return fail("3D edge triangle CPU reference", gpu);
        }
        if (dust_gpu_render_3d_edge(
                gpu, tri, 3u, tri_id, 1u, NULL, 0u, 0u, 0u,
                DUST_GPU_PIXEL_RGBA8, 0u, clear, &edge, got, pixels * 4u,
                W, H, DUST_GPU_PIXEL_RGBA8) != 0) {
            failed |= fail("3D edge triangle", gpu);
        } else {
            const double seg[2][4] = {
                { 200.0, 40.0, 40.0, 152.0 }, { 0.0, 0.0, 0.0, 0.0 },
            };
            failed |= compare_skip_segments(
                "3D edge single triangle", got, exp, W, H, seg, 1,
                2.5, 1, gpu);
            if (!failed) printf("PASS 3D edge single triangle silhouette (tol 1)\n");
        }
        free(got);
        free(exp);
    }

    // Two overlapping triangles with different IDs: interior seam marked.
    dust_gpu_vertex_3d tris[6];
    tris[0] = make_vertex(ortho, 40.0f, 48.0f, 0.5f,
                          base_col[0], base_col[1], base_col[2], 1.0f, 0.0f, 0.0f);
    tris[1] = make_vertex(ortho, 200.0f, 48.0f, 0.5f,
                          base_col[0], base_col[1], base_col[2], 1.0f, 1.0f, 0.0f);
    tris[2] = make_vertex(ortho, 40.0f, 152.0f, 0.5f,
                          base_col[0], base_col[1], base_col[2], 1.0f, 0.0f, 1.0f);
    tris[3] = make_vertex(ortho, 72.0f, 96.0f, 0.3f,
                          green_col[0], green_col[1], green_col[2], 1.0f, 0.0f, 0.0f);
    tris[4] = make_vertex(ortho, 216.0f, 96.0f, 0.3f,
                          green_col[0], green_col[1], green_col[2], 1.0f, 1.0f, 0.0f);
    tris[5] = make_vertex(ortho, 216.0f, 184.0f, 0.3f,
                          green_col[0], green_col[1], green_col[2], 1.0f, 0.0f, 1.0f);
    uint32_t tris_ids[2] = { 1u, 2u };
    {
        size_t pixels = (size_t)W * H;
        uint8_t *got = malloc(pixels * 4u);
        uint8_t *exp = malloc(pixels * 4u);
        if (!got || !exp) {
            free(got);
            free(exp);
            return fail("3D edge overlap triangles OOM", gpu);
        }
        if (cpu_render_3d_edge(exp, W, H, clear, tris, 6u, tris_ids,
                               NULL, 0u, 0u, 0, &edge) != 0) {
            free(got);
            free(exp);
            return fail("3D edge overlap triangles CPU reference", gpu);
        }
        if (dust_gpu_render_3d_edge(
                gpu, tris, 6u, tris_ids, 2u, NULL, 0u, 0u, 0u,
                DUST_GPU_PIXEL_RGBA8, 0u, clear, &edge, got, pixels * 4u,
                W, H, DUST_GPU_PIXEL_RGBA8) != 0) {
            failed |= fail("3D edge overlap triangles", gpu);
        } else {
            const double seg[2][4] = {
                { 200.0, 48.0, 40.0, 152.0 },
                { 72.0, 96.0, 216.0, 184.0 },
            };
            failed |= compare_skip_segments(
                "3D edge overlap triangles different IDs", got, exp, W, H,
                seg, 2, 2.5, 1, gpu);
            if (!failed) printf("PASS 3D edge overlap triangles different IDs (tol 1)\n");
        }
        free(got);
        free(exp);
    }

    // Two overlapping axis-aligned quads with different IDs (exact interior seam).
    dust_gpu_vertex_3d oq[12];
    size_t noq = 0;
    push_quad(oq, &noq, ortho, 32.0f, 32.0f, 160.0f, 112.0f, 0.5f,
              base_col, 0.0f, 0.0f, 1.0f, 1.0f);
    push_quad(oq, &noq, ortho, 96.0f, 64.0f, 224.0f, 144.0f, 0.4f,
              green_col, 0.0f, 0.0f, 1.0f, 1.0f);
    uint32_t oq_ids[4] = { 1u, 1u, 2u, 2u };
    failed |= run_3d_edge_case(
        gpu, "overlapping quads different IDs", oq, noq, oq_ids,
        NULL, 0u, 0u, 0u, DUST_GPU_PIXEL_RGBA8, NULL, 0u, clear,
        &edge, W, H, 0, 1);

    // Same-ID adjacent quads at the same depth: no seam edge.
    dust_gpu_vertex_3d same[12];
    size_t nsame = 0;
    push_quad(same, &nsame, ortho, 64.0f, 48.0f, 128.0f, 112.0f, 0.5f,
              base_col, 0.0f, 0.0f, 1.0f, 1.0f);
    push_quad(same, &nsame, ortho, 128.0f, 48.0f, 192.0f, 112.0f, 0.5f,
              base_col, 0.0f, 0.0f, 1.0f, 1.0f);
    uint32_t same_ids[4] = { 7u, 7u, 7u, 7u };
    failed |= run_3d_edge_case(
        gpu, "same ID adjacent quads no seam", same, nsame, same_ids,
        NULL, 0u, 0u, 0u, DUST_GPU_PIXEL_RGBA8, NULL, 0u, clear,
        &edge, W, H, 0, 1);

    // Same-ID depth discontinuity with threshold below/above |0.7 - 0.3|.
    dust_gpu_vertex_3d dq[12];
    size_t ndq = 0;
    push_quad(dq, &ndq, ortho, 64.0f, 48.0f, 128.0f, 112.0f, 0.3f,
              base_col, 0.0f, 0.0f, 1.0f, 1.0f);
    push_quad(dq, &ndq, ortho, 128.0f, 48.0f, 192.0f, 112.0f, 0.7f,
              base_col, 0.0f, 0.0f, 1.0f, 1.0f);
    uint32_t dq_ids[4] = { 3u, 3u, 3u, 3u };
    dust_gpu_edge dth_lo = { 0xFF8000u, 1.0f, 0.2f, 1u };
    dust_gpu_edge dth_hi = { 0xFF8000u, 1.0f, 0.5f, 1u };
    failed |= run_3d_edge_case(
        gpu, "same ID depth seam marked (0.2 < 0.4)", dq, ndq, dq_ids,
        NULL, 0u, 0u, 0u, DUST_GPU_PIXEL_RGBA8, NULL, 0u, clear,
        &dth_lo, W, H, 0, 1);
    failed |= run_3d_edge_case(
        gpu, "same ID depth seam suppressed (0.5 >= 0.4)", dq, ndq, dq_ids,
        NULL, 0u, 0u, 0u, DUST_GPU_PIXEL_RGBA8, NULL, 0u, clear,
        &dth_hi, W, H, 0, 1);

    // Textured solid/textured edge path, RGBA8/BGRA8.
    uint8_t tex[16u * 16u * 4u];
    uint8_t tex_bgra[16u * 16u * 4u];
    make_tex3d(tex, 16u, 16u);
    rgba_to_bgra(tex, tex_bgra, 16u * 16u);
    dust_gpu_vertex_3d tquad[6];
    size_t ntquad = 0;
    push_quad(tquad, &ntquad, ortho, 40.0f, 30.0f, 168.0f, 158.0f, 0.5f,
              white, 0.0f, 0.0f, 1.0f, 1.0f);
    uint32_t tq_ids[2] = { 2u, 2u };
    dust_gpu_edge edge_tex = { 0x20C0FFu, 0.8f, 0.05f, 1u };
    failed |= run_3d_edge_case(
        gpu, "textured RGBA8", tquad, ntquad, tq_ids,
        tex, sizeof(tex), 16u, 16u, DUST_GPU_PIXEL_RGBA8, tex,
        0u, clear, &edge_tex, W, H, 0, 1);
    failed |= run_3d_edge_case(
        gpu, "textured BGRA8", tquad, ntquad, tq_ids,
        tex_bgra, sizeof(tex_bgra), 16u, 16u, DUST_GPU_PIXEL_BGRA8, tex,
        0u, clear, &edge_tex, W, H, 1, 1);

    // Paletted 4bpp/8bpp edge path, RGBA8/BGRA8.
    uint16_t palette[256];
    test_rng_state = 0xE0D6E001u;
    gen_pal3d_palette(palette);
    uint8_t pal4[16u * 8u];
    uint8_t pal8[16u * 16u];
    gen_pal3d_texture(pal4, 16u, 16u, 4u);
    gen_pal3d_texture(pal8, 16u, 16u, 8u);
    dust_gpu_vertex_3d pquad[6];
    size_t npquad = 0;
    push_quad(pquad, &npquad, ortho, 40.0f, 30.0f, 168.0f, 158.0f, 0.5f,
              white, 0.0f, 0.0f, 1.0f, 1.0f);
    uint32_t pq_ids[2] = { 3u, 3u };
    dust_gpu_edge edge_pal = { 0x20C0FFu, 0.75f, 0.05f, 1u };
    failed |= run_3d_pal_edge_case(
        gpu, "4bpp RGBA8", pquad, npquad, pq_ids,
        pal4, sizeof(pal4), 16u, 16u, 4u, palette, 2u,
        DUST_GPU_3D_TEX_CLAMP, 0u, clear, &edge_pal, W, H, 0, 1);
    failed |= run_3d_pal_edge_case(
        gpu, "8bpp BGRA8", pquad, npquad, pq_ids,
        pal8, sizeof(pal8), 16u, 16u, 8u, palette, 0u,
        DUST_GPU_3D_TEX_CLAMP, 0u, clear, &edge_pal, W, H, 1, 1);

    // Blended 3D + edge marking (blend ±1 plus edge ±1 => tolerance 2).
    const float blend_col[4] = {
        base_col[0], base_col[1], base_col[2], 128.0f / 255.0f,
    };
    dust_gpu_vertex_3d bquad[6];
    size_t nbquad = 0;
    push_quad(bquad, &nbquad, ortho, 48.0f, 32.0f, 208.0f, 160.0f, 0.5f,
              blend_col, 0.0f, 0.0f, 1.0f, 1.0f);
    failed |= run_3d_edge_case(
        gpu, "alpha blend + edge", bquad, nbquad, qid,
        NULL, 0u, 0u, 0u, DUST_GPU_PIXEL_RGBA8, NULL, 1u, clear,
        &edge, W, H, 0, 2);

    // 256x384 targets, RGBA8/BGRA8.
    const uint32_t W2 = 256u, H2 = 384u;
    float ortho2[4][4];
    ortho_pixel_matrix(ortho2, (float)W2, (float)H2);
    dust_gpu_vertex_3d q384[6];
    size_t nq384 = 0;
    push_quad(q384, &nq384, ortho2, 16.0f, 20.0f, 240.0f, 356.0f, 0.55f,
              base_col, 0.0f, 0.0f, 1.0f, 1.0f);
    uint32_t q384_ids[2] = { 5u, 5u };
    dust_gpu_edge edge384 = { 0xFF8000u, 0.9f, 0.1f, 1u };
    failed |= run_3d_edge_case(
        gpu, "256x384 RGBA8", q384, nq384, q384_ids,
        NULL, 0u, 0u, 0u, DUST_GPU_PIXEL_RGBA8, NULL, 0u, clear,
        &edge384, W2, H2, 0, 1);
    failed |= run_3d_edge_case(
        gpu, "256x384 BGRA8", q384, nq384, q384_ids,
        NULL, 0u, 0u, 0u, DUST_GPU_PIXEL_RGBA8, NULL, 0u, clear,
        &edge384, W2, H2, 1, 1);
    failed |= run_3d_pal_edge_case(
        gpu, "paletted 256x384 BGRA8", q384, nq384, q384_ids,
        pal4, sizeof(pal4), 16u, 16u, 4u, palette, 1u,
        DUST_GPU_3D_TEX_CLAMP, 0u, clear, &edge_pal, W2, H2, 1, 1);

    // Invalid edge inputs.
    size_t pixels = (size_t)W * H;
    uint8_t *scratch = malloc(pixels * 4u);
    if (!scratch) {
        fprintf(stderr, "FAIL: 3D edge invalid-input OOM\n");
        return 1;
    }
    const uint32_t zero_ids[2] = { 5u, 0u };
    const dust_gpu_edge bad_edges[] = {
        { 0xFFFFFFu, 0.5f, 0.1f, 2u },
        { 0xFFFFFFu, -0.01f, 0.1f, 1u },
        { 0xFFFFFFu, 1.01f, 0.1f, 1u },
        { 0xFFFFFFu, NAN, 0.1f, 1u },
        { 0xFFFFFFu, 0.5f, -0.001f, 1u },
        { 0xFFFFFFu, 0.5f, NAN, 1u },
        { 0xFFFFFFu, 0.5f, INFINITY, 1u },
    };
    if (dust_gpu_render_3d_edge(
            gpu, quad, nquad, qid, 2u, NULL, 0u, 0u, 0u,
            DUST_GPU_PIXEL_RGBA8, 0u, clear, NULL, scratch, pixels * 4u,
            W, H, DUST_GPU_PIXEL_RGBA8) == 0) {
        fprintf(stderr, "FAIL: 3D edge accepted null edge descriptor\n");
        failed = 1;
    }
    if (dust_gpu_render_3d_edge(
            gpu, quad, nquad, NULL, 2u, NULL, 0u, 0u, 0u,
            DUST_GPU_PIXEL_RGBA8, 0u, clear, &edge, scratch, pixels * 4u,
            W, H, DUST_GPU_PIXEL_RGBA8) == 0) {
        fprintf(stderr, "FAIL: 3D edge accepted null polygon ids\n");
        failed = 1;
    }
    if (dust_gpu_render_3d_edge(
            gpu, quad, nquad, qid, 1u, NULL, 0u, 0u, 0u,
            DUST_GPU_PIXEL_RGBA8, 0u, clear, &edge, scratch, pixels * 4u,
            W, H, DUST_GPU_PIXEL_RGBA8) == 0) {
        fprintf(stderr, "FAIL: 3D edge accepted polygon id count mismatch\n");
        failed = 1;
    }
    if (dust_gpu_render_3d_edge(
            gpu, quad, nquad, zero_ids, 2u, NULL, 0u, 0u, 0u,
            DUST_GPU_PIXEL_RGBA8, 0u, clear, &edge, scratch, pixels * 4u,
            W, H, DUST_GPU_PIXEL_RGBA8) == 0) {
        fprintf(stderr, "FAIL: 3D edge accepted polygon id 0\n");
        failed = 1;
    }
    for (size_t i = 0; i < sizeof(bad_edges) / sizeof(bad_edges[0]); i++) {
        if (dust_gpu_render_3d_edge(
                gpu, quad, nquad, qid, 2u, NULL, 0u, 0u, 0u,
                DUST_GPU_PIXEL_RGBA8, 0u, clear, &bad_edges[i], scratch,
                pixels * 4u, W, H, DUST_GPU_PIXEL_RGBA8) == 0) {
            fprintf(stderr, "FAIL: 3D edge accepted invalid edge %zu\n", i);
            failed = 1;
        }
    }
    if (dust_gpu_render_3d_paletted_edge(
            gpu, pquad, npquad, pq_ids, 2u, pal4, sizeof(pal4), 16u, 16u,
            4u, palette, 256u, 2u, DUST_GPU_3D_TEX_CLAMP, 0u, clear, NULL,
            scratch, pixels * 4u, W, H, DUST_GPU_PIXEL_RGBA8) == 0) {
        fprintf(stderr, "FAIL: paletted edge accepted null edge descriptor\n");
        failed = 1;
    }
    if (dust_gpu_render_3d_paletted_edge(
            gpu, pquad, npquad, zero_ids, 2u, pal4, sizeof(pal4), 16u, 16u,
            4u, palette, 256u, 2u, DUST_GPU_3D_TEX_CLAMP, 0u, clear, &edge,
            scratch, pixels * 4u, W, H, DUST_GPU_PIXEL_RGBA8) == 0) {
        fprintf(stderr, "FAIL: paletted edge accepted polygon id 0\n");
        failed = 1;
    }
    if (dust_gpu_render_3d_paletted_edge(
            gpu, pquad, npquad, pq_ids, 2u, pal4, sizeof(pal4), 16u, 16u,
            4u, palette, 256u, 2u, DUST_GPU_3D_TEX_CLAMP, 0u, clear,
            &bad_edges[0], scratch, pixels * 4u, W, H,
            DUST_GPU_PIXEL_RGBA8) == 0) {
        fprintf(stderr, "FAIL: paletted edge accepted invalid edge\n");
        failed = 1;
    }
    if (!failed) printf("PASS 3D edge: invalid input rejections\n");
    free(scratch);
    return failed;
}

/* ---- OBJ sprite pipeline helpers and CPU reference ---- */

static void fill_backdrop(
    uint8_t *out, uint32_t w, uint32_t h, int dst_bgra, uint16_t backdrop
) {
    uint8_t r, g, b;
    decode_bgr555(backdrop, &r, &g, &b);
    for (size_t i = 0; i < (size_t)w * h; i++) {
        out[i * 4u + 0u] = dst_bgra ? b : r;
        out[i * 4u + 1u] = g;
        out[i * 4u + 2u] = dst_bgra ? r : b;
        out[i * 4u + 3u] = 255u;
    }
}

static void obj_store_pixel(
    uint8_t *p, int dst_bgra, int semi, uint8_t r, uint8_t g, uint8_t b,
    const dust_gpu_blend *blend
) {
    uint8_t sr = dst_bgra ? b : r;
    uint8_t sb = dst_bgra ? r : b;
    if (blend && blend->enabled && (!semi || !blend->force_alpha_blend)) {
        p[0] = cpu_blend_channel(sr, p[0], blend->eva, blend->evb);
        p[1] = cpu_blend_channel(g, p[1], blend->eva, blend->evb);
        p[2] = cpu_blend_channel(sb, p[2], blend->eva, blend->evb);
        p[3] = 255u;
        return;
    }
    if (!semi) {
        p[0] = sr;
        p[1] = g;
        p[2] = sb;
        p[3] = 255u;
        return;
    }
    p[0] = cpu_blend_half(sr, p[0]);
    p[1] = cpu_blend_half(g, p[1]);
    p[2] = cpu_blend_half(sb, p[2]);
    p[3] = 255u;
}

static void cpu_draw_objs_prio(
    uint8_t *out, uint32_t dst_w, uint32_t dst_h, int dst_bgra,
    const uint8_t *tile_data, uint32_t bpp, const uint16_t *palette,
    const dust_gpu_oam_entry *oam, size_t oam_count, int want_priority,
    uint32_t mosa_h, uint32_t mosa_v, const dust_gpu_blend *blend
) {
    uint32_t tile_bytes = bpp == 8u ? 64u : 32u;
    for (size_t i = 0; i < oam_count; i++) {
        const dust_gpu_oam_entry *e = &oam[i];
        if ((int)(e->priority != 0u) != want_priority) continue;
        uint32_t bank = (e->flags >> DUST_GPU_OAM_BANK_SHIFT) & 15u;
        int hflip = (e->flags & DUST_GPU_OAM_HFLIP) != 0u;
        int vflip = (e->flags & DUST_GPU_OAM_VFLIP) != 0u;
        int semi = e->semi_transparent != 0u;
        int32_t x0 = e->x < 0 ? 0 : (int32_t)e->x;
        int32_t y0 = e->y < 0 ? 0 : (int32_t)e->y;
        int32_t x1 = (int32_t)e->x + (int32_t)e->w;
        int32_t y1 = (int32_t)e->y + (int32_t)e->h;
        if (x1 > (int32_t)dst_w) x1 = (int32_t)dst_w;
        if (y1 > (int32_t)dst_h) y1 = (int32_t)dst_h;
        for (int32_t py = y0; py < y1; py++) {
            int32_t ly = (int32_t)mosaic_q((uint32_t)py, mosa_v) -
                         (int32_t)e->y;
            if (ly < 0 || ly >= (int32_t)e->h) continue;
            for (int32_t px = x0; px < x1; px++) {
                int32_t lx = (int32_t)mosaic_q((uint32_t)px, mosa_h) -
                             (int32_t)e->x;
                if (lx < 0 || lx >= (int32_t)e->w) continue;
                uint32_t tx = hflip ? e->w - 1u - (uint32_t)lx : (uint32_t)lx;
                uint32_t ty = vflip ? e->h - 1u - (uint32_t)ly : (uint32_t)ly;
                uint32_t tile = e->tile + (ty / 8u) * (e->w / 8u) + (tx / 8u);
                uint32_t ix = tx & 7u;
                uint32_t iy = ty & 7u;
                const uint8_t *td = tile_data + (size_t)tile * tile_bytes;
                uint32_t idx;
                if (bpp == 8u) {
                    idx = td[iy * 8u + ix];
                } else {
                    uint8_t byte = td[iy * 4u + (ix >> 1u)];
                    idx = (ix & 1u) ? (uint32_t)(byte >> 4u) : (uint32_t)(byte & 0x0Fu);
                }
                if (idx == 0u) continue;
                uint32_t pal_idx = bpp == 4u ? bank * 16u + idx : idx;
                uint8_t r, g, b;
                decode_bgr555(palette[pal_idx], &r, &g, &b);
                uint8_t *p = out + ((size_t)py * dst_w + (size_t)px) * 4u;
                obj_store_pixel(p, dst_bgra, semi, r, g, b, blend);
            }
        }
    }
}

static void cpu_draw_objs(
    uint8_t *out, uint32_t dst_w, uint32_t dst_h, int dst_bgra,
    const uint8_t *tile_data, uint32_t bpp, const uint16_t *palette,
    const dust_gpu_oam_entry *oam, size_t oam_count
) {
    cpu_draw_objs_prio(out, dst_w, dst_h, dst_bgra, tile_data, bpp, palette,
                       oam, oam_count, 1, 0u, 0u, NULL);
    cpu_draw_objs_prio(out, dst_w, dst_h, dst_bgra, tile_data, bpp, palette,
                       oam, oam_count, 0, 0u, 0u, NULL);
}

static void gen_obj_tiles(uint8_t *tile_data, uint32_t bpp, uint32_t tile_count) {
    uint32_t tile_bytes = bpp == 8u ? 64u : 32u;
    memset(tile_data, 0, (size_t)tile_count * tile_bytes);
    for (uint32_t t = 0; t < tile_count; t++) {
        uint8_t *td = tile_data + (size_t)t * tile_bytes;
        for (uint32_t y = 0; y < 8u; y++) {
            for (uint32_t x = 0; x < 8u; x++) {
                uint32_t maxc = bpp == 8u ? 255u : 15u;
                uint32_t idx = 1u + ((t * 7u + x * 5u + y * 3u) % maxc);
                if ((x == 1u && y == 1u) || (x == 6u && y == 4u)) idx = 0u;
                if (bpp == 8u) {
                    td[y * 8u + x] = (uint8_t)idx;
                } else if (x & 1u) {
                    td[y * 4u + (x >> 1u)] |= (uint8_t)(idx << 4u);
                } else {
                    td[y * 4u + (x >> 1u)] |= (uint8_t)idx;
                }
            }
        }
    }
}

static int oam_has_semi(const dust_gpu_oam_entry *oam, size_t oam_count) {
    for (size_t i = 0; i < oam_count; i++) {
        if (oam[i].semi_transparent != 0u) return 1;
    }
    return 0;
}

static int run_obj_case(
    dust_gpu_handle gpu, const char *name,
    const uint8_t *tile_data, size_t tile_data_len, uint32_t bpp,
    const uint16_t *palette, const dust_gpu_oam_entry *oam, size_t oam_count,
    uint16_t backdrop, uint32_t dst_w, uint32_t dst_h, int dst_bgra
) {
    int tol = oam_has_semi(oam, oam_count) ? 1 : 0;
    size_t pixels = (size_t)dst_w * dst_h;
    uint8_t *got = malloc(pixels * 4u);
    uint8_t *exp = malloc(pixels * 4u);
    if (!got || !exp) {
        free(got);
        free(exp);
        fprintf(stderr, "FAIL: %s out of memory\n", name);
        return 1;
    }
    fill_backdrop(exp, dst_w, dst_h, dst_bgra, backdrop);
    cpu_draw_objs(exp, dst_w, dst_h, dst_bgra, tile_data, bpp, palette, oam, oam_count);
    int rc = dust_gpu_render_objs(
        gpu, tile_data, tile_data_len, bpp, palette, 256u,
        oam, oam_count, backdrop,
        got, pixels * 4u, dst_w, dst_h,
        dst_bgra ? DUST_GPU_PIXEL_BGRA8 : DUST_GPU_PIXEL_RGBA8);
    int failed;
    if (rc != 0) {
        failed = fail(name, gpu);
    } else if (tol > 0) {
        failed = compare_tolerance(name, got, exp, dst_w, dst_h, tol, gpu);
    } else {
        failed = compare_exact(name, got, exp, dst_w, dst_h, gpu);
    }
    if (!failed) printf("PASS obj sprites: %s\n", name);
    free(got);
    free(exp);
    return failed;
}

static int run_bg_obj_case(
    dust_gpu_handle gpu, const char *name,
    const uint8_t *bg_tile_data, size_t bg_len, uint32_t bg_bpp,
    const uint16_t *bg_palette, const uint16_t *map, uint32_t map_w, uint32_t map_h,
    uint32_t scroll_x, uint32_t scroll_y,
    const uint8_t *obj_tile_data, size_t obj_len, uint32_t obj_bpp,
    const uint16_t *obj_palette, const dust_gpu_oam_entry *oam, size_t oam_count,
    uint16_t backdrop, uint32_t dst_w, uint32_t dst_h, int dst_bgra
) {
    int tol = oam_has_semi(oam, oam_count) ? 1 : 0;
    size_t pixels = (size_t)dst_w * dst_h;
    uint8_t *got = malloc(pixels * 4u);
    uint8_t *exp = malloc(pixels * 4u);
    if (!got || !exp) {
        free(got);
        free(exp);
        fprintf(stderr, "FAIL: %s out of memory\n", name);
        return 1;
    }
    fill_backdrop(exp, dst_w, dst_h, dst_bgra, backdrop);
    cpu_draw_objs_prio(exp, dst_w, dst_h, dst_bgra, obj_tile_data, obj_bpp,
                       obj_palette, oam, oam_count, 1, 0u, 0u, NULL);
    cpu_render_bg_tilemap_mode(
        exp, dst_w, dst_h, dst_bgra, bg_tile_data, bg_bpp, bg_palette,
        map, map_w, map_h, scroll_x, scroll_y, backdrop, 0u, 0u, 1, NULL);
    cpu_draw_objs_prio(exp, dst_w, dst_h, dst_bgra, obj_tile_data, obj_bpp,
                       obj_palette, oam, oam_count, 0, 0u, 0u, NULL);
    int rc = dust_gpu_render_bg_objs(
        gpu, bg_tile_data, bg_len, bg_bpp, bg_palette, 256u,
        map, (size_t)map_w * map_h, map_w, map_h, scroll_x, scroll_y,
        obj_tile_data, obj_len, obj_bpp, obj_palette, 256u,
        oam, oam_count, backdrop,
        got, pixels * 4u, dst_w, dst_h,
        dst_bgra ? DUST_GPU_PIXEL_BGRA8 : DUST_GPU_PIXEL_RGBA8);
    int failed;
    if (rc != 0) {
        failed = fail(name, gpu);
    } else if (tol > 0) {
        failed = compare_tolerance(name, got, exp, dst_w, dst_h, tol, gpu);
    } else {
        failed = compare_exact(name, got, exp, dst_w, dst_h, gpu);
    }
    if (!failed) printf("PASS BG+OBJ composite: %s\n", name);
    free(got);
    free(exp);
    return failed;
}

static int test_objs(dust_gpu_handle gpu) {
    enum { OBJ_TILES = 64u, BG_TILES = 16u };
    static uint8_t obj_tiles4[OBJ_TILES * 32u];
    static uint8_t obj_tiles8[OBJ_TILES * 64u];
    static uint8_t bg_tiles4[BG_TILES * 32u];
    static uint8_t bg_tiles8[BG_TILES * 64u];
    uint16_t obj_palette[256];
    uint16_t bg_palette[256];
    static uint16_t map32[32u * 32u];
    const uint16_t obj_backdrop = 0x03E0u; // pure green
    const uint16_t bg_backdrop = 0x001Fu;  // pure red

    test_rng_state = 0x0B1EC7u;
    gen_obj_tiles(obj_tiles4, 4u, OBJ_TILES);
    gen_obj_tiles(obj_tiles8, 8u, OBJ_TILES);
    for (uint32_t i = 0; i < 256u; i++) obj_palette[i] = (uint16_t)(test_rng() & 0x7FFFu);
    for (uint32_t b = 0; b < 16u; b++) obj_palette[b * 16u] = 0x7FFFu;

    gen_bg_tiles(bg_tiles4, 4u, BG_TILES);
    gen_bg_tiles(bg_tiles8, 8u, BG_TILES);
    gen_bg_palette(bg_palette);
    gen_bg_map(map32, 32u, 32u, BG_TILES);

    int failed = 0;

    const dust_gpu_oam_entry single8[] = {
        { .x = 10, .y = 12, .tile = 0, .w = 8, .h = 8, .flags = 0 },
    };
    failed |= run_obj_case(gpu, "single 8x8 4bpp RGBA",
                           obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette,
                           single8, 1u, obj_backdrop, 256u, 192u, 0);

    const dust_gpu_oam_entry single8_bank[] = {
        { .x = 20, .y = 16, .tile = 3, .w = 8, .h = 8, .flags = 3u << DUST_GPU_OAM_BANK_SHIFT },
    };
    failed |= run_obj_case(gpu, "single 8x8 4bpp bank 3 BGRA",
                           obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette,
                           single8_bank, 1u, obj_backdrop, 64u, 48u, 1);

    const dust_gpu_oam_entry single16[] = {
        { .x = 32, .y = 24, .tile = 8, .w = 16, .h = 16, .flags = 0 },
    };
    failed |= run_obj_case(gpu, "single 16x16 4bpp (2x2 tiles) RGBA",
                           obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette,
                           single16, 1u, obj_backdrop, 64u, 64u, 0);

    const dust_gpu_oam_entry flips[] = {
        { .x = 4, .y = 4, .tile = 1, .w = 8, .h = 8, .flags = DUST_GPU_OAM_HFLIP },
        { .x = 16, .y = 4, .tile = 2, .w = 8, .h = 8, .flags = DUST_GPU_OAM_VFLIP },
        { .x = 28, .y = 4, .tile = 5, .w = 16, .h = 16,
          .flags = DUST_GPU_OAM_HFLIP | DUST_GPU_OAM_VFLIP | (2u << DUST_GPU_OAM_BANK_SHIFT) },
    };
    failed |= run_obj_case(gpu, "hflip/vflip/both + bank 16x16 RGBA",
                           obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette,
                           flips, 3u, obj_backdrop, 64u, 32u, 0);

    const dust_gpu_oam_entry single8_8bpp[] = {
        { .x = 33, .y = 27, .tile = 7, .w = 8, .h = 8, .flags = 0 },
    };
    failed |= run_obj_case(gpu, "single 8x8 8bpp RGBA",
                           obj_tiles8, sizeof(obj_tiles8), 8u, obj_palette,
                           single8_8bpp, 1u, obj_backdrop, 64u, 48u, 0);

    const dust_gpu_oam_entry single16_8bpp[] = {
        { .x = 8, .y = 8, .tile = 16, .w = 16, .h = 16,
          .flags = DUST_GPU_OAM_HFLIP | DUST_GPU_OAM_VFLIP | (9u << DUST_GPU_OAM_BANK_SHIFT) },
    };
    failed |= run_obj_case(gpu, "16x16 8bpp bank bits ignored BGRA",
                           obj_tiles8, sizeof(obj_tiles8), 8u, obj_palette,
                           single16_8bpp, 1u, obj_backdrop, 48u, 40u, 1);

    const dust_gpu_oam_entry overlap[] = {
        { .x = 20, .y = 20, .tile = 10, .w = 16, .h = 16, .flags = 0 },
        { .x = 24, .y = 24, .tile = 20, .w = 16, .h = 16,
          .flags = 1u << DUST_GPU_OAM_BANK_SHIFT },
        { .x = 22, .y = 22, .tile = 30, .w = 8, .h = 8,
          .flags = 2u << DUST_GPU_OAM_BANK_SHIFT },
        { .x = 28, .y = 28, .tile = 31, .w = 8, .h = 8,
          .flags = 3u << DUST_GPU_OAM_BANK_SHIFT },
    };
    failed |= run_obj_case(gpu, "multiple overlapping sprites draw order RGBA",
                           obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette,
                           overlap, 4u, obj_backdrop, 64u, 64u, 0);

    const dust_gpu_oam_entry clip_edges[] = {
        { .x = -3, .y = -5, .tile = 0, .w = 16, .h = 16, .flags = 0 },
        { .x = 251, .y = 10, .tile = 4, .w = 8, .h = 8, .flags = 0 },
        { .x = 20, .y = 189, .tile = 5, .w = 16, .h = 16, .flags = 0 },
        { .x = -100, .y = 50, .tile = 6, .w = 8, .h = 8, .flags = 0 },
        { .x = 256, .y = 50, .tile = 7, .w = 8, .h = 8, .flags = 0 },
        { .x = 100, .y = -8, .tile = 8, .w = 8, .h = 8, .flags = 0 },
        { .x = 100, .y = 192, .tile = 9, .w = 8, .h = 8, .flags = 0 },
    };
    failed |= run_obj_case(gpu, "clipping all four edges + offscreen skipped RGBA",
                           obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette,
                           clip_edges, 7u, obj_backdrop, 256u, 192u, 0);

    const dust_gpu_oam_entry sprite32[] = {
        { .x = 12, .y = 8, .tile = 0, .w = 32, .h = 32, .flags = DUST_GPU_OAM_HFLIP },
    };
    failed |= run_obj_case(gpu, "32x32 sprite (4x4 tiles) RGBA",
                           obj_tiles8, sizeof(obj_tiles8), 8u, obj_palette,
                           sprite32, 1u, obj_backdrop, 64u, 48u, 0);

    const dust_gpu_oam_entry sprite64[] = {
        { .x = 96, .y = 64, .tile = 0, .w = 64, .h = 64,
          .flags = DUST_GPU_OAM_VFLIP },
    };
    failed |= run_obj_case(gpu, "64x64 sprite (8x8 tiles) clipped RGBA",
                           obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette,
                           sprite64, 1u, obj_backdrop, 160u, 120u, 0);

    failed |= run_obj_case(gpu, "zero sprites clear backdrop RGBA",
                           obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette,
                           NULL, 0u, obj_backdrop, 16u, 12u, 0);

    // Composite OBJ over the BG tilemap layer.
    const dust_gpu_oam_entry comp_oam4[] = {
        { .x = 8, .y = 12, .tile = 0, .w = 16, .h = 16, .flags = 0 },
        { .x = 40, .y = 30, .tile = 8, .w = 32, .h = 32,
          .flags = DUST_GPU_OAM_HFLIP | (5u << DUST_GPU_OAM_BANK_SHIFT) },
        { .x = -4, .y = 180, .tile = 16, .w = 16, .h = 16, .flags = 0 },
        { .x = 248, .y = 180, .tile = 20, .w = 16, .h = 16,
          .flags = DUST_GPU_OAM_VFLIP },
    };
    failed |= run_bg_obj_case(
        gpu, "4bpp BG + 4bpp OBJ 256x192 RGBA (scroll 37,211)",
        bg_tiles4, sizeof(bg_tiles4), 4u, bg_palette, map32, 32u, 32u, 37u, 211u,
        obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette,
        comp_oam4, 4u, bg_backdrop, 256u, 192u, 0);

    const dust_gpu_oam_entry comp_oam8[] = {
        { .x = 20, .y = 20, .tile = 2, .w = 32, .h = 32, .flags = 0 },
        { .x = 200, .y = 100, .tile = 40, .w = 16, .h = 16, .flags = DUST_GPU_OAM_HFLIP },
    };
    failed |= run_bg_obj_case(
        gpu, "8bpp BG + 8bpp OBJ 256x192 BGRA (scroll 29,301)",
        bg_tiles8, sizeof(bg_tiles8), 8u, bg_palette, map32, 32u, 32u, 29u, 301u,
        obj_tiles8, sizeof(obj_tiles8), 8u, obj_palette,
        comp_oam8, 2u, bg_backdrop, 256u, 192u, 1);

    const dust_gpu_oam_entry comp_oam384[] = {
        { .x = 100, .y = 160, .tile = 24, .w = 32, .h = 32,
          .flags = DUST_GPU_OAM_VFLIP },
        { .x = 8, .y = 372, .tile = 0, .w = 16, .h = 16, .flags = 0 },
    };
    failed |= run_bg_obj_case(
        gpu, "4bpp BG + 4bpp OBJ 256x384 RGBA (top+bottom screens)",
        bg_tiles4, sizeof(bg_tiles4), 4u, bg_palette, map32, 32u, 32u, 13u, 251u,
        obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette,
        comp_oam384, 2u, bg_backdrop, 256u, 384u, 0);

    // Invalid input rejection.
    uint8_t out[16u * 12u * 4u];
    const dust_gpu_oam_entry good = single8[0];
    const dust_gpu_oam_entry bad_w = { .x = 0, .y = 0, .tile = 0, .w = 7, .h = 8 };
    const dust_gpu_oam_entry bad_h = { .x = 0, .y = 0, .tile = 0, .w = 8, .h = 72 };
    const dust_gpu_oam_entry bad_flags = { .x = 0, .y = 0, .tile = 0, .w = 8, .h = 8, .flags = 0x10u };
    const dust_gpu_oam_entry bad_tile = { .x = 0, .y = 0, .tile = OBJ_TILES, .w = 8, .h = 8 };
    const dust_gpu_oam_entry bad_span = { .x = 0, .y = 0, .tile = OBJ_TILES - 1u, .w = 16, .h = 16 };
    int rejected_all = 1;
#define EXPECT_OBJ_REJECT(expr, desc) do { \
        if ((expr) == 0) { fprintf(stderr, "FAIL: OBJ accepted %s\n", desc); rejected_all = 0; } \
    } while (0)
    EXPECT_OBJ_REJECT(dust_gpu_render_objs(
        gpu, obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette, 256u,
        &good, 1u, obj_backdrop, NULL, sizeof(out), 16u, 12u, DUST_GPU_PIXEL_RGBA8),
        "null dst");
    EXPECT_OBJ_REJECT(dust_gpu_render_objs(
        gpu, obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette, 256u,
        &good, 1u, obj_backdrop, out, sizeof(out) - 4u, 16u, 12u, DUST_GPU_PIXEL_RGBA8),
        "short dst");
    EXPECT_OBJ_REJECT(dust_gpu_render_objs(
        gpu, obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette, 256u,
        &good, 1u, obj_backdrop, out, sizeof(out), 0u, 12u, DUST_GPU_PIXEL_RGBA8),
        "zero dst width");
    EXPECT_OBJ_REJECT(dust_gpu_render_objs(
        gpu, obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette, 256u,
        &good, 1u, obj_backdrop, out, sizeof(out), 16u, 12u, (dust_gpu_pixel_format)9),
        "bad dst format");
    EXPECT_OBJ_REJECT(dust_gpu_render_objs(
        gpu, NULL, sizeof(obj_tiles4), 4u, obj_palette, 256u,
        &good, 1u, obj_backdrop, out, sizeof(out), 16u, 12u, DUST_GPU_PIXEL_RGBA8),
        "null tile data");
    EXPECT_OBJ_REJECT(dust_gpu_render_objs(
        gpu, obj_tiles4, sizeof(obj_tiles4), 4u, NULL, 256u,
        &good, 1u, obj_backdrop, out, sizeof(out), 16u, 12u, DUST_GPU_PIXEL_RGBA8),
        "null palette");
    EXPECT_OBJ_REJECT(dust_gpu_render_objs(
        gpu, obj_tiles4, sizeof(obj_tiles4) - 1u, 4u, obj_palette, 256u,
        &good, 1u, obj_backdrop, out, sizeof(out), 16u, 12u, DUST_GPU_PIXEL_RGBA8),
        "truncated tile data");
    EXPECT_OBJ_REJECT(dust_gpu_render_objs(
        gpu, obj_tiles4, sizeof(obj_tiles4), 2u, obj_palette, 256u,
        &good, 1u, obj_backdrop, out, sizeof(out), 16u, 12u, DUST_GPU_PIXEL_RGBA8),
        "bad bpp");
    EXPECT_OBJ_REJECT(dust_gpu_render_objs(
        gpu, obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette, 255u,
        &good, 1u, obj_backdrop, out, sizeof(out), 16u, 12u, DUST_GPU_PIXEL_RGBA8),
        "short palette");
    EXPECT_OBJ_REJECT(dust_gpu_render_objs(
        gpu, obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette, 256u,
        NULL, 1u, obj_backdrop, out, sizeof(out), 16u, 12u, DUST_GPU_PIXEL_RGBA8),
        "null oam list");
    EXPECT_OBJ_REJECT(dust_gpu_render_objs(
        gpu, obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette, 256u,
        &bad_w, 1u, obj_backdrop, out, sizeof(out), 16u, 12u, DUST_GPU_PIXEL_RGBA8),
        "non-multiple width");
    EXPECT_OBJ_REJECT(dust_gpu_render_objs(
        gpu, obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette, 256u,
        &bad_h, 1u, obj_backdrop, out, sizeof(out), 16u, 12u, DUST_GPU_PIXEL_RGBA8),
        "oversize height");
    EXPECT_OBJ_REJECT(dust_gpu_render_objs(
        gpu, obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette, 256u,
        &bad_flags, 1u, obj_backdrop, out, sizeof(out), 16u, 12u, DUST_GPU_PIXEL_RGBA8),
        "invalid flags");
    EXPECT_OBJ_REJECT(dust_gpu_render_objs(
        gpu, obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette, 256u,
        &bad_tile, 1u, obj_backdrop, out, sizeof(out), 16u, 12u, DUST_GPU_PIXEL_RGBA8),
        "tile index out of range");
    EXPECT_OBJ_REJECT(dust_gpu_render_objs(
        gpu, obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette, 256u,
        &bad_span, 1u, obj_backdrop, out, sizeof(out), 16u, 12u, DUST_GPU_PIXEL_RGBA8),
        "16x16 tile span out of range");
    EXPECT_OBJ_REJECT(dust_gpu_render_bg_objs(
        gpu, bg_tiles4, sizeof(bg_tiles4), 4u, bg_palette, 256u,
        map32, 32u * 32u - 1u, 32u, 32u, 0u, 0u,
        obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette, 256u,
        &good, 1u, bg_backdrop, out, sizeof(out), 16u, 12u, DUST_GPU_PIXEL_RGBA8),
        "mismatched BG map length");
    uint16_t bad_map[32u * 32u];
    memcpy(bad_map, map32, sizeof(bad_map));
    bad_map[0] = 1023u;
    EXPECT_OBJ_REJECT(dust_gpu_render_bg_objs(
        gpu, bg_tiles4, sizeof(bg_tiles4), 4u, bg_palette, 256u,
        bad_map, 32u * 32u, 32u, 32u, 0u, 0u,
        obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette, 256u,
        &good, 1u, bg_backdrop, out, sizeof(out), 16u, 12u, DUST_GPU_PIXEL_RGBA8),
        "BG map tile index out of range");
    EXPECT_OBJ_REJECT(dust_gpu_render_bg_objs(
        gpu, bg_tiles4, sizeof(bg_tiles4) - 1u, 4u, bg_palette, 256u,
        map32, 32u * 32u, 32u, 32u, 0u, 0u,
        obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette, 256u,
        &good, 1u, bg_backdrop, out, sizeof(out), 16u, 12u, DUST_GPU_PIXEL_RGBA8),
        "truncated BG tile data");
#undef EXPECT_OBJ_REJECT
    if (!rejected_all) {
        failed = 1;
    } else {
        printf("PASS obj sprites: invalid input rejections\n");
    }
    return failed;
}


static void cpu_draw_objs_affine_prio(
    uint8_t *out, uint32_t dst_w, uint32_t dst_h, int dst_bgra,
    const uint8_t *tile_data, uint32_t bpp, const uint16_t *palette,
    const dust_gpu_oam_entry *oam, size_t oam_count, int want_priority,
    uint32_t mosa_h, uint32_t mosa_v, const dust_gpu_blend *blend
) {
    uint32_t tile_bytes = bpp == 8u ? 64u : 32u;
    for (size_t i = 0; i < oam_count; i++) {
        const dust_gpu_oam_entry *e = &oam[i];
        if ((int)(e->priority != 0u) != want_priority) continue;
        uint32_t bank = (e->flags >> DUST_GPU_OAM_BANK_SHIFT) & 15u;
        int hflip = (e->flags & DUST_GPU_OAM_HFLIP) != 0u;
        int vflip = (e->flags & DUST_GPU_OAM_VFLIP) != 0u;
        int affine = (e->flags & DUST_GPU_OAM_AFFINE) != 0u;
        int dbl = (e->flags & DUST_GPU_OAM_DOUBLE_SIZE) != 0u;
        int semi = e->semi_transparent != 0u;
        int32_t bound_w = dbl ? (int32_t)e->w * 2 : (int32_t)e->w;
        int32_t bound_h = dbl ? (int32_t)e->h * 2 : (int32_t)e->h;
        int32_t pa = affine ? e->pa : 256;
        int32_t pb = affine ? e->pb : 0;
        int32_t pc = affine ? e->pc : 0;
        int32_t pd = affine ? e->pd : 256;
        int32_t cx = (int32_t)e->x + bound_w / 2;
        int32_t cy = (int32_t)e->y + bound_h / 2;
        int64_t x0 = (int32_t)e->x;
        int64_t y0 = (int32_t)e->y;
        int64_t x1 = x0 + bound_w;
        int64_t y1 = y0 + bound_h;
        if (e->clip_w != 0u && e->clip_h != 0u) {
            int64_t cx0 = (int64_t)e->clip_x;
            int64_t cy0 = (int64_t)e->clip_y;
            int64_t cx1 = cx0 + (int64_t)e->clip_w;
            int64_t cy1 = cy0 + (int64_t)e->clip_h;
            if (cx0 > x0) x0 = cx0;
            if (cy0 > y0) y0 = cy0;
            if (cx1 < x1) x1 = cx1;
            if (cy1 < y1) y1 = cy1;
        }
        if (x0 < 0) x0 = 0;
        if (y0 < 0) y0 = 0;
        if (x1 > (int64_t)dst_w) x1 = (int64_t)dst_w;
        if (y1 > (int64_t)dst_h) y1 = (int64_t)dst_h;
        for (int64_t py = y0; py < y1; py++) {
            for (int64_t px = x0; px < x1; px++) {
                int32_t qx = (int32_t)mosaic_q((uint32_t)px, mosa_h);
                int32_t qy = (int32_t)mosaic_q((uint32_t)py, mosa_v);
                int32_t dx = qx - cx;
                int32_t dy = qy - cy;
                int32_t lx_f = pa * dx + pb * dy + (int32_t)(e->w / 2u) * 256;
                int32_t ly_f = pc * dx + pd * dy + (int32_t)(e->h / 2u) * 256;
                int32_t lx = affine_floor_div256(lx_f);
                int32_t ly = affine_floor_div256(ly_f);
                if (lx < 0 || ly < 0 || lx >= (int32_t)e->w || ly >= (int32_t)e->h) {
                    continue;
                }
                uint32_t tx = (uint32_t)lx;
                uint32_t ty = (uint32_t)ly;
                if (hflip) tx = e->w - 1u - tx;
                if (vflip) ty = e->h - 1u - ty;
                uint32_t tile = e->tile + (ty / 8u) * (e->w / 8u) + (tx / 8u);
                uint32_t ix = tx & 7u;
                uint32_t iy = ty & 7u;
                const uint8_t *td = tile_data + (size_t)tile * tile_bytes;
                uint32_t idx;
                if (bpp == 8u) {
                    idx = td[iy * 8u + ix];
                } else {
                    uint8_t byte = td[iy * 4u + (ix >> 1u)];
                    idx = (ix & 1u) ? (uint32_t)(byte >> 4u) : (uint32_t)(byte & 0x0Fu);
                }
                if (idx == 0u) continue;
                uint32_t pal_idx = bpp == 4u ? bank * 16u + idx : idx;
                uint8_t r, g, b;
                decode_bgr555(palette[pal_idx], &r, &g, &b);
                uint8_t *p = out + ((size_t)py * dst_w + (size_t)px) * 4u;
                obj_store_pixel(p, dst_bgra, semi, r, g, b, blend);
            }
        }
    }
}

static void cpu_draw_objs_affine(
    uint8_t *out, uint32_t dst_w, uint32_t dst_h, int dst_bgra,
    const uint8_t *tile_data, uint32_t bpp, const uint16_t *palette,
    const dust_gpu_oam_entry *oam, size_t oam_count
) {
    cpu_draw_objs_affine_prio(out, dst_w, dst_h, dst_bgra, tile_data, bpp,
                              palette, oam, oam_count, 1, 0u, 0u, NULL);
    cpu_draw_objs_affine_prio(out, dst_w, dst_h, dst_bgra, tile_data, bpp,
                              palette, oam, oam_count, 0, 0u, 0u, NULL);
}

static int run_obj_affine_case(
    dust_gpu_handle gpu, const char *name,
    const uint8_t *tile_data, size_t tile_data_len, uint32_t bpp,
    const uint16_t *palette, const dust_gpu_oam_entry *oam, size_t oam_count,
    uint16_t backdrop, uint32_t dst_w, uint32_t dst_h, int dst_bgra
) {
    int tol = oam_has_semi(oam, oam_count) ? 1 : 0;
    size_t pixels = (size_t)dst_w * dst_h;
    uint8_t *got = malloc(pixels * 4u);
    uint8_t *exp = malloc(pixels * 4u);
    if (!got || !exp) {
        free(got);
        free(exp);
        fprintf(stderr, "FAIL: %s out of memory\n", name);
        return 1;
    }
    fill_backdrop(exp, dst_w, dst_h, dst_bgra, backdrop);
    cpu_draw_objs_affine(exp, dst_w, dst_h, dst_bgra, tile_data, bpp, palette,
                         oam, oam_count);
    int rc = dust_gpu_render_objs_affine(
        gpu, tile_data, tile_data_len, bpp, palette, 256u,
        oam, oam_count, backdrop,
        got, pixels * 4u, dst_w, dst_h,
        dst_bgra ? DUST_GPU_PIXEL_BGRA8 : DUST_GPU_PIXEL_RGBA8);
    int failed;
    if (rc != 0) {
        failed = fail(name, gpu);
    } else if (tol > 0) {
        failed = compare_tolerance(name, got, exp, dst_w, dst_h, tol, gpu);
    } else {
        failed = compare_exact(name, got, exp, dst_w, dst_h, gpu);
    }
    if (!failed) printf("PASS affine obj: %s\n", name);
    free(got);
    free(exp);
    return failed;
}

static int run_bg_obj_affine_case(
    dust_gpu_handle gpu, const char *name,
    const uint8_t *bg_tile_data, size_t bg_len, uint32_t bg_bpp,
    const uint16_t *bg_palette, const uint16_t *map, uint32_t map_w, uint32_t map_h,
    uint32_t scroll_x, uint32_t scroll_y,
    const uint8_t *obj_tile_data, size_t obj_len, uint32_t obj_bpp,
    const uint16_t *obj_palette, const dust_gpu_oam_entry *oam, size_t oam_count,
    uint16_t backdrop, uint32_t dst_w, uint32_t dst_h, int dst_bgra
) {
    int tol = oam_has_semi(oam, oam_count) ? 1 : 0;
    size_t pixels = (size_t)dst_w * dst_h;
    uint8_t *got = malloc(pixels * 4u);
    uint8_t *exp = malloc(pixels * 4u);
    if (!got || !exp) {
        free(got);
        free(exp);
        fprintf(stderr, "FAIL: %s out of memory\n", name);
        return 1;
    }
    fill_backdrop(exp, dst_w, dst_h, dst_bgra, backdrop);
    cpu_draw_objs_affine_prio(exp, dst_w, dst_h, dst_bgra, obj_tile_data,
                              obj_bpp, obj_palette, oam, oam_count, 1, 0u, 0u, NULL);
    cpu_render_bg_tilemap_mode(
        exp, dst_w, dst_h, dst_bgra, bg_tile_data, bg_bpp, bg_palette,
        map, map_w, map_h, scroll_x, scroll_y, backdrop, 0u, 0u, 1, NULL);
    cpu_draw_objs_affine_prio(exp, dst_w, dst_h, dst_bgra, obj_tile_data,
                              obj_bpp, obj_palette, oam, oam_count, 0, 0u, 0u, NULL);
    int rc = dust_gpu_render_bg_objs_affine(
        gpu, bg_tile_data, bg_len, bg_bpp, bg_palette, 256u,
        map, (size_t)map_w * map_h, map_w, map_h, scroll_x, scroll_y,
        obj_tile_data, obj_len, obj_bpp, obj_palette, 256u,
        oam, oam_count, backdrop,
        got, pixels * 4u, dst_w, dst_h,
        dst_bgra ? DUST_GPU_PIXEL_BGRA8 : DUST_GPU_PIXEL_RGBA8);
    int failed;
    if (rc != 0) {
        failed = fail(name, gpu);
    } else if (tol > 0) {
        failed = compare_tolerance(name, got, exp, dst_w, dst_h, tol, gpu);
    } else {
        failed = compare_exact(name, got, exp, dst_w, dst_h, gpu);
    }
    if (!failed) printf("PASS BG+affine OBJ: %s\n", name);
    free(got);
    free(exp);
    return failed;
}

static int test_objs_affine(dust_gpu_handle gpu) {
    enum { OBJ_TILES = 64u, BG_TILES = 16u };
    static uint8_t obj_tiles4[OBJ_TILES * 32u];
    static uint8_t obj_tiles8[OBJ_TILES * 64u];
    static uint8_t bg_tiles4[BG_TILES * 32u];
    static uint8_t bg_tiles8[BG_TILES * 64u];
    uint16_t obj_palette[256];
    uint16_t bg_palette[256];
    static uint16_t map32[32u * 32u];
    const uint16_t obj_backdrop = 0x03E0u; // pure green
    const uint16_t bg_backdrop = 0x001Fu;  // pure red

    test_rng_state = 0x0B1EC7A1u;
    gen_obj_tiles(obj_tiles4, 4u, OBJ_TILES);
    gen_obj_tiles(obj_tiles8, 8u, OBJ_TILES);
    gen_bg_tiles(bg_tiles8, 8u, BG_TILES);
    gen_bg_tiles(bg_tiles4, 4u, BG_TILES);
    for (uint32_t i = 0; i < 256u; i++) {
        obj_palette[i] = (uint16_t)(test_rng() & 0x7FFFu);
        bg_palette[i] = (uint16_t)(test_rng() & 0x7FFFu);
    }
    for (uint32_t b = 0; b < 16u; b++) {
        obj_palette[b * 16u] = 0x7FFFu;
        bg_palette[b * 16u] = 0x7FFFu;
    }
    gen_bg_map(map32, 32u, 32u, BG_TILES);

    int failed = 0;

    // Identity/translation and normal entries in the affine entry point.
    const dust_gpu_oam_entry ident[] = {
        { .x = 20, .y = 16, .tile = 3, .w = 8, .h = 8,
          .flags = DUST_GPU_OAM_AFFINE,
          .pa = 256, .pb = 0, .pc = 0, .pd = 256 },
        { .x = 4, .y = 30, .tile = 10, .w = 16, .h = 8,
          .flags = 2u << DUST_GPU_OAM_BANK_SHIFT },
    };
    failed |= run_obj_affine_case(gpu, "identity/translation + normal entry 4bpp RGBA",
        obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette,
        ident, 2u, obj_backdrop, 64u, 48u, 0);

    const dust_gpu_oam_entry ident8[] = {
        { .x = 12, .y = 9, .tile = 20, .w = 16, .h = 16,
          .flags = DUST_GPU_OAM_AFFINE,
          .pa = 256, .pb = 0, .pc = 0, .pd = 256 },
    };
    failed |= run_obj_affine_case(gpu, "identity 16x16 8bpp bank ignored BGRA",
        obj_tiles8, sizeof(obj_tiles8), 8u, obj_palette,
        ident8, 1u, obj_backdrop, 64u, 48u, 1);

    // Scale 2x (pa=128) and 0.5x (pa=512), plus double-size bounds.
    const dust_gpu_oam_entry scale2[] = {
        { .x = 8, .y = 8, .tile = 0, .w = 16, .h = 16,
          .flags = DUST_GPU_OAM_AFFINE | (3u << DUST_GPU_OAM_BANK_SHIFT),
          .pa = 128, .pb = 0, .pc = 0, .pd = 128 },
    };
    failed |= run_obj_affine_case(gpu, "scale 2x normal bounds 16x16 4bpp RGBA",
        obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette,
        scale2, 1u, obj_backdrop, 64u, 48u, 0);

    const dust_gpu_oam_entry scale2_dbl[] = {
        { .x = 8, .y = 8, .tile = 4, .w = 8, .h = 8,
          .flags = DUST_GPU_OAM_AFFINE | DUST_GPU_OAM_DOUBLE_SIZE,
          .pa = 128, .pb = 0, .pc = 0, .pd = 128 },
    };
    failed |= run_obj_affine_case(gpu, "scale 2x double-size 8x8->16x16 RGBA",
        obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette,
        scale2_dbl, 1u, obj_backdrop, 64u, 48u, 0);

    const dust_gpu_oam_entry scale_half[] = {
        { .x = 4, .y = 4, .tile = 0, .w = 32, .h = 32,
          .flags = DUST_GPU_OAM_AFFINE,
          .pa = 512, .pb = 0, .pc = 0, .pd = 512 },
    };
    failed |= run_obj_affine_case(gpu, "scale 0.5x 32x32 8bpp BGRA",
        obj_tiles8, sizeof(obj_tiles8), 8u, obj_palette,
        scale_half, 1u, obj_backdrop, 64u, 48u, 1);

    // Rotations 90/180/270 and arbitrary 30-degree matrix.
    const dust_gpu_oam_entry rot90[] = {
        { .x = 16, .y = 8, .tile = 0, .w = 16, .h = 16,
          .flags = DUST_GPU_OAM_AFFINE,
          .pa = 0, .pb = 256, .pc = -256, .pd = 0 },
    };
    failed |= run_obj_affine_case(gpu, "rotation 90deg 16x16 RGBA",
        obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette,
        rot90, 1u, obj_backdrop, 64u, 48u, 0);

    const dust_gpu_oam_entry rot180[] = {
        { .x = 12, .y = 12, .tile = 0, .w = 16, .h = 16,
          .flags = DUST_GPU_OAM_AFFINE,
          .pa = -256, .pb = 0, .pc = 0, .pd = -256 },
    };
    failed |= run_obj_affine_case(gpu, "rotation 180deg 16x16 RGBA",
        obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette,
        rot180, 1u, obj_backdrop, 64u, 48u, 0);

    const dust_gpu_oam_entry rot270[] = {
        { .x = 16, .y = 8, .tile = 0, .w = 16, .h = 16,
          .flags = DUST_GPU_OAM_AFFINE | (5u << DUST_GPU_OAM_BANK_SHIFT),
          .pa = 0, .pb = -256, .pc = 256, .pd = 0 },
    };
    failed |= run_obj_affine_case(gpu, "rotation 270deg 16x16 bank 5 BGRA",
        obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette,
        rot270, 1u, obj_backdrop, 64u, 48u, 1);

    const dust_gpu_oam_entry rot30[] = {
        { .x = 8, .y = 8, .tile = 8, .w = 32, .h = 32,
          .flags = DUST_GPU_OAM_AFFINE,
          .pa = 222, .pb = -128, .pc = 128, .pd = 222 },
    };
    failed |= run_obj_affine_case(gpu, "arbitrary 30deg 32x32 4bpp RGBA",
        obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette,
        rot30, 1u, obj_backdrop, 64u, 64u, 0);

    // Flips combined with matrix, non-square sprite.
    const dust_gpu_oam_entry flips_aff[] = {
        { .x = 8, .y = 8, .tile = 2, .w = 16, .h = 8,
          .flags = DUST_GPU_OAM_AFFINE | DUST_GPU_OAM_HFLIP | DUST_GPU_OAM_VFLIP |
                   (7u << DUST_GPU_OAM_BANK_SHIFT),
          .pa = 0, .pb = 256, .pc = -256, .pd = 0 },
        { .x = 30, .y = 8, .tile = 12, .w = 16, .h = 8,
          .flags = DUST_GPU_OAM_AFFINE | DUST_GPU_OAM_HFLIP,
          .pa = 200, .pb = 64, .pc = -64, .pd = 200 },
    };
    failed |= run_obj_affine_case(gpu, "hflip/vflip combined with rotation 16x8 4bpp",
        obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette,
        flips_aff, 2u, obj_backdrop, 64u, 48u, 0);

    // Edge clipping, partial offscreen, and fully offscreen entries.
    const dust_gpu_oam_entry clip_edges[] = {
        { .x = -6, .y = -5, .tile = 0, .w = 16, .h = 16,
          .flags = DUST_GPU_OAM_AFFINE,
          .pa = 222, .pb = -128, .pc = 128, .pd = 222 },
        { .x = 250, .y = 10, .tile = 0, .w = 16, .h = 16,
          .flags = DUST_GPU_OAM_AFFINE,
          .pa = 0, .pb = 256, .pc = -256, .pd = 0 },
        { .x = 10, .y = 185, .tile = 2, .w = 16, .h = 16,
          .flags = DUST_GPU_OAM_AFFINE,
          .pa = -256, .pb = 0, .pc = 0, .pd = -256 },
        { .x = 240, .y = 176, .tile = 4, .w = 32, .h = 32,
          .flags = DUST_GPU_OAM_AFFINE | DUST_GPU_OAM_DOUBLE_SIZE,
          .pa = 128, .pb = 0, .pc = 0, .pd = 128 },
        { .x = 400, .y = 0, .tile = 0, .w = 8, .h = 8,
          .flags = DUST_GPU_OAM_AFFINE,
          .pa = 256, .pb = 0, .pc = 0, .pd = 256 },
        { .x = -40, .y = -40, .tile = 0, .w = 16, .h = 16,
          .flags = DUST_GPU_OAM_AFFINE,
          .pa = 256, .pb = 0, .pc = 0, .pd = 256 },
    };
    failed |= run_obj_affine_case(gpu, "edge clipping/partial offscreen/offscreen skip 256x192 RGBA",
        obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette,
        clip_edges, 6u, obj_backdrop, 256u, 192u, 0);

    // Optional per-sprite clip box.
    const dust_gpu_oam_entry clip_box[] = {
        { .x = 10, .y = 10, .tile = 4, .w = 16, .h = 16,
          .flags = DUST_GPU_OAM_AFFINE,
          .pa = 256, .pb = 0, .pc = 0, .pd = 256,
          .clip_x = 12, .clip_y = 14, .clip_w = 6u, .clip_h = 5u },
        { .x = 30, .y = 10, .tile = 4, .w = 16, .h = 16,
          .flags = DUST_GPU_OAM_AFFINE | DUST_GPU_OAM_DOUBLE_SIZE,
          .pa = 128, .pb = 0, .pc = 0, .pd = 128,
          .clip_x = 20, .clip_y = 12, .clip_w = 14u, .clip_h = 12u },
        { .x = 0, .y = 30, .tile = 0, .w = 8, .h = 8,
          .flags = DUST_GPU_OAM_AFFINE,
          .pa = 256, .pb = 0, .pc = 0, .pd = 256,
          .clip_x = 0, .clip_y = 0, .clip_w = 0, .clip_h = 8u },
    };
    failed |= run_obj_affine_case(gpu, "per-sprite clip box (including disabled clip) RGBA",
        obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette,
        clip_box, 3u, obj_backdrop, 64u, 48u, 0);

    // Overlap order with mixed normal/affine sprites.
    const dust_gpu_oam_entry overlap[] = {
        { .x = 8, .y = 8, .tile = 0, .w = 16, .h = 16,
          .flags = DUST_GPU_OAM_AFFINE | DUST_GPU_OAM_HFLIP,
          .pa = 128, .pb = 0, .pc = 0, .pd = 128 },
        { .x = 12, .y = 12, .tile = 4, .w = 16, .h = 16,
          .flags = 2u << DUST_GPU_OAM_BANK_SHIFT },
        { .x = 16, .y = 4, .tile = 8, .w = 16, .h = 16,
          .flags = DUST_GPU_OAM_AFFINE,
          .pa = 222, .pb = -128, .pc = 128, .pd = 222 },
        { .x = 0, .y = 20, .tile = 12, .w = 8, .h = 8,
          .flags = DUST_GPU_OAM_AFFINE | (4u << DUST_GPU_OAM_BANK_SHIFT),
          .pa = 256, .pb = 0, .pc = 0, .pd = 256 },
    };
    failed |= run_obj_affine_case(gpu, "overlap draw order mixed affine/normal 4bpp RGBA",
        obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette,
        overlap, 4u, obj_backdrop, 64u, 48u, 0);

    // 256x384 target with top and bottom screen sprites.
    const dust_gpu_oam_entry tall[] = {
        { .x = 20, .y = 16, .tile = 0, .w = 32, .h = 32,
          .flags = DUST_GPU_OAM_AFFINE,
          .pa = 222, .pb = -128, .pc = 128, .pd = 222 },
        { .x = 200, .y = 150, .tile = 8, .w = 16, .h = 16,
          .flags = DUST_GPU_OAM_AFFINE | (6u << DUST_GPU_OAM_BANK_SHIFT),
          .pa = 0, .pb = 256, .pc = -256, .pd = 0 },
        { .x = 32, .y = 224, .tile = 0, .w = 64, .h = 64,
          .flags = DUST_GPU_OAM_AFFINE | DUST_GPU_OAM_HFLIP | DUST_GPU_OAM_VFLIP,
          .pa = 350, .pb = 0, .pc = 0, .pd = 300 },
    };
    failed |= run_obj_affine_case(gpu, "256x384 multiple affine sprites RGBA",
        obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette,
        tall, 3u, obj_backdrop, 256u, 384u, 0);

    const dust_gpu_oam_entry tall8[] = {
        { .x = 40, .y = 40, .tile = 8, .w = 32, .h = 32,
          .flags = DUST_GPU_OAM_AFFINE | DUST_GPU_OAM_DOUBLE_SIZE,
          .pa = 180, .pb = 80, .pc = -80, .pd = 180 },
        { .x = 80, .y = 280, .tile = 24, .w = 16, .h = 16,
          .flags = DUST_GPU_OAM_AFFINE,
          .pa = -256, .pb = 0, .pc = 0, .pd = 256 },
    };
    failed |= run_obj_affine_case(gpu, "256x384 8bpp affine double-size BGRA",
        obj_tiles8, sizeof(obj_tiles8), 8u, obj_palette,
        tall8, 2u, obj_backdrop, 256u, 384u, 1);

    failed |= run_obj_affine_case(gpu, "zero sprites clear backdrop RGBA",
        obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette,
        NULL, 0u, obj_backdrop, 16u, 12u, 0);

    // BG tilemap + affine OBJ composites.
    const dust_gpu_oam_entry comp4[] = {
        { .x = 12, .y = 8, .tile = 0, .w = 32, .h = 32,
          .flags = DUST_GPU_OAM_AFFINE | DUST_GPU_OAM_HFLIP |
                   (5u << DUST_GPU_OAM_BANK_SHIFT),
          .pa = 222, .pb = -128, .pc = 128, .pd = 222 },
        { .x = -10, .y = 170, .tile = 4, .w = 32, .h = 32,
          .flags = DUST_GPU_OAM_AFFINE | DUST_GPU_OAM_DOUBLE_SIZE,
          .pa = 200, .pb = 0, .pc = 0, .pd = 160 },
        { .x = 210, .y = 60, .tile = 0, .w = 16, .h = 16,
          .flags = 2u << DUST_GPU_OAM_BANK_SHIFT },
    };
    failed |= run_bg_obj_affine_case(gpu,
        "4bpp BG + affine 4bpp OBJ 256x192 RGBA",
        bg_tiles4, sizeof(bg_tiles4), 4u, bg_palette,
        map32, 32u, 32u, 13u, 45u,
        obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette,
        comp4, 3u, bg_backdrop, 256u, 192u, 0);

    const dust_gpu_oam_entry comp8[] = {
        { .x = 24, .y = 200, .tile = 8, .w = 32, .h = 32,
          .flags = DUST_GPU_OAM_AFFINE | DUST_GPU_OAM_HFLIP,
          .pa = 256, .pb = 100, .pc = -100, .pd = 256 },
        { .x = 180, .y = 300, .tile = 32, .w = 16, .h = 16,
          .flags = DUST_GPU_OAM_AFFINE | (9u << DUST_GPU_OAM_BANK_SHIFT),
          .pa = 512, .pb = 0, .pc = 0, .pd = 512 },
    };
    failed |= run_bg_obj_affine_case(gpu,
        "8bpp BG + affine 8bpp OBJ 256x384 BGRA",
        bg_tiles8, sizeof(bg_tiles8), 8u, bg_palette,
        map32, 32u, 32u, 13u, 251u,
        obj_tiles8, sizeof(obj_tiles8), 8u, obj_palette,
        comp8, 2u, bg_backdrop, 256u, 384u, 1);

    // Invalid input rejection.
    uint8_t out[16u * 12u * 4u];
    const dust_gpu_oam_entry good = ident[0];
    const dust_gpu_oam_entry bad_w = { .x = 0, .y = 0, .tile = 0, .w = 7, .h = 8,
        .flags = DUST_GPU_OAM_AFFINE, .pa = 256, .pd = 256 };
    const dust_gpu_oam_entry bad_h = { .x = 0, .y = 0, .tile = 0, .w = 8, .h = 72,
        .flags = DUST_GPU_OAM_AFFINE, .pa = 256, .pd = 256 };
    const dust_gpu_oam_entry bad_flags = { .x = 0, .y = 0, .tile = 0, .w = 8, .h = 8,
        .flags = 0x10u, .pa = 256, .pd = 256 };
    const dust_gpu_oam_entry bad_dbl = { .x = 0, .y = 0, .tile = 0, .w = 8, .h = 8,
        .flags = DUST_GPU_OAM_DOUBLE_SIZE, .pa = 256, .pd = 256 };
    const dust_gpu_oam_entry bad_zero_mat = { .x = 0, .y = 0, .tile = 0, .w = 8, .h = 8,
        .flags = DUST_GPU_OAM_AFFINE };
    const dust_gpu_oam_entry bad_singular = { .x = 0, .y = 0, .tile = 0, .w = 8, .h = 8,
        .flags = DUST_GPU_OAM_AFFINE,
        .pa = 256, .pb = 128, .pc = 512, .pd = 256 };
    const dust_gpu_oam_entry bad_tile = { .x = 0, .y = 0, .tile = OBJ_TILES, .w = 8, .h = 8,
        .flags = DUST_GPU_OAM_AFFINE, .pa = 256, .pd = 256 };
    const dust_gpu_oam_entry bad_span = { .x = 0, .y = 0, .tile = OBJ_TILES - 1u,
        .w = 16, .h = 16, .flags = DUST_GPU_OAM_AFFINE, .pa = 256, .pd = 256 };
    int rejected_all = 1;
#define EXPECT_AFF_OBJ_REJECT(expr, desc) do { \
        if ((expr) == 0) { fprintf(stderr, "FAIL: affine OBJ accepted %s\n", desc); rejected_all = 0; } \
    } while (0)
    EXPECT_AFF_OBJ_REJECT(dust_gpu_render_objs_affine(
        gpu, obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette, 256u,
        &good, 1u, obj_backdrop, NULL, sizeof(out), 16u, 12u, DUST_GPU_PIXEL_RGBA8),
        "null dst");
    EXPECT_AFF_OBJ_REJECT(dust_gpu_render_objs_affine(
        gpu, obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette, 256u,
        &good, 1u, obj_backdrop, out, sizeof(out) - 4u, 16u, 12u, DUST_GPU_PIXEL_RGBA8),
        "short dst");
    EXPECT_AFF_OBJ_REJECT(dust_gpu_render_objs_affine(
        gpu, obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette, 256u,
        &good, 1u, obj_backdrop, out, sizeof(out), 0u, 12u, DUST_GPU_PIXEL_RGBA8),
        "zero dst width");
    EXPECT_AFF_OBJ_REJECT(dust_gpu_render_objs_affine(
        gpu, obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette, 256u,
        &good, 1u, obj_backdrop, out, sizeof(out), 16u, 12u, (dust_gpu_pixel_format)9),
        "bad dst format");
    EXPECT_AFF_OBJ_REJECT(dust_gpu_render_objs_affine(
        gpu, NULL, sizeof(obj_tiles4), 4u, obj_palette, 256u,
        &good, 1u, obj_backdrop, out, sizeof(out), 16u, 12u, DUST_GPU_PIXEL_RGBA8),
        "null tile data");
    EXPECT_AFF_OBJ_REJECT(dust_gpu_render_objs_affine(
        gpu, obj_tiles4, sizeof(obj_tiles4), 4u, NULL, 256u,
        &good, 1u, obj_backdrop, out, sizeof(out), 16u, 12u, DUST_GPU_PIXEL_RGBA8),
        "null palette");
    EXPECT_AFF_OBJ_REJECT(dust_gpu_render_objs_affine(
        gpu, obj_tiles4, sizeof(obj_tiles4) - 1u, 4u, obj_palette, 256u,
        &good, 1u, obj_backdrop, out, sizeof(out), 16u, 12u, DUST_GPU_PIXEL_RGBA8),
        "truncated tile data");
    EXPECT_AFF_OBJ_REJECT(dust_gpu_render_objs_affine(
        gpu, obj_tiles4, sizeof(obj_tiles4), 2u, obj_palette, 256u,
        &good, 1u, obj_backdrop, out, sizeof(out), 16u, 12u, DUST_GPU_PIXEL_RGBA8),
        "bad bpp");
    EXPECT_AFF_OBJ_REJECT(dust_gpu_render_objs_affine(
        gpu, obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette, 255u,
        &good, 1u, obj_backdrop, out, sizeof(out), 16u, 12u, DUST_GPU_PIXEL_RGBA8),
        "short palette");
    EXPECT_AFF_OBJ_REJECT(dust_gpu_render_objs_affine(
        gpu, obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette, 256u,
        NULL, 1u, obj_backdrop, out, sizeof(out), 16u, 12u, DUST_GPU_PIXEL_RGBA8),
        "null oam list");
    EXPECT_AFF_OBJ_REJECT(dust_gpu_render_objs_affine(
        gpu, obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette, 256u,
        &bad_w, 1u, obj_backdrop, out, sizeof(out), 16u, 12u, DUST_GPU_PIXEL_RGBA8),
        "non-multiple width");
    EXPECT_AFF_OBJ_REJECT(dust_gpu_render_objs_affine(
        gpu, obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette, 256u,
        &bad_h, 1u, obj_backdrop, out, sizeof(out), 16u, 12u, DUST_GPU_PIXEL_RGBA8),
        "oversize height");
    EXPECT_AFF_OBJ_REJECT(dust_gpu_render_objs_affine(
        gpu, obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette, 256u,
        &bad_flags, 1u, obj_backdrop, out, sizeof(out), 16u, 12u, DUST_GPU_PIXEL_RGBA8),
        "invalid flags");
    EXPECT_AFF_OBJ_REJECT(dust_gpu_render_objs_affine(
        gpu, obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette, 256u,
        &bad_dbl, 1u, obj_backdrop, out, sizeof(out), 16u, 12u, DUST_GPU_PIXEL_RGBA8),
        "double-size without affine");
    EXPECT_AFF_OBJ_REJECT(dust_gpu_render_objs_affine(
        gpu, obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette, 256u,
        &bad_zero_mat, 1u, obj_backdrop, out, sizeof(out), 16u, 12u, DUST_GPU_PIXEL_RGBA8),
        "zero affine matrix");
    EXPECT_AFF_OBJ_REJECT(dust_gpu_render_objs_affine(
        gpu, obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette, 256u,
        &bad_singular, 1u, obj_backdrop, out, sizeof(out), 16u, 12u, DUST_GPU_PIXEL_RGBA8),
        "singular affine matrix");
    EXPECT_AFF_OBJ_REJECT(dust_gpu_render_objs_affine(
        gpu, obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette, 256u,
        &bad_tile, 1u, obj_backdrop, out, sizeof(out), 16u, 12u, DUST_GPU_PIXEL_RGBA8),
        "tile index out of range");
    EXPECT_AFF_OBJ_REJECT(dust_gpu_render_objs_affine(
        gpu, obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette, 256u,
        &bad_span, 1u, obj_backdrop, out, sizeof(out), 16u, 12u, DUST_GPU_PIXEL_RGBA8),
        "tile span out of range");
    EXPECT_AFF_OBJ_REJECT(dust_gpu_render_bg_objs_affine(
        gpu, bg_tiles4, sizeof(bg_tiles4), 4u, bg_palette, 256u,
        map32, 32u * 32u - 1u, 32u, 32u, 0u, 0u,
        obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette, 256u,
        &good, 1u, bg_backdrop, out, sizeof(out), 16u, 12u, DUST_GPU_PIXEL_RGBA8),
        "mismatched BG map length");
    EXPECT_AFF_OBJ_REJECT(dust_gpu_render_bg_objs_affine(
        gpu, bg_tiles4, sizeof(bg_tiles4) - 1u, 4u, bg_palette, 256u,
        map32, 32u * 32u, 32u, 32u, 0u, 0u,
        obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette, 256u,
        &good, 1u, bg_backdrop, out, sizeof(out), 16u, 12u, DUST_GPU_PIXEL_RGBA8),
        "truncated BG tile data");
#undef EXPECT_AFF_OBJ_REJECT
    if (!rejected_all) {
        failed = 1;
    } else {
        printf("PASS affine obj: invalid input rejections\n");
    }
    return failed;
}

static int test_obj_priority_semi(dust_gpu_handle gpu) {
    enum { OBJ_TILES = 64u };
    static uint8_t obj_tiles4[OBJ_TILES * 32u];
    static uint8_t obj_tiles8[OBJ_TILES * 64u];
    uint16_t obj_palette[256];
    uint16_t bg_palette[256];
    static uint16_t map32[32u * 32u];
    static uint16_t map16[16u * 16u];
    static uint8_t bg_tiles4[2u * 32u];
    static uint8_t bg_tiles8[2u * 64u];
    const uint16_t obj_backdrop = 0x03E0u; // pure green
    const uint16_t bg_backdrop = 0x001Fu;  // pure red

    test_rng_state = 0x05E4A71Bu;
    gen_obj_tiles(obj_tiles4, 4u, OBJ_TILES);
    gen_obj_tiles(obj_tiles8, 8u, OBJ_TILES);
    for (uint32_t i = 0; i < 256u; i++) {
        obj_palette[i] = (uint16_t)(test_rng() & 0x7FFFu);
    }
    for (uint32_t b = 0; b < 16u; b++) obj_palette[b * 16u] = 0x7FFFu;
    gen_bg_palette(bg_palette);

    // Two-tile checkerboard BG: tile 0 fully transparent (index 0), tile 1
    // fully opaque (index 1), so behind-BG sprites show through on half the
    // screen and are covered on the other half.
    memset(bg_tiles4, 0, sizeof(bg_tiles4));
    memset(bg_tiles4 + 32u, 0x11, 32u);
    memset(bg_tiles8, 0, sizeof(bg_tiles8));
    memset(bg_tiles8 + 64u, 1, 64u);
    for (uint32_t y = 0; y < 32u; y++) {
        for (uint32_t x = 0; x < 32u; x++) {
            map32[y * 32u + x] = (uint16_t)(((x + y) & 1u) ? 1u : 0u);
        }
    }
    for (uint32_t y = 0; y < 16u; y++) {
        for (uint32_t x = 0; x < 16u; x++) {
            map16[y * 16u + x] = (uint16_t)(((x + y) & 1u) ? 1u : 0u);
        }
    }

    int failed = 0;

    // Semi-transparent sprite over backdrop and next to an opaque sprite
    // (opaque pixel output must remain unchanged).
    const dust_gpu_oam_entry semi_backdrop4[] = {
        { .x = 10, .y = 12, .tile = 0, .w = 16, .h = 16,
          .semi_transparent = 1u },
        { .x = 40, .y = 12, .tile = 8, .w = 16, .h = 16 },
    };
    failed |= run_obj_case(gpu, "semi-transparent + opaque over backdrop 4bpp RGBA 256x192",
                           obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette,
                           semi_backdrop4, 2u, obj_backdrop, 256u, 192u, 0);
    const dust_gpu_oam_entry semi_backdrop8[] = {
        { .x = 32, .y = 300, .tile = 8, .w = 32, .h = 32,
          .semi_transparent = 1u },
        { .x = 80, .y = 300, .tile = 16, .w = 16, .h = 16 },
    };
    failed |= run_obj_case(gpu, "semi-transparent + opaque over backdrop 8bpp BGRA 256x384",
                           obj_tiles8, sizeof(obj_tiles8), 8u, obj_palette,
                           semi_backdrop8, 2u, obj_backdrop, 256u, 384u, 1);

    // Semi-transparent sprites over/under other sprites: sequential blend
    // order must follow array order within a priority group.
    const dust_gpu_oam_entry semi_overlap[] = {
        { .x = 20, .y = 20, .tile = 0, .w = 16, .h = 16 },
        { .x = 24, .y = 24, .tile = 8, .w = 16, .h = 16,
          .semi_transparent = 1u },
        { .x = 28, .y = 28, .tile = 16, .w = 8, .h = 8 },
        { .x = 30, .y = 30, .tile = 24, .w = 8, .h = 8,
          .semi_transparent = 1u },
    };
    failed |= run_obj_case(gpu, "semi-transparent overlap sequence 4bpp RGBA",
                           obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette,
                           semi_overlap, 4u, obj_backdrop, 64u, 64u, 0);
    const dust_gpu_oam_entry semi_overlap8[] = {
        { .x = 10, .y = 10, .tile = 0, .w = 32, .h = 32 },
        { .x = 18, .y = 18, .tile = 16, .w = 32, .h = 32,
          .semi_transparent = 1u },
    };
    failed |= run_obj_case(gpu, "semi-transparent over sprite 8bpp BGRA",
                           obj_tiles8, sizeof(obj_tiles8), 8u, obj_palette,
                           semi_overlap8, 2u, obj_backdrop, 64u, 64u, 1);

    // Priority ordering without BG: behind draws first even when listed later.
    const dust_gpu_oam_entry prio_no_bg[] = {
        { .x = 20, .y = 20, .tile = 10, .w = 16, .h = 16,
          .priority = 0u },
        { .x = 24, .y = 24, .tile = 20, .w = 16, .h = 16,
          .priority = 1u },
        { .x = 28, .y = 28, .tile = 30, .w = 8, .h = 8,
          .priority = 0u, .semi_transparent = 1u },
        { .x = 22, .y = 22, .tile = 32, .w = 8, .h = 8,
          .priority = 1u, .semi_transparent = 1u },
    };
    failed |= run_obj_case(gpu, "two priorities no BG 4bpp RGBA",
                           obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette,
                           prio_no_bg, 4u, obj_backdrop, 64u, 64u, 0);
    failed |= run_obj_case(gpu, "two priorities no BG 8bpp BGRA",
                           obj_tiles8, sizeof(obj_tiles8), 8u, obj_palette,
                           prio_no_bg, 4u, obj_backdrop, 64u, 64u, 1);

    // Priority relative to BG: behind sprites draw before the checkerboard BG
    // (visible through transparent index-0 tiles, hidden under opaque tiles);
    // above sprites draw after BG. Array order within each group is preserved.
    const dust_gpu_oam_entry prio_bg[] = {
        { .x = 16, .y = 16, .tile = 0, .w = 32, .h = 32,
          .priority = 0u },
        { .x = 16, .y = 16, .tile = 8, .w = 32, .h = 32,
          .priority = 1u },
        { .x = 76, .y = 16, .tile = 16, .w = 32, .h = 32,
          .priority = 1u, .semi_transparent = 1u },
        { .x = 140, .y = 24, .tile = 24, .w = 32, .h = 32,
          .priority = 0u, .semi_transparent = 1u },
        { .x = 200, .y = 32, .tile = 32, .w = 32, .h = 32,
          .priority = 1u },
        { .x = 104, .y = 100, .tile = 40, .w = 32, .h = 32,
          .priority = 0u },
    };
    failed |= run_bg_obj_case(gpu,
        "4bpp BG + behind/above/semi 4bpp OBJ 256x192 RGBA",
        bg_tiles4, sizeof(bg_tiles4), 4u, bg_palette,
        map32, 32u, 32u, 3u, 5u,
        obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette,
        prio_bg, 6u, bg_backdrop, 256u, 192u, 0);
    failed |= run_bg_obj_case(gpu,
        "8bpp BG + behind/above/semi 8bpp OBJ 256x192 BGRA",
        bg_tiles8, sizeof(bg_tiles8), 8u, bg_palette,
        map32, 32u, 32u, 1u, 2u,
        obj_tiles8, sizeof(obj_tiles8), 8u, obj_palette,
        prio_bg, 6u, bg_backdrop, 256u, 192u, 1);
    const dust_gpu_oam_entry prio_bg384[] = {
        { .x = 24, .y = 40, .tile = 0, .w = 32, .h = 32,
          .priority = 1u },
        { .x = 56, .y = 72, .tile = 8, .w = 32, .h = 32,
          .priority = 0u, .semi_transparent = 1u },
        { .x = 160, .y = 220, .tile = 16, .w = 32, .h = 32,
          .priority = 1u, .semi_transparent = 1u },
        { .x = 24, .y = 320, .tile = 24, .w = 32, .h = 32,
          .priority = 0u },
    };
    failed |= run_bg_obj_case(gpu,
        "4bpp BG + behind/above/semi 4bpp OBJ 256x384 RGBA",
        bg_tiles4, sizeof(bg_tiles4), 4u, bg_palette,
        map32, 32u, 32u, 7u, 19u,
        obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette,
        prio_bg384, 4u, bg_backdrop, 256u, 384u, 0);
    failed |= run_bg_obj_case(gpu,
        "8bpp BG + behind/above/semi 8bpp OBJ 256x384 BGRA",
        bg_tiles8, sizeof(bg_tiles8), 8u, bg_palette,
        map32, 32u, 32u, 3u, 11u,
        obj_tiles8, sizeof(obj_tiles8), 8u, obj_palette,
        prio_bg384, 4u, bg_backdrop, 256u, 384u, 1);
    failed |= run_bg_obj_case(gpu,
        "8bpp BG 16x16 map + semi/behind OBJ 256x192 RGBA",
        bg_tiles8, sizeof(bg_tiles8), 8u, bg_palette,
        map16, 16u, 16u, 13u, 27u,
        obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette,
        prio_bg384, 4u, bg_backdrop, 256u, 192u, 0);

    // Affine + semi-transparent + priority combinations.
    const dust_gpu_oam_entry aff_semi[] = {
        { .x = 12, .y = 10, .tile = 0, .w = 32, .h = 32,
          .flags = DUST_GPU_OAM_AFFINE,
          .pa = 222, .pb = -128, .pc = 128, .pd = 222,
          .semi_transparent = 1u },
        { .x = 80, .y = 16, .tile = 16, .w = 16, .h = 16,
          .flags = DUST_GPU_OAM_AFFINE | DUST_GPU_OAM_DOUBLE_SIZE,
          .pa = 128, .pb = 0, .pc = 0, .pd = 128,
          .priority = 1u, .semi_transparent = 1u },
        { .x = 44, .y = 44, .tile = 24, .w = 16, .h = 16,
          .semi_transparent = 1u },
        { .x = 50, .y = 50, .tile = 32, .w = 16, .h = 16,
          .flags = DUST_GPU_OAM_AFFINE,
          .pa = 256, .pb = 0, .pc = 0, .pd = 256,
          .priority = 1u },
    };
    failed |= run_obj_affine_case(gpu,
        "affine semi/priority over backdrop 4bpp RGBA 256x192",
        obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette,
        aff_semi, 4u, obj_backdrop, 256u, 192u, 0);
    const dust_gpu_oam_entry aff_semi8[] = {
        { .x = 32, .y = 300, .tile = 8, .w = 32, .h = 32,
          .flags = DUST_GPU_OAM_AFFINE,
          .pa = 0, .pb = 256, .pc = -256, .pd = 0,
          .semi_transparent = 1u },
        { .x = 96, .y = 310, .tile = 24, .w = 16, .h = 16,
          .flags = DUST_GPU_OAM_AFFINE | DUST_GPU_OAM_HFLIP,
          .pa = 512, .pb = 0, .pc = 0, .pd = 512,
          .priority = 1u, .semi_transparent = 1u },
    };
    failed |= run_obj_affine_case(gpu,
        "affine semi/priority over backdrop 8bpp BGRA 256x384",
        obj_tiles8, sizeof(obj_tiles8), 8u, obj_palette,
        aff_semi8, 2u, obj_backdrop, 256u, 384u, 1);

    failed |= run_bg_obj_affine_case(gpu,
        "4bpp BG + affine semi/priority OBJ 256x192 RGBA",
        bg_tiles4, sizeof(bg_tiles4), 4u, bg_palette,
        map32, 32u, 32u, 3u, 5u,
        obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette,
        prio_bg, 6u, bg_backdrop, 256u, 192u, 0);
    failed |= run_bg_obj_affine_case(gpu,
        "8bpp BG + affine semi/priority OBJ 256x384 BGRA",
        bg_tiles8, sizeof(bg_tiles8), 8u, bg_palette,
        map32, 32u, 32u, 1u, 9u,
        obj_tiles8, sizeof(obj_tiles8), 8u, obj_palette,
        prio_bg384, 4u, bg_backdrop, 256u, 384u, 1);
    const dust_gpu_oam_entry aff_prio_bg[] = {
        { .x = 24, .y = 24, .tile = 0, .w = 32, .h = 32,
          .flags = DUST_GPU_OAM_AFFINE,
          .pa = 222, .pb = -128, .pc = 128, .pd = 222,
          .priority = 1u, .semi_transparent = 1u },
        { .x = 64, .y = 24, .tile = 16, .w = 16, .h = 16,
          .flags = DUST_GPU_OAM_AFFINE,
          .pa = 256, .pb = 0, .pc = 0, .pd = 256,
          .priority = 0u },
        { .x = 120, .y = 40, .tile = 24, .w = 32, .h = 32,
          .flags = DUST_GPU_OAM_AFFINE | DUST_GPU_OAM_DOUBLE_SIZE,
          .pa = 128, .pb = 0, .pc = 0, .pd = 128,
          .priority = 1u },
        { .x = 170, .y = 40, .tile = 32, .w = 32, .h = 32,
          .flags = DUST_GPU_OAM_AFFINE,
          .pa = 0, .pb = 256, .pc = -256, .pd = 0,
          .priority = 0u, .semi_transparent = 1u },
    };
    failed |= run_bg_obj_affine_case(gpu,
        "4bpp BG + affine semi/priority mix 256x192 RGBA",
        bg_tiles4, sizeof(bg_tiles4), 4u, bg_palette,
        map32, 32u, 32u, 5u, 7u,
        obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette,
        aff_prio_bg, 4u, bg_backdrop, 256u, 192u, 0);
    failed |= run_bg_obj_affine_case(gpu,
        "8bpp BG + affine semi/priority mix 256x192 BGRA",
        bg_tiles8, sizeof(bg_tiles8), 8u, bg_palette,
        map32, 32u, 32u, 7u, 3u,
        obj_tiles8, sizeof(obj_tiles8), 8u, obj_palette,
        aff_prio_bg, 4u, bg_backdrop, 256u, 192u, 1);

    // Invalid priority/semi-transparency fields rejected by all OBJ paths.
    uint8_t out[16u * 12u * 4u];
    const dust_gpu_oam_entry good = {
        .x = 0, .y = 0, .tile = 0, .w = 8, .h = 8,
    };
    const dust_gpu_oam_entry bad_prio = {
        .x = 0, .y = 0, .tile = 0, .w = 8, .h = 8, .priority = 2u,
    };
    const dust_gpu_oam_entry bad_semi = {
        .x = 0, .y = 0, .tile = 0, .w = 8, .h = 8, .semi_transparent = 2u,
    };
    int rejected_all = 1;
#define EXPECT_ATTR_REJECT(expr, desc) do { \
        if ((expr) == 0) { fprintf(stderr, "FAIL: OBJ attrs accepted %s\n", desc); rejected_all = 0; } \
    } while (0)
    EXPECT_ATTR_REJECT(dust_gpu_render_objs(
        gpu, obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette, 256u,
        &bad_prio, 1u, obj_backdrop, out, sizeof(out), 16u, 12u,
        DUST_GPU_PIXEL_RGBA8), "render_objs priority 2");
    EXPECT_ATTR_REJECT(dust_gpu_render_objs(
        gpu, obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette, 256u,
        &bad_semi, 1u, obj_backdrop, out, sizeof(out), 16u, 12u,
        DUST_GPU_PIXEL_RGBA8), "render_objs semi 2");
    EXPECT_ATTR_REJECT(dust_gpu_render_bg_objs(
        gpu, bg_tiles4, sizeof(bg_tiles4), 4u, bg_palette, 256u,
        map32, 32u * 32u, 32u, 32u, 0u, 0u,
        obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette, 256u,
        &bad_prio, 1u, bg_backdrop, out, sizeof(out), 16u, 12u,
        DUST_GPU_PIXEL_RGBA8), "render_bg_objs priority 2");
    EXPECT_ATTR_REJECT(dust_gpu_render_bg_objs(
        gpu, bg_tiles4, sizeof(bg_tiles4), 4u, bg_palette, 256u,
        map32, 32u * 32u, 32u, 32u, 0u, 0u,
        obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette, 256u,
        &bad_semi, 1u, bg_backdrop, out, sizeof(out), 16u, 12u,
        DUST_GPU_PIXEL_RGBA8), "render_bg_objs semi 2");
    EXPECT_ATTR_REJECT(dust_gpu_render_objs_affine(
        gpu, obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette, 256u,
        &bad_prio, 1u, obj_backdrop, out, sizeof(out), 16u, 12u,
        DUST_GPU_PIXEL_RGBA8), "render_objs_affine priority 2");
    EXPECT_ATTR_REJECT(dust_gpu_render_objs_affine(
        gpu, obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette, 256u,
        &bad_semi, 1u, obj_backdrop, out, sizeof(out), 16u, 12u,
        DUST_GPU_PIXEL_RGBA8), "render_objs_affine semi 2");
    EXPECT_ATTR_REJECT(dust_gpu_render_bg_objs_affine(
        gpu, bg_tiles4, sizeof(bg_tiles4), 4u, bg_palette, 256u,
        map32, 32u * 32u, 32u, 32u, 0u, 0u,
        obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette, 256u,
        &bad_prio, 1u, bg_backdrop, out, sizeof(out), 16u, 12u,
        DUST_GPU_PIXEL_RGBA8), "render_bg_objs_affine priority 2");
    EXPECT_ATTR_REJECT(dust_gpu_render_bg_objs_affine(
        gpu, bg_tiles4, sizeof(bg_tiles4), 4u, bg_palette, 256u,
        map32, 32u * 32u, 32u, 32u, 0u, 0u,
        obj_tiles4, sizeof(obj_tiles4), 4u, obj_palette, 256u,
        &bad_semi, 1u, bg_backdrop, out, sizeof(out), 16u, 12u,
        DUST_GPU_PIXEL_RGBA8), "render_bg_objs_affine semi 2");
    (void)good;
    if (rejected_all) {
        printf("PASS obj attrs: invalid priority/semi rejections\n");
    } else {
        failed = 1;
    }
#undef EXPECT_ATTR_REJECT
    if (!failed) {
        printf("PASS obj attrs: priority/semi pixel-diff cases complete\n");
    }
    return failed;
}


/* ---- Multi-layer scene compositor (BG/3D/OBJ) pixel-diff gate ---- */

static int cpu_render_scene(
    const dust_gpu_scene_desc *d, uint8_t *out, uint32_t w, uint32_t h
) {
    fill_backdrop(out, w, h, 0, d->backdrop_bgr555);
    bool has_bg = d->bg_mode != DUST_GPU_SCENE_BG_NONE;
    bool has_obj = d->oam_count > 0;
    const dust_gpu_blend *layer_blend =
        d->layer_blend.enabled ? &d->layer_blend : NULL;
    bool has_behind = false;
    for (size_t i = 0; has_obj && i < d->oam_count; i++) {
        if (d->oam[i].priority != 0u) {
            has_behind = true;
            break;
        }
    }
    for (int stage = 0; stage < 3; stage++) {
        int do_bg = 0, do_3d = 0, do_obj = 0;
        if (d->layer_order == DUST_GPU_SCENE_BG_3D_OBJ) {
            do_bg = stage == 0 && has_bg;
            do_3d = stage == 1 && d->vertex_count > 0;
            do_obj = stage == 2 && has_obj;
        } else if (d->layer_order == DUST_GPU_SCENE_3D_BG_OBJ) {
            do_3d = stage == 0 && d->vertex_count > 0;
            do_bg = stage == 1 && has_bg;
            do_obj = stage == 2 && has_obj;
        } else {
            do_bg = stage == 0 && has_bg;
            do_obj = stage == 1 && has_obj;
            do_3d = stage == 2 && d->vertex_count > 0;
        }
        if (do_bg) {
            if (has_behind) {
                if (d->obj_affine != 0u) {
                    cpu_draw_objs_affine_prio(
                        out, w, h, 0, d->obj_tile_data, d->obj_bpp,
                        d->obj_palette, d->oam, d->oam_count, 1,
                        d->mosaic.obj_h, d->mosaic.obj_v, layer_blend);
                } else {
                    cpu_draw_objs_prio(
                        out, w, h, 0, d->obj_tile_data, d->obj_bpp,
                        d->obj_palette, d->oam, d->oam_count, 1,
                        d->mosaic.obj_h, d->mosaic.obj_v, layer_blend);
                }
            }
            if (d->bg_mode == DUST_GPU_SCENE_BG_AFFINE) {
                cpu_render_bg_affine_mode(
                    out, w, h, 0, d->bg_tile_data, d->bg_bpp, d->bg_palette,
                    d->bg_map, d->map_width, d->map_height,
                    d->pa, d->pb, d->pc, d->pd, d->ref_x, d->ref_y,
                    d->map_mode, d->backdrop_bgr555,
                    d->mosaic.bg_h, d->mosaic.bg_v, has_behind ? 1 : 0,
                    layer_blend);
            } else {
                cpu_render_bg_tilemap_mode(
                    out, w, h, 0, d->bg_tile_data, d->bg_bpp, d->bg_palette,
                    d->bg_map, d->map_width, d->map_height,
                    d->scroll_x, d->scroll_y, d->backdrop_bgr555,
                    d->mosaic.bg_h, d->mosaic.bg_v, has_behind ? 1 : 0,
                    layer_blend);
            }
        } else if (do_3d) {
            float *depth = malloc((size_t)w * h * sizeof(float));
            uint32_t *ids = d->edge ? calloc((size_t)w * h, sizeof(uint32_t)) : NULL;
            if (!depth || (d->edge && !ids)) {
                free(depth);
                free(ids);
                return -1;
            }
            for (size_t i = 0; i < (size_t)w * h; i++) depth[i] = 1.0f;
            int pal = d->texture_paletted != 0u;
            int textured = !pal && d->texture_width != 0u;
            cpu_raster_3d_edge(
                out, depth, ids, w, h, d->vertices, d->vertex_count,
                d->edge ? d->polygon_ids : NULL,
                textured ? d->texture_pixels : NULL,
                d->texture_width, d->texture_height,
                pal ? d->texture_pixels : NULL,
                pal ? d->texture_bpp : 0u,
                pal ? d->palette : NULL,
                d->palette_bank, d->tex_wrap,
                d->blend ? 1 : 0, d->fog);
            if (d->edge) cpu_apply_edge_post(out, ids, depth, w, h, d->edge);
            free(depth);
            free(ids);
        } else if (do_obj) {
            if (d->obj_affine != 0u) {
                if (!has_bg) {
                    cpu_draw_objs_affine_prio(
                        out, w, h, 0, d->obj_tile_data, d->obj_bpp,
                        d->obj_palette, d->oam, d->oam_count, 1,
                        d->mosaic.obj_h, d->mosaic.obj_v, layer_blend);
                }
                cpu_draw_objs_affine_prio(
                    out, w, h, 0, d->obj_tile_data, d->obj_bpp,
                    d->obj_palette, d->oam, d->oam_count, 0,
                    d->mosaic.obj_h, d->mosaic.obj_v, layer_blend);
            } else {
                if (!has_bg) {
                    cpu_draw_objs_prio(
                        out, w, h, 0, d->obj_tile_data, d->obj_bpp,
                        d->obj_palette, d->oam, d->oam_count, 1,
                        d->mosaic.obj_h, d->mosaic.obj_v, layer_blend);
                }
                cpu_draw_objs_prio(
                    out, w, h, 0, d->obj_tile_data, d->obj_bpp,
                    d->obj_palette, d->oam, d->oam_count, 0,
                    d->mosaic.obj_h, d->mosaic.obj_v, layer_blend);
            }
        }
    }
    if (d->brightness.mode != DUST_GPU_BRIGHTNESS_NONE) {
        cpu_apply_brightness_buffer(out, (size_t)w * h,
                                    d->brightness.mode, d->brightness.evy);
    }
    return 0;
}

static int run_scene_case(
    dust_gpu_handle gpu, const char *name, const dust_gpu_scene_desc *d,
    uint32_t dst_w, uint32_t dst_h, int dst_bgra, int tolerance
) {
    size_t pixels = (size_t)dst_w * dst_h;
    uint8_t *got = malloc(pixels * 4u);
    uint8_t *exp = malloc(pixels * 4u);
    uint8_t *exp_swap = malloc(pixels * 4u);
    if (!got || !exp || !exp_swap) {
        free(got);
        free(exp);
        free(exp_swap);
        fprintf(stderr, "FAIL: %s out of memory\n", name);
        return 1;
    }
    if (cpu_render_scene(d, exp, dst_w, dst_h) != 0) {
        free(got);
        free(exp);
        free(exp_swap);
        fprintf(stderr, "FAIL: %s CPU reference OOM\n", name);
        return 1;
    }
    const uint8_t *want = exp;
    if (dst_bgra) {
        rgba_to_bgra(exp, exp_swap, pixels);
        want = exp_swap;
    }
    int rc = dust_gpu_render_scene(
        gpu, d, got, pixels * 4u, dst_w, dst_h,
        dst_bgra ? DUST_GPU_PIXEL_BGRA8 : DUST_GPU_PIXEL_RGBA8);
    int failed;
    if (rc != 0) {
        failed = fail(name, gpu);
    } else if (tolerance > 0) {
        failed = compare_tolerance(name, got, want, dst_w, dst_h, tolerance, gpu);
    } else {
        failed = compare_exact(name, got, want, dst_w, dst_h, gpu);
    }
    if (!failed) printf("PASS scene: %s (tol %d)\n", name, tolerance);
    free(got);
    free(exp);
    free(exp_swap);
    return failed;
}

static int test_scenes(dust_gpu_handle gpu) {
    enum { BG_TILES = 16u, OBJ_TILES = 64u };
    static uint8_t bg_tiles4[BG_TILES * 32u];
    static uint8_t bg_tiles8[BG_TILES * 64u];
    static uint8_t obj_tiles4[OBJ_TILES * 32u];
    static uint8_t obj_tiles8[OBJ_TILES * 64u];
    uint16_t bg_palette[256];
    uint16_t obj_palette[256];
    static uint16_t map32[32u * 32u];
    uint8_t tex[16u * 16u * 4u];
    const uint16_t backdrop = 0x001Fu; // pure red

    test_rng_state = 0x5CE9E001u;
    gen_bg_tiles(bg_tiles4, 4u, BG_TILES);
    gen_bg_tiles(bg_tiles8, 8u, BG_TILES);
    gen_bg_palette(bg_palette);
    gen_bg_map(map32, 32u, 32u, BG_TILES);
    gen_obj_tiles(obj_tiles4, 4u, OBJ_TILES);
    gen_obj_tiles(obj_tiles8, 8u, OBJ_TILES);
    for (uint32_t i = 0; i < 256u; i++) obj_palette[i] = (uint16_t)(test_rng() & 0x7FFFu);
    for (uint32_t b = 0; b < 16u; b++) obj_palette[b * 16u] = 0x7FFFu;
    make_tex3d(tex, 16u, 16u);
    static uint8_t pal_tex4[16u * 8u];
    static uint8_t pal_tex8[16u * 16u];
    uint16_t pal3d_palette[256];
    test_rng_state = 0x5CE9E002u;
    gen_pal3d_texture(pal_tex4, 16u, 16u, 4u);
    gen_pal3d_texture(pal_tex8, 16u, 16u, 8u);
    gen_pal3d_palette(pal3d_palette);

    const dust_gpu_oam_entry oam192[] = {
        { .x = 20, .y = 24, .tile = 0, .w = 32, .h = 32,
          .flags = DUST_GPU_OAM_HFLIP | (2u << DUST_GPU_OAM_BANK_SHIFT) },
        { .x = 100, .y = 60, .tile = 8, .w = 16, .h = 16,
          .flags = DUST_GPU_OAM_VFLIP },
        { .x = -8, .y = 150, .tile = 16, .w = 32, .h = 32, .flags = 0 },
        { .x = 200, .y = 100, .tile = 24, .w = 32, .h = 32,
          .flags = (5u << DUST_GPU_OAM_BANK_SHIFT) },
    };
    const dust_gpu_oam_entry oam384[] = {
        { .x = 32, .y = 220, .tile = 0, .w = 32, .h = 32, .flags = 0 },
        { .x = 120, .y = 260, .tile = 8, .w = 32, .h = 32,
          .flags = DUST_GPU_OAM_HFLIP | DUST_GPU_OAM_VFLIP |
                   (3u << DUST_GPU_OAM_BANK_SHIFT) },
        { .x = -12, .y = 340, .tile = 16, .w = 32, .h = 32, .flags = 0 },
    };
    const dust_gpu_oam_entry oam_aff192[] = {
        { .x = 12, .y = 16, .tile = 0, .w = 32, .h = 32,
          .flags = DUST_GPU_OAM_AFFINE | (2u << DUST_GPU_OAM_BANK_SHIFT),
          .pa = 222, .pb = -128, .pc = 128, .pd = 222 },
        { .x = 96, .y = 48, .tile = 8, .w = 16, .h = 16,
          .flags = DUST_GPU_OAM_AFFINE | DUST_GPU_OAM_DOUBLE_SIZE |
                   DUST_GPU_OAM_VFLIP,
          .pa = 128, .pb = 0, .pc = 0, .pd = 128 },
        { .x = 176, .y = 64, .tile = 16, .w = 32, .h = 32,
          .flags = DUST_GPU_OAM_AFFINE | DUST_GPU_OAM_HFLIP |
                   (5u << DUST_GPU_OAM_BANK_SHIFT),
          .pa = 0, .pb = 256, .pc = -256, .pd = 0,
          .clip_x = 180, .clip_y = 68, .clip_w = 20, .clip_h = 24 },
        { .x = 40, .y = 130, .tile = 24, .w = 16, .h = 16,
          .flags = DUST_GPU_OAM_HFLIP },
        { .x = -10, .y = 148, .tile = 32, .w = 32, .h = 32,
          .flags = DUST_GPU_OAM_AFFINE,
          .pa = 512, .pb = 0, .pc = 0, .pd = 512 },
    };
    const dust_gpu_oam_entry oam_aff384[] = {
        { .x = 20, .y = 40, .tile = 0, .w = 32, .h = 32,
          .flags = DUST_GPU_OAM_AFFINE | (1u << DUST_GPU_OAM_BANK_SHIFT),
          .pa = 0, .pb = 256, .pc = -256, .pd = 0 },
        { .x = 140, .y = 180, .tile = 8, .w = 32, .h = 32,
          .flags = DUST_GPU_OAM_AFFINE | DUST_GPU_OAM_DOUBLE_SIZE |
                   DUST_GPU_OAM_HFLIP,
          .pa = 222, .pb = -128, .pc = 128, .pd = 222,
          .clip_x = 148, .clip_y = 190, .clip_w = 44, .clip_h = 50 },
        { .x = -12, .y = 340, .tile = 16, .w = 32, .h = 32,
          .flags = DUST_GPU_OAM_AFFINE,
          .pa = -256, .pb = 0, .pc = 0, .pd = -256 },
        { .x = 200, .y = 360, .tile = 24, .w = 16, .h = 16,
          .flags = (3u << DUST_GPU_OAM_BANK_SHIFT) },
    };

    float ortho192[4][4];
    float ortho384[4][4];
    ortho_pixel_matrix(ortho192, 256.0f, 192.0f);
    ortho_pixel_matrix(ortho384, 256.0f, 384.0f);
    dust_gpu_vertex_3d solid192[12];
    size_t nsolid192 = 0;
    const float far_col[4] = { 64.0f / 255.0f, 160.0f / 255.0f, 255.0f / 255.0f, 1.0f };
    const float near_col[4] = { 255.0f / 255.0f, 128.0f / 255.0f, 64.0f / 255.0f, 1.0f };
    push_quad(solid192, &nsolid192, ortho192, 24.0f, 24.0f, 232.0f, 168.0f, 0.75f,
              far_col, 0, 0, 1, 1);
    push_quad(solid192, &nsolid192, ortho192, 72.0f, 56.0f, 184.0f, 136.0f, 0.25f,
              near_col, 0, 0, 1, 1);

    dust_gpu_vertex_3d solid384[24];
    size_t nsolid384 = 0;
    push_quad(solid384, &nsolid384, ortho384, 24.0f, 24.0f, 232.0f, 168.0f, 0.75f,
              far_col, 0, 0, 1, 1);
    push_quad(solid384, &nsolid384, ortho384, 72.0f, 56.0f, 184.0f, 136.0f, 0.25f,
              near_col, 0, 0, 1, 1);
    push_quad(solid384, &nsolid384, ortho384, 24.0f, 216.0f, 232.0f, 360.0f, 0.75f,
              far_col, 0, 0, 1, 1);
    push_quad(solid384, &nsolid384, ortho384, 72.0f, 248.0f, 184.0f, 328.0f, 0.25f,
              near_col, 0, 0, 1, 1);

    dust_gpu_vertex_3d blend192[6];
    size_t nblend192 = 0;
    const float blend_col[4] = {
        200.0f / 255.0f, 100.0f / 255.0f, 50.0f / 255.0f, 128.0f / 255.0f,
    };
    push_quad(blend192, &nblend192, ortho192, 64.0f, 48.0f, 192.0f, 136.0f, 0.5f,
              blend_col, 0, 0, 1, 1);

    dust_gpu_vertex_3d tex192[6];
    size_t ntex192 = 0;
    const float white[4] = { 1.0f, 1.0f, 1.0f, 1.0f };
    push_quad(tex192, &ntex192, ortho192, 40.0f, 30.0f, 72.0f, 62.0f, 0.5f,
              white, 0.0f, 0.0f, 1.0f, 1.0f);

    dust_gpu_scene_desc full192;
    memset(&full192, 0, sizeof(full192));
    full192.layer_order = DUST_GPU_SCENE_BG_3D_OBJ;
    full192.bg_mode = DUST_GPU_SCENE_BG_TILEMAP;
    full192.bg_tile_data = bg_tiles4;
    full192.bg_tile_data_len = sizeof(bg_tiles4);
    full192.bg_bpp = DUST_GPU_TILE_BPP_4;
    full192.bg_palette = bg_palette;
    full192.bg_palette_len = 256u;
    full192.bg_map = map32;
    full192.bg_map_len = 32u * 32u;
    full192.map_width = 32u;
    full192.map_height = 32u;
    full192.scroll_x = 37u;
    full192.scroll_y = 211u;
    full192.vertices = solid192;
    full192.vertex_count = nsolid192;
    full192.texture_format = DUST_GPU_PIXEL_RGBA8;
    full192.obj_tile_data = obj_tiles4;
    full192.obj_tile_data_len = sizeof(obj_tiles4);
    full192.obj_bpp = DUST_GPU_TILE_BPP_4;
    full192.obj_palette = obj_palette;
    full192.obj_palette_len = 256u;
    full192.oam = oam192;
    full192.oam_count = sizeof(oam192) / sizeof(oam192[0]);
    full192.backdrop_bgr555 = backdrop;

    dust_gpu_scene_desc full384 = full192;
    full384.bg_tile_data = bg_tiles8;
    full384.bg_tile_data_len = sizeof(bg_tiles8);
    full384.bg_bpp = DUST_GPU_TILE_BPP_8;
    full384.scroll_x = 13u;
    full384.scroll_y = 251u;
    full384.vertices = solid384;
    full384.vertex_count = nsolid384;
    full384.obj_tile_data = obj_tiles8;
    full384.obj_tile_data_len = sizeof(obj_tiles8);
    full384.obj_bpp = DUST_GPU_TILE_BPP_8;
    full384.oam = oam384;
    full384.oam_count = sizeof(oam384) / sizeof(oam384[0]);

    int failed = 0;
    dust_gpu_scene_desc d;

    // BG only (tilemap and affine).
    d = full192;
    d.vertex_count = 0;
    d.oam_count = 0;
    failed |= run_scene_case(gpu, "BG only tilemap 256x192 RGBA", &d,
                             256u, 192u, 0, 0);
    d = full192;
    d.vertex_count = 0;
    d.oam_count = 0;
    d.bg_mode = DUST_GPU_SCENE_BG_AFFINE;
    d.pa = 256; d.pb = 0; d.pc = 0; d.pd = 256;
    d.ref_x = (128 + 37) * 256;
    d.ref_y = (96 + 211) * 256;
    d.map_mode = DUST_GPU_AFFINE_WRAP;
    failed |= run_scene_case(gpu, "BG only affine 256x192 RGBA", &d,
                             256u, 192u, 0, 0);

    // 3D only (solid with internal depth order, textured, BGRA target).
    d = full192;
    d.bg_mode = DUST_GPU_SCENE_BG_NONE;
    d.oam_count = 0;
    failed |= run_scene_case(gpu, "3D only solid depth 256x192 RGBA", &d,
                             256u, 192u, 0, 0);
    d = full192;
    d.bg_mode = DUST_GPU_SCENE_BG_NONE;
    d.oam_count = 0;
    d.vertices = tex192;
    d.vertex_count = ntex192;
    d.texture_pixels = tex;
    d.texture_len = sizeof(tex);
    d.texture_width = 16u;
    d.texture_height = 16u;
    d.texture_format = DUST_GPU_PIXEL_RGBA8;
    failed |= run_scene_case(gpu, "3D only textured 256x192 BGRA", &d,
                             256u, 192u, 1, 0);

    // OBJ only.
    d = full192;
    d.bg_mode = DUST_GPU_SCENE_BG_NONE;
    d.vertex_count = 0;
    failed |= run_scene_case(gpu, "OBJ only 256x192 RGBA", &d,
                             256u, 192u, 0, 0);

    // BG + 3D opaque (3D covers BG) and alpha blended over BG (+-1).
    d = full192;
    d.oam_count = 0;
    failed |= run_scene_case(gpu, "BG+3D opaque 256x192 RGBA", &d,
                             256u, 192u, 0, 0);
    d = full192;
    d.oam_count = 0;
    d.vertices = blend192;
    d.vertex_count = nblend192;
    d.blend = 1u;
    failed |= run_scene_case(gpu, "BG+3D blended 256x192 RGBA", &d,
                             256u, 192u, 0, 1);

    // 3D + OBJ both orders: OBJ over 3D and 3D over OBJ.
    d = full192;
    d.bg_mode = DUST_GPU_SCENE_BG_NONE;
    failed |= run_scene_case(gpu, "3D+OBJ OBJ over 3D (BG_3D_OBJ)", &d,
                             256u, 192u, 0, 0);
    d = full192;
    d.bg_mode = DUST_GPU_SCENE_BG_NONE;
    d.layer_order = DUST_GPU_SCENE_BG_OBJ_3D;
    failed |= run_scene_case(gpu, "3D+OBJ 3D over OBJ (BG_OBJ_3D)", &d,
                             256u, 192u, 0, 0);

    // Full BG+3D+OBJ scene, all orders, RGBA/BGRA, 256x192 and 256x384.
    failed |= run_scene_case(gpu, "full scene BG_3D_OBJ 256x192 RGBA", &full192,
                             256u, 192u, 0, 0);
    failed |= run_scene_case(gpu, "full scene BG_3D_OBJ 256x192 BGRA", &full192,
                             256u, 192u, 1, 0);
    d = full192;
    d.layer_order = DUST_GPU_SCENE_3D_BG_OBJ;
    failed |= run_scene_case(gpu, "full scene 3D_BG_OBJ 256x192 RGBA", &d,
                             256u, 192u, 0, 0);
    d = full192;
    d.layer_order = DUST_GPU_SCENE_BG_OBJ_3D;
    failed |= run_scene_case(gpu, "full scene BG_OBJ_3D 256x192 RGBA", &d,
                             256u, 192u, 0, 0);
    failed |= run_scene_case(gpu, "full scene BG_3D_OBJ 256x384 RGBA", &full384,
                             256u, 384u, 0, 0);
    failed |= run_scene_case(gpu, "full scene BG_3D_OBJ 256x384 BGRA", &full384,
                             256u, 384u, 1, 0);

    // Affine OBJ layer composited with BG/3D in all orders and formats.
    dust_gpu_scene_desc aff192 = full192;
    aff192.obj_affine = 1u;
    aff192.oam = oam_aff192;
    aff192.oam_count = sizeof(oam_aff192) / sizeof(oam_aff192[0]);
    dust_gpu_scene_desc aff384 = full384;
    aff384.obj_affine = 1u;
    aff384.oam = oam_aff384;
    aff384.oam_count = sizeof(oam_aff384) / sizeof(oam_aff384[0]);
    failed |= run_scene_case(gpu, "affine OBJ only 256x192 RGBA", &(dust_gpu_scene_desc){
                                  .layer_order = DUST_GPU_SCENE_BG_3D_OBJ,
                                  .bg_mode = DUST_GPU_SCENE_BG_NONE,
                                  .obj_affine = 1u,
                                  .obj_tile_data = obj_tiles4,
                                  .obj_tile_data_len = sizeof(obj_tiles4),
                                  .obj_bpp = DUST_GPU_TILE_BPP_4,
                                  .obj_palette = obj_palette,
                                  .obj_palette_len = 256u,
                                  .oam = oam_aff192,
                                  .oam_count = sizeof(oam_aff192) / sizeof(oam_aff192[0]),
                                  .backdrop_bgr555 = backdrop,
                              }, 256u, 192u, 0, 0);
    failed |= run_scene_case(gpu, "full affine OBJ BG_3D_OBJ 256x192 RGBA", &aff192,
                             256u, 192u, 0, 0);
    failed |= run_scene_case(gpu, "full affine OBJ BG_3D_OBJ 256x192 BGRA", &aff192,
                             256u, 192u, 1, 0);
    d = aff192;
    d.layer_order = DUST_GPU_SCENE_3D_BG_OBJ;
    failed |= run_scene_case(gpu, "full affine OBJ 3D_BG_OBJ 256x192 RGBA", &d,
                             256u, 192u, 0, 0);
    d = aff192;
    d.layer_order = DUST_GPU_SCENE_BG_OBJ_3D;
    failed |= run_scene_case(gpu, "full affine OBJ BG_OBJ_3D 256x192 BGRA", &d,
                             256u, 192u, 1, 0);
    failed |= run_scene_case(gpu, "full affine OBJ BG_3D_OBJ 256x384 RGBA", &aff384,
                             256u, 384u, 0, 0);
    failed |= run_scene_case(gpu, "full affine OBJ BG_3D_OBJ 256x384 BGRA", &aff384,
                             256u, 384u, 1, 0);
    d = aff384;
    d.layer_order = DUST_GPU_SCENE_BG_OBJ_3D;
    failed |= run_scene_case(gpu, "full affine OBJ BG_OBJ_3D 256x384 RGBA", &d,
                             256u, 384u, 0, 0);
    d = aff384;
    d.obj_tile_data = obj_tiles4;
    d.obj_tile_data_len = sizeof(obj_tiles4);
    d.obj_bpp = DUST_GPU_TILE_BPP_4;
    failed |= run_scene_case(gpu, "full affine OBJ 4bpp 256x384 BGRA", &d,
                             256u, 384u, 1, 0);
    d = aff192;
    d.obj_tile_data = obj_tiles8;
    d.obj_tile_data_len = sizeof(obj_tiles8);
    d.obj_bpp = DUST_GPU_TILE_BPP_8;
    d.oam = oam_aff192;
    d.oam_count = sizeof(oam_aff192) / sizeof(oam_aff192[0]);
    failed |= run_scene_case(gpu, "full affine OBJ 8bpp 256x192 BGRA", &d,
                             256u, 192u, 1, 0);
    d = aff192;
    d.oam = oam192;
    d.oam_count = sizeof(oam192) / sizeof(oam192[0]);
    failed |= run_scene_case(gpu, "scene affine flag with normal OAM 256x192", &d,
                             256u, 192u, 0, 0);

    // Affine OBJ with affine BG, fog, edge, and fog+edge.
    d = aff192;
    d.bg_mode = DUST_GPU_SCENE_BG_AFFINE;
    d.pa = 222; d.pb = -128; d.pc = 128; d.pd = 222;
    d.ref_x = 128 * 256;
    d.ref_y = 96 * 256;
    d.map_mode = DUST_GPU_AFFINE_CLAMP;
    failed |= run_scene_case(gpu, "affine BG+3D+affine OBJ 256x192 RGBA", &d,
                             256u, 192u, 0, 0);
    dust_gpu_fog scene_fog = {
        .color_bgr555 = 0x7C00u, .alpha = 1.0f,
        .near_depth = 0.1f, .far_depth = 0.9f,
    };
    dust_gpu_edge scene_edge = {
        .color_rgb8 = 0xFF8000u, .alpha = 1.0f,
        .depth_threshold = 0.05f, .enabled = 1u,
    };
    const uint32_t solid_ids192[4] = { 1u, 1u, 2u, 2u };
    const uint32_t solid_ids384[8] = { 1u, 1u, 2u, 2u, 3u, 3u, 4u, 4u };
    const uint32_t tex_ids[2] = { 5u, 5u };
    dust_gpu_scene_desc aff_fog = aff192;
    aff_fog.fog = &scene_fog;
    failed |= run_scene_case(gpu, "affine OBJ+fog BG_3D_OBJ 256x192 RGBA",
                             &aff_fog, 256u, 192u, 0, 1);
    failed |= run_scene_case(gpu, "affine OBJ+fog BG_3D_OBJ 256x192 BGRA",
                             &aff_fog, 256u, 192u, 1, 1);
    d = aff_fog;
    d.layer_order = DUST_GPU_SCENE_BG_OBJ_3D;
    failed |= run_scene_case(gpu, "affine OBJ+fog BG_OBJ_3D 256x192 RGBA",
                             &d, 256u, 192u, 0, 1);
    d = aff384;
    d.fog = &scene_fog;
    failed |= run_scene_case(gpu, "affine OBJ+fog BG_3D_OBJ 256x384 BGRA",
                             &d, 256u, 384u, 1, 1);
    dust_gpu_scene_desc aff_edge = aff192;
    aff_edge.edge = &scene_edge;
    aff_edge.polygon_ids = solid_ids192;
    aff_edge.polygon_id_count = 4u;
    failed |= run_scene_case(gpu, "affine OBJ+edge BG_3D_OBJ 256x192 RGBA",
                             &aff_edge, 256u, 192u, 0, 1);
    failed |= run_scene_case(gpu, "affine OBJ+edge BG_3D_OBJ 256x192 BGRA",
                             &aff_edge, 256u, 192u, 1, 1);
    d = aff_edge;
    d.layer_order = DUST_GPU_SCENE_3D_BG_OBJ;
    failed |= run_scene_case(gpu, "affine OBJ+edge 3D_BG_OBJ 256x192 RGBA",
                             &d, 256u, 192u, 0, 1);
    d = aff384;
    d.edge = &scene_edge;
    d.polygon_ids = solid_ids384;
    d.polygon_id_count = 8u;
    failed |= run_scene_case(gpu, "affine OBJ+edge BG_3D_OBJ 256x384 RGBA",
                             &d, 256u, 384u, 0, 1);
    d = aff192;
    d.vertices = tex192;
    d.vertex_count = ntex192;
    d.texture_pixels = tex;
    d.texture_len = sizeof(tex);
    d.texture_width = 16u;
    d.texture_height = 16u;
    d.texture_format = DUST_GPU_PIXEL_RGBA8;
    d.fog = &scene_fog;
    d.edge = &scene_edge;
    d.polygon_ids = tex_ids;
    d.polygon_id_count = 2u;
    failed |= run_scene_case(gpu, "affine OBJ textured fog+edge 256x192 RGBA",
                             &d, 256u, 192u, 0, 2);

    // Affine BG with 3D and OBJ layers.
    d = full192;
    d.bg_mode = DUST_GPU_SCENE_BG_AFFINE;
    d.pa = 222; d.pb = -128; d.pc = 128; d.pd = 222;
    d.ref_x = 128 * 256;
    d.ref_y = 96 * 256;
    d.map_mode = DUST_GPU_AFFINE_CLAMP;
    failed |= run_scene_case(gpu, "affine BG+3D+OBJ 256x192 RGBA", &d,
                             256u, 192u, 0, 0);

    // Full BG+3D+OBJ scene with linear depth fog on the 3D layer.
    dust_gpu_scene_desc fog192 = full192;
    fog192.fog = &scene_fog;
    dust_gpu_scene_desc fog384 = full384;
    fog384.fog = &scene_fog;
    failed |= run_scene_case(gpu, "full scene fog BG_3D_OBJ 256x192 RGBA",
                             &fog192, 256u, 192u, 0, 1);
    failed |= run_scene_case(gpu, "full scene fog BG_3D_OBJ 256x192 BGRA",
                             &fog192, 256u, 192u, 1, 1);
    d = fog192;
    d.layer_order = DUST_GPU_SCENE_3D_BG_OBJ;
    failed |= run_scene_case(gpu, "full scene fog 3D_BG_OBJ 256x192 RGBA",
                             &d, 256u, 192u, 0, 1);
    failed |= run_scene_case(gpu, "full scene fog 3D_BG_OBJ 256x192 BGRA",
                             &d, 256u, 192u, 1, 1);
    d = fog192;
    d.layer_order = DUST_GPU_SCENE_BG_OBJ_3D;
    failed |= run_scene_case(gpu, "full scene fog BG_OBJ_3D 256x192 RGBA",
                             &d, 256u, 192u, 0, 1);
    failed |= run_scene_case(gpu, "full scene fog BG_3D_OBJ 256x384 RGBA",
                             &fog384, 256u, 384u, 0, 1);
    failed |= run_scene_case(gpu, "full scene fog BG_3D_OBJ 256x384 BGRA",
                             &fog384, 256u, 384u, 1, 1);
    d = fog384;
    d.layer_order = DUST_GPU_SCENE_BG_OBJ_3D;
    failed |= run_scene_case(gpu, "full scene fog BG_OBJ_3D 256x384 RGBA",
                             &d, 256u, 384u, 0, 1);

    // Full scene with paletted 3D layer (4bpp bank, 8bpp, fog).
    d = full192;
    d.vertices = tex192;
    d.vertex_count = ntex192;
    d.texture_pixels = pal_tex4;
    d.texture_len = sizeof(pal_tex4);
    d.texture_width = 16u;
    d.texture_height = 16u;
    d.texture_paletted = 1u;
    d.texture_bpp = DUST_GPU_TILE_BPP_4;
    d.palette = pal3d_palette;
    d.palette_len = 256u;
    d.palette_bank = 2u;
    d.tex_wrap = DUST_GPU_3D_TEX_CLAMP;
    d.fog = &scene_fog;
    failed |= run_scene_case(gpu, "full scene paletted 3D fog 256x192 RGBA",
                             &d, 256u, 192u, 0, 1);
    failed |= run_scene_case(gpu, "full scene paletted 3D fog 256x192 BGRA",
                             &d, 256u, 192u, 1, 1);
    d.texture_pixels = pal_tex8;
    d.texture_len = sizeof(pal_tex8);
    d.texture_bpp = DUST_GPU_TILE_BPP_8;
    failed |= run_scene_case(gpu, "full scene paletted 8bpp 3D 256x192 RGBA",
                             &d, 256u, 192u, 0, 1);
    d = full384;
    d.texture_pixels = pal_tex4;
    d.texture_len = sizeof(pal_tex4);
    d.texture_width = 16u;
    d.texture_height = 16u;
    d.texture_paletted = 1u;
    d.texture_bpp = DUST_GPU_TILE_BPP_4;
    d.palette = pal3d_palette;
    d.palette_len = 256u;
    d.palette_bank = 2u;
    d.tex_wrap = DUST_GPU_3D_TEX_WRAP;
    failed |= run_scene_case(gpu, "full scene paletted 3D 256x384 RGBA",
                             &d, 256u, 384u, 0, 0);

    // Full scene with edge marking on the 3D layer.
    dust_gpu_scene_desc edge192 = full192;
    edge192.edge = &scene_edge;
    edge192.polygon_ids = solid_ids192;
    edge192.polygon_id_count = 4u;
    dust_gpu_scene_desc edge384 = full384;
    edge384.edge = &scene_edge;
    edge384.polygon_ids = solid_ids384;
    edge384.polygon_id_count = 8u;
    failed |= run_scene_case(gpu, "full scene edge BG_3D_OBJ 256x192 RGBA",
                             &edge192, 256u, 192u, 0, 1);
    failed |= run_scene_case(gpu, "full scene edge BG_3D_OBJ 256x192 BGRA",
                             &edge192, 256u, 192u, 1, 1);
    d = edge192;
    d.layer_order = DUST_GPU_SCENE_3D_BG_OBJ;
    failed |= run_scene_case(gpu, "full scene edge 3D_BG_OBJ 256x192 RGBA",
                             &d, 256u, 192u, 0, 1);
    d = edge192;
    d.layer_order = DUST_GPU_SCENE_BG_OBJ_3D;
    failed |= run_scene_case(gpu, "full scene edge BG_OBJ_3D 256x192 BGRA",
                             &d, 256u, 192u, 1, 1);
    failed |= run_scene_case(gpu, "full scene edge BG_3D_OBJ 256x384 RGBA",
                             &edge384, 256u, 384u, 0, 1);
    failed |= run_scene_case(gpu, "full scene edge BG_3D_OBJ 256x384 BGRA",
                             &edge384, 256u, 384u, 1, 1);

    // Fog and edge combined on solid/textured and paletted 3D layers.
    d = full192;
    d.vertices = tex192;
    d.vertex_count = ntex192;
    d.texture_pixels = tex;
    d.texture_len = sizeof(tex);
    d.texture_width = 16u;
    d.texture_height = 16u;
    d.texture_format = DUST_GPU_PIXEL_RGBA8;
    d.fog = &scene_fog;
    d.edge = &scene_edge;
    d.polygon_ids = tex_ids;
    d.polygon_id_count = 2u;
    failed |= run_scene_case(gpu, "full scene textured fog+edge 256x192 RGBA",
                             &d, 256u, 192u, 0, 2);
    d.texture_pixels = pal_tex4;
    d.texture_len = sizeof(pal_tex4);
    d.texture_paletted = 1u;
    d.texture_bpp = DUST_GPU_TILE_BPP_4;
    d.palette = pal3d_palette;
    d.palette_len = 256u;
    d.palette_bank = 3u;
    d.tex_wrap = DUST_GPU_3D_TEX_CLAMP;
    failed |= run_scene_case(gpu, "full scene paletted fog+edge 256x192 RGBA",
                             &d, 256u, 192u, 0, 2);

    // Flat extended FFI bridge matches the struct descriptor output.
    {
        size_t npix = 256u * 192u;
        uint8_t *a = malloc(npix * 4u);
        uint8_t *b = malloc(npix * 4u);
        if (!a || !b) {
            free(a);
            free(b);
            fprintf(stderr, "FAIL: scene ex ffi OOM\n");
            failed = 1;
        } else {
            int rc1 = dust_gpu_render_scene(
                gpu, &d, a, npix * 4u, 256u, 192u, DUST_GPU_PIXEL_RGBA8);
            int rc2 = dust_gpu_render_scene_ex_ffi(
                gpu,
                d.bg_tile_data, d.bg_tile_data_len, d.bg_mode, d.bg_bpp,
                d.bg_palette, d.bg_palette_len, d.bg_map, d.bg_map_len,
                d.map_width, d.map_height, d.scroll_x, d.scroll_y,
                d.pa, d.pb, d.pc, d.pd, d.ref_x, d.ref_y, d.map_mode,
                d.vertices, d.vertex_count,
                d.texture_pixels, d.texture_len,
                d.texture_width, d.texture_height,
                (uint32_t)d.texture_format, d.blend,
                d.texture_paletted, d.texture_bpp,
                d.palette, d.palette_len, d.palette_bank, d.tex_wrap,
                1u, d.fog, 1u, d.edge, d.polygon_ids, d.polygon_id_count,
                d.obj_tile_data, d.obj_tile_data_len, d.obj_bpp,
                d.obj_palette, d.obj_palette_len, d.oam, d.oam_count,
                (uint32_t)d.layer_order, d.backdrop_bgr555,
                b, npix * 4u, 256u, 192u, (uint32_t)DUST_GPU_PIXEL_RGBA8, 0u);
            if (rc1 != 0 || rc2 != 0 || memcmp(a, b, npix * 4u) != 0) {
                fprintf(stderr, "FAIL: scene ex ffi mismatch (%s)\n",
                        dust_gpu_last_error(gpu));
                failed = 1;
            } else {
                printf("PASS scene: ex ffi matches struct API 256x192 RGBA\n");
            }
            free(a);
            free(b);
        }
    }

    // Flat ex FFI bridge with affine OBJ flag matches the struct descriptor.
    {
        dust_gpu_scene_desc ad = aff192;
        size_t npix = 256u * 192u;
        uint8_t *a = malloc(npix * 4u);
        uint8_t *b = malloc(npix * 4u);
        if (!a || !b) {
            free(a);
            free(b);
            fprintf(stderr, "FAIL: scene affine ex ffi OOM\n");
            failed = 1;
        } else {
            int rc1 = dust_gpu_render_scene(
                gpu, &ad, a, npix * 4u, 256u, 192u, DUST_GPU_PIXEL_RGBA8);
            int rc2 = dust_gpu_render_scene_ex_ffi(
                gpu,
                ad.bg_tile_data, ad.bg_tile_data_len, ad.bg_mode, ad.bg_bpp,
                ad.bg_palette, ad.bg_palette_len, ad.bg_map, ad.bg_map_len,
                ad.map_width, ad.map_height, ad.scroll_x, ad.scroll_y,
                ad.pa, ad.pb, ad.pc, ad.pd, ad.ref_x, ad.ref_y, ad.map_mode,
                ad.vertices, ad.vertex_count,
                ad.texture_pixels, ad.texture_len,
                ad.texture_width, ad.texture_height,
                (uint32_t)ad.texture_format, ad.blend,
                ad.texture_paletted, ad.texture_bpp,
                ad.palette, ad.palette_len, ad.palette_bank, ad.tex_wrap,
                0u, ad.fog, 0u, ad.edge, ad.polygon_ids, ad.polygon_id_count,
                ad.obj_tile_data, ad.obj_tile_data_len, ad.obj_bpp,
                ad.obj_palette, ad.obj_palette_len, ad.oam, ad.oam_count,
                (uint32_t)ad.layer_order, ad.backdrop_bgr555,
                b, npix * 4u, 256u, 192u, (uint32_t)DUST_GPU_PIXEL_RGBA8, 1u);
            if (rc1 != 0 || rc2 != 0 || memcmp(a, b, npix * 4u) != 0) {
                fprintf(stderr, "FAIL: scene affine ex ffi mismatch (%s)\n",
                        dust_gpu_last_error(gpu));
                failed = 1;
            } else {
                printf("PASS scene: affine ex ffi matches struct API 256x192 RGBA\n");
            }
            free(a);
            free(b);
        }
    }

    // Clear-only scene.
    d = full192;
    d.bg_mode = DUST_GPU_SCENE_BG_NONE;
    d.vertex_count = 0;
    d.oam_count = 0;
    failed |= run_scene_case(gpu, "clear only 256x192 RGBA", &d,
                             256u, 192u, 0, 0);

    // Invalid input rejection.
    size_t pixels = 256u * 192u;
    uint8_t *scratch = malloc(pixels * 4u);
    if (!scratch) {
        fprintf(stderr, "FAIL: scene test OOM\n");
        return 1;
    }
    if (dust_gpu_render_scene(gpu, NULL, scratch, pixels * 4u, 256u, 192u,
                              DUST_GPU_PIXEL_RGBA8) == 0) {
        fprintf(stderr, "FAIL: scene accepted null descriptor\n");
        failed = 1;
    }
#define EXPECT_SCENE_REJECT(what, mut) do { \
    dust_gpu_scene_desc bad = full192; \
    mut; \
    if (dust_gpu_render_scene(gpu, &bad, scratch, pixels * 4u, 256u, 192u, \
                              DUST_GPU_PIXEL_RGBA8) == 0) { \
        fprintf(stderr, "FAIL: scene accepted %s\n", what); \
        failed = 1; \
    } \
} while (0)
    EXPECT_SCENE_REJECT("invalid layer order", bad.layer_order = (dust_gpu_scene_order)9);
    EXPECT_SCENE_REJECT("invalid BG mode", bad.bg_mode = (dust_gpu_scene_bg_mode)9);
    // The zero-width/short-buffer/format cases need non-default output args.
    {
        dust_gpu_scene_desc bad = full192;
        if (dust_gpu_render_scene(gpu, &bad, NULL, pixels * 4u, 256u, 192u,
                                  DUST_GPU_PIXEL_RGBA8) == 0) {
            fprintf(stderr, "FAIL: scene accepted null dst\n");
            failed = 1;
        }
        if (dust_gpu_render_scene(gpu, &bad, scratch, pixels * 4u, 0u, 192u,
                                  DUST_GPU_PIXEL_RGBA8) == 0) {
            fprintf(stderr, "FAIL: scene accepted zero dst width\n");
            failed = 1;
        }
        if (dust_gpu_render_scene(gpu, &bad, scratch, pixels * 4u - 4u, 256u, 192u,
                                  DUST_GPU_PIXEL_RGBA8) == 0) {
            fprintf(stderr, "FAIL: scene accepted short dst\n");
            failed = 1;
        }
        if (dust_gpu_render_scene(gpu, &bad, scratch, pixels * 4u, 256u, 192u,
                                  (dust_gpu_pixel_format)7) == 0) {
            fprintf(stderr, "FAIL: scene accepted bad dst format\n");
            failed = 1;
        }
    }
    EXPECT_SCENE_REJECT("null BG tile data", bad.bg_tile_data = NULL);
    EXPECT_SCENE_REJECT("bad BG bpp", bad.bg_bpp = 2u);
    EXPECT_SCENE_REJECT("short BG palette", bad.bg_palette_len = 255u);
    EXPECT_SCENE_REJECT("truncated BG tile data",
                        bad.bg_tile_data_len = sizeof(bg_tiles4) - 1u);
    EXPECT_SCENE_REJECT("mismatched BG map length", bad.bg_map_len = 32u * 32u - 1u);
    EXPECT_SCENE_REJECT("bad affine map mode",
                        bad.bg_mode = DUST_GPU_SCENE_BG_AFFINE; bad.map_mode = 2u);
    {
        dust_gpu_scene_desc bad = full192;
        static uint16_t bad_map[32u * 32u];
        memcpy(bad_map, map32, sizeof(bad_map));
        bad_map[5] = 1023u;
        bad.bg_map = bad_map;
        if (dust_gpu_render_scene(gpu, &bad, scratch, pixels * 4u, 256u, 192u,
                                  DUST_GPU_PIXEL_RGBA8) == 0) {
            fprintf(stderr, "FAIL: scene accepted out-of-range BG tile index\n");
            failed = 1;
        }
    }
    EXPECT_SCENE_REJECT("odd 3D vertex count", bad.vertex_count = 1u);
    EXPECT_SCENE_REJECT("null 3D vertices", bad.vertices = NULL);
    EXPECT_SCENE_REJECT("invalid 3D blend", bad.blend = 2u);
    EXPECT_SCENE_REJECT("half 3D texture dims",
                        bad.vertices = tex192; bad.vertex_count = ntex192;
                        bad.texture_pixels = tex; bad.texture_len = sizeof(tex);
                        bad.texture_width = 16u; bad.texture_height = 0u);
    EXPECT_SCENE_REJECT("short 3D texture",
                        bad.vertices = tex192; bad.vertex_count = ntex192;
                        bad.texture_pixels = tex; bad.texture_len = 16u;
                        bad.texture_width = 16u; bad.texture_height = 16u;
                        bad.texture_format = DUST_GPU_PIXEL_RGBA8);
    EXPECT_SCENE_REJECT("null OAM list", bad.oam = NULL);
    EXPECT_SCENE_REJECT("bad OBJ bpp", bad.obj_bpp = 2u);
    EXPECT_SCENE_REJECT("short OBJ palette", bad.obj_palette_len = 255u);
    EXPECT_SCENE_REJECT("invalid scene OBJ affine flag", bad.obj_affine = 2u);
    {
        static const dust_gpu_oam_entry singular = {
            .x = 0, .y = 0, .tile = 0, .w = 8, .h = 8,
            .flags = DUST_GPU_OAM_AFFINE,
            .pa = 256, .pb = 0, .pc = 0, .pd = 0,
        };
        static const dust_gpu_oam_entry dbl_normal = {
            .x = 0, .y = 0, .tile = 0, .w = 8, .h = 8,
            .flags = DUST_GPU_OAM_DOUBLE_SIZE,
        };
        static const dust_gpu_oam_entry bad_aff_flags = {
            .x = 0, .y = 0, .tile = 0, .w = 8, .h = 8,
            .flags = DUST_GPU_OAM_AFFINE | 0x10u,
            .pa = 256, .pd = 256,
        };
        EXPECT_SCENE_REJECT("scene singular affine OAM matrix",
                            bad.obj_affine = 1u; bad.oam = &singular;
                            bad.oam_count = 1u);
        EXPECT_SCENE_REJECT("scene double-size without affine",
                            bad.obj_affine = 1u; bad.oam = &dbl_normal;
                            bad.oam_count = 1u);
        EXPECT_SCENE_REJECT("scene invalid affine OAM flags",
                            bad.obj_affine = 1u; bad.oam = &bad_aff_flags;
                            bad.oam_count = 1u);
        EXPECT_SCENE_REJECT("scene affine null OAM list",
                            bad.obj_affine = 1u; bad.oam = NULL);
    }
    {
        dust_gpu_fog bad_fog = scene_fog;
        bad_fog.far_depth = 0.0f;
        EXPECT_SCENE_REJECT("invalid scene fog", bad.fog = &bad_fog);
    }
    EXPECT_SCENE_REJECT("scene edge without polygon ids", bad.edge = &scene_edge);
    EXPECT_SCENE_REJECT("scene edge polygon id count mismatch",
                        bad.edge = &scene_edge; bad.polygon_ids = solid_ids192;
                        bad.polygon_id_count = 3u);
    {
        dust_gpu_edge bad_edge = scene_edge;
        bad_edge.enabled = 2u;
        EXPECT_SCENE_REJECT("invalid scene edge",
                            bad.edge = &bad_edge; bad.polygon_ids = solid_ids192;
                            bad.polygon_id_count = 4u);
    }
    {
        static const uint32_t bad_ids[4] = { 1u, 0u, 2u, 2u };
        EXPECT_SCENE_REJECT("scene edge zero polygon id",
                            bad.edge = &scene_edge; bad.polygon_ids = bad_ids;
                            bad.polygon_id_count = 4u);
    }
    EXPECT_SCENE_REJECT("scene paletted null texture",
                        bad.vertices = tex192; bad.vertex_count = ntex192;
                        bad.texture_pixels = NULL; bad.texture_width = 16u;
                        bad.texture_height = 16u; bad.texture_paletted = 1u;
                        bad.texture_bpp = 4u; bad.palette = pal3d_palette;
                        bad.palette_len = 256u);
    EXPECT_SCENE_REJECT("scene paletted null palette",
                        bad.vertices = tex192; bad.vertex_count = ntex192;
                        bad.texture_pixels = pal_tex4;
                        bad.texture_len = sizeof(pal_tex4);
                        bad.texture_width = 16u; bad.texture_height = 16u;
                        bad.texture_paletted = 1u; bad.texture_bpp = 4u;
                        bad.palette = NULL; bad.palette_len = 256u);
    EXPECT_SCENE_REJECT("scene paletted bad bpp",
                        bad.vertices = tex192; bad.vertex_count = ntex192;
                        bad.texture_pixels = pal_tex4;
                        bad.texture_len = sizeof(pal_tex4);
                        bad.texture_width = 16u; bad.texture_height = 16u;
                        bad.texture_paletted = 1u; bad.texture_bpp = 2u;
                        bad.palette = pal3d_palette; bad.palette_len = 256u);
    EXPECT_SCENE_REJECT("scene paletted short palette",
                        bad.vertices = tex192; bad.vertex_count = ntex192;
                        bad.texture_pixels = pal_tex4;
                        bad.texture_len = sizeof(pal_tex4);
                        bad.texture_width = 16u; bad.texture_height = 16u;
                        bad.texture_paletted = 1u; bad.texture_bpp = 4u;
                        bad.palette = pal3d_palette; bad.palette_len = 255u);
    EXPECT_SCENE_REJECT("scene paletted bad bank",
                        bad.vertices = tex192; bad.vertex_count = ntex192;
                        bad.texture_pixels = pal_tex4;
                        bad.texture_len = sizeof(pal_tex4);
                        bad.texture_width = 16u; bad.texture_height = 16u;
                        bad.texture_paletted = 1u; bad.texture_bpp = 4u;
                        bad.palette = pal3d_palette; bad.palette_len = 256u;
                        bad.palette_bank = 16u);
    EXPECT_SCENE_REJECT("scene paletted bad wrap",
                        bad.vertices = tex192; bad.vertex_count = ntex192;
                        bad.texture_pixels = pal_tex4;
                        bad.texture_len = sizeof(pal_tex4);
                        bad.texture_width = 16u; bad.texture_height = 16u;
                        bad.texture_paletted = 1u; bad.texture_bpp = 4u;
                        bad.palette = pal3d_palette; bad.palette_len = 256u;
                        bad.tex_wrap = 2u);
    EXPECT_SCENE_REJECT("scene paletted short texture",
                        bad.vertices = tex192; bad.vertex_count = ntex192;
                        bad.texture_pixels = pal_tex4; bad.texture_len = 64u;
                        bad.texture_width = 16u; bad.texture_height = 16u;
                        bad.texture_paletted = 1u; bad.texture_bpp = 4u;
                        bad.palette = pal3d_palette; bad.palette_len = 256u);
    {
        dust_gpu_scene_desc bad = full192;
        dust_gpu_oam_entry bad_oam[1] = {
            { .x = 0, .y = 0, .tile = 0, .w = 7, .h = 8, .flags = 0 },
        };
        bad.oam = bad_oam;
        bad.oam_count = 1u;
        if (dust_gpu_render_scene(gpu, &bad, scratch, pixels * 4u, 256u, 192u,
                                  DUST_GPU_PIXEL_RGBA8) == 0) {
            fprintf(stderr, "FAIL: scene accepted invalid OAM dimensions\n");
            failed = 1;
        }
        bad_oam[0].w = 8u;
        bad_oam[0].flags = 0x4u;
        if (dust_gpu_render_scene(gpu, &bad, scratch, pixels * 4u, 256u, 192u,
                                  DUST_GPU_PIXEL_RGBA8) == 0) {
            fprintf(stderr, "FAIL: scene accepted invalid OAM flags\n");
            failed = 1;
        }
        bad_oam[0].flags = 0u;
        bad_oam[0].tile = 63u;
        bad_oam[0].w = 16u;
        bad_oam[0].h = 16u;
        if (dust_gpu_render_scene(gpu, &bad, scratch, pixels * 4u, 256u, 192u,
                                  DUST_GPU_PIXEL_RGBA8) == 0) {
            fprintf(stderr, "FAIL: scene accepted out-of-range OAM tile range\n");
            failed = 1;
        }
    }
    // Master brightness post-process applied after completed scene composition.
    d = full192;
    d.brightness.mode = DUST_GPU_BRIGHTNESS_INCREASE;
    d.brightness.evy = 8u;
    failed |= run_scene_case(gpu,
        "BG+3D+OBJ brightness increase evy8 256x192 RGBA", &d,
        256u, 192u, 0, 0);
    d = full192;
    d.brightness.mode = DUST_GPU_BRIGHTNESS_DECREASE;
    d.brightness.evy = 8u;
    failed |= run_scene_case(gpu,
        "BG+3D+OBJ brightness decrease evy8 256x192 BGRA", &d,
        256u, 192u, 1, 0);
    d = full384;
    d.brightness.mode = DUST_GPU_BRIGHTNESS_DECREASE;
    d.brightness.evy = 16u;
    failed |= run_scene_case(gpu,
        "BG+3D+OBJ brightness decrease evy16 256x384 BGRA", &d,
        256u, 384u, 1, 0);
    d = full384;
    d.brightness.mode = DUST_GPU_BRIGHTNESS_INCREASE;
    d.brightness.evy = 16u;
    failed |= run_scene_case(gpu,
        "BG+3D+OBJ brightness increase evy16 256x384 RGBA", &d,
        256u, 384u, 0, 0);
    {
        dust_gpu_scene_desc bad = full192;
        bad.brightness.mode = 3u;
        if (dust_gpu_render_scene(gpu, &bad, scratch, pixels * 4u,
                                  256u, 192u, DUST_GPU_PIXEL_RGBA8) == 0) {
            fprintf(stderr, "FAIL: scene accepted invalid brightness mode\n");
            failed = 1;
        }
        bad.brightness.mode = DUST_GPU_BRIGHTNESS_INCREASE;
        bad.brightness.evy = 17u;
        if (dust_gpu_render_scene(gpu, &bad, scratch, pixels * 4u,
                                  256u, 192u, DUST_GPU_PIXEL_RGBA8) == 0) {
            fprintf(stderr, "FAIL: scene accepted brightness EVY 17\n");
            failed = 1;
        }
    }
#undef EXPECT_SCENE_REJECT
    if (!failed) printf("PASS scene: invalid input rejections\n");
    free(scratch);
    return failed;
}

static int test_scene_obj_priority_semi(dust_gpu_handle gpu) {
    enum { BG_TILES = 2u, OBJ_TILES = 64u };
    static uint8_t bg4[BG_TILES * 32u];
    static uint8_t bg8[BG_TILES * 64u];
    static uint8_t obj4[OBJ_TILES * 32u];
    static uint8_t obj8[OBJ_TILES * 64u];
    uint16_t bg_palette[256];
    uint16_t obj_palette[256];
    static uint16_t map32[32u * 32u];
    const uint16_t backdrop = 0x03E0u;

    test_rng_state = 0x5C3E0B21u;
    memset(bg4, 0, sizeof(bg4));
    memset(bg4 + 32u, 0x11, 32u);
    memset(bg8, 0, sizeof(bg8));
    memset(bg8 + 64u, 1, 64u);
    gen_bg_palette(bg_palette);
    for (uint32_t y = 0; y < 32u; y++) {
        for (uint32_t x = 0; x < 32u; x++) {
            map32[y * 32u + x] = (uint16_t)(((x + y) & 1u) ? 1u : 0u);
        }
    }
    gen_obj_tiles(obj4, 4u, OBJ_TILES);
    gen_obj_tiles(obj8, 8u, OBJ_TILES);
    for (uint32_t i = 0; i < 256u; i++) {
        obj_palette[i] = (uint16_t)(test_rng() & 0x7FFFu);
    }
    for (uint32_t b = 0; b < 16u; b++) obj_palette[b * 16u] = 0x7FFFu;

    const dust_gpu_oam_entry oam192[] = {
        { .x = 8, .y = 12, .tile = 0, .w = 32, .h = 32,
          .priority = 1u, .semi_transparent = 1u },
        { .x = 24, .y = 20, .tile = 8, .w = 32, .h = 32,
          .priority = 0u, .semi_transparent = 1u },
        { .x = 100, .y = 40, .tile = 16, .w = 32, .h = 32,
          .priority = 1u },
        { .x = 120, .y = 44, .tile = 24, .w = 16, .h = 16,
          .priority = 0u },
        { .x = 200, .y = 140, .tile = 32, .w = 32, .h = 32,
          .priority = 0u, .semi_transparent = 1u },
    };
    const dust_gpu_oam_entry oam384[] = {
        { .x = 20, .y = 40, .tile = 0, .w = 32, .h = 32,
          .priority = 1u, .semi_transparent = 1u },
        { .x = 48, .y = 52, .tile = 8, .w = 32, .h = 32,
          .priority = 0u, .semi_transparent = 1u },
        { .x = 160, .y = 210, .tile = 16, .w = 32, .h = 32,
          .priority = 1u },
        { .x = 188, .y = 230, .tile = 24, .w = 32, .h = 32,
          .priority = 0u },
        { .x = 32, .y = 320, .tile = 32, .w = 32, .h = 32,
          .priority = 1u, .semi_transparent = 1u },
        { .x = 64, .y = 300, .tile = 40, .w = 16, .h = 16,
          .priority = 0u, .semi_transparent = 1u },
    };
    const dust_gpu_oam_entry oam_aff192[] = {
        { .x = 12, .y = 12, .tile = 0, .w = 32, .h = 32,
          .flags = DUST_GPU_OAM_AFFINE,
          .pa = 222, .pb = -128, .pc = 128, .pd = 222,
          .priority = 1u, .semi_transparent = 1u },
        { .x = 60, .y = 20, .tile = 16, .w = 32, .h = 32,
          .flags = DUST_GPU_OAM_AFFINE | DUST_GPU_OAM_DOUBLE_SIZE,
          .pa = 128, .pb = 0, .pc = 0, .pd = 128,
          .priority = 0u, .semi_transparent = 1u },
        { .x = 120, .y = 60, .tile = 32, .w = 16, .h = 16,
          .flags = DUST_GPU_OAM_AFFINE,
          .pa = 256, .pb = 0, .pc = 0, .pd = 256,
          .priority = 1u },
        { .x = 160, .y = 80, .tile = 40, .w = 16, .h = 16,
          .flags = DUST_GPU_OAM_AFFINE | DUST_GPU_OAM_HFLIP,
          .pa = 0, .pb = 256, .pc = -256, .pd = 0,
          .priority = 0u },
    };
    const dust_gpu_oam_entry oam_aff384[] = {
        { .x = 24, .y = 32, .tile = 0, .w = 32, .h = 32,
          .flags = DUST_GPU_OAM_AFFINE,
          .pa = 0, .pb = 256, .pc = -256, .pd = 0,
          .priority = 1u, .semi_transparent = 1u },
        { .x = 80, .y = 40, .tile = 16, .w = 32, .h = 32,
          .flags = DUST_GPU_OAM_AFFINE | DUST_GPU_OAM_DOUBLE_SIZE,
          .pa = 160, .pb = -80, .pc = 80, .pd = 160,
          .priority = 0u, .semi_transparent = 1u },
        { .x = 40, .y = 250, .tile = 24, .w = 32, .h = 32,
          .flags = DUST_GPU_OAM_AFFINE,
          .pa = 256, .pb = 0, .pc = 0, .pd = 256,
          .priority = 1u },
        { .x = 140, .y = 300, .tile = 40, .w = 16, .h = 16,
          .flags = DUST_GPU_OAM_AFFINE,
          .pa = 512, .pb = 0, .pc = 0, .pd = 512,
          .priority = 0u, .semi_transparent = 1u },
    };

    float ortho192[4][4], ortho384[4][4];
    ortho_pixel_matrix(ortho192, 256.0f, 192.0f);
    ortho_pixel_matrix(ortho384, 256.0f, 384.0f);
    dust_gpu_vertex_3d solid192[6], solid384[12];
    size_t nsolid192 = 0, nsolid384 = 0;
    const float col[4] = {
        140.0f / 255.0f, 190.0f / 255.0f, 80.0f / 255.0f, 1.0f,
    };
    push_quad(solid192, &nsolid192, ortho192, 96.0f, 48.0f, 176.0f, 144.0f,
              0.5f, col, 0.0f, 0.0f, 1.0f, 1.0f);
    push_quad(solid384, &nsolid384, ortho384, 96.0f, 48.0f, 176.0f, 144.0f,
              0.5f, col, 0.0f, 0.0f, 1.0f, 1.0f);
    push_quad(solid384, &nsolid384, ortho384, 96.0f, 216.0f, 176.0f, 312.0f,
              0.5f, col, 0.0f, 0.0f, 1.0f, 1.0f);

    dust_gpu_scene_desc base192;
    memset(&base192, 0, sizeof(base192));
    base192.layer_order = DUST_GPU_SCENE_BG_3D_OBJ;
    base192.bg_mode = DUST_GPU_SCENE_BG_TILEMAP;
    base192.bg_tile_data = bg4;
    base192.bg_tile_data_len = sizeof(bg4);
    base192.bg_bpp = DUST_GPU_TILE_BPP_4;
    base192.bg_palette = bg_palette;
    base192.bg_palette_len = 256u;
    base192.bg_map = map32;
    base192.bg_map_len = 32u * 32u;
    base192.map_width = 32u;
    base192.map_height = 32u;
    base192.scroll_x = 3u;
    base192.scroll_y = 5u;
    base192.vertices = solid192;
    base192.vertex_count = nsolid192;
    base192.texture_format = DUST_GPU_PIXEL_RGBA8;
    base192.obj_tile_data = obj4;
    base192.obj_tile_data_len = sizeof(obj4);
    base192.obj_bpp = DUST_GPU_TILE_BPP_4;
    base192.obj_palette = obj_palette;
    base192.obj_palette_len = 256u;
    base192.oam = oam192;
    base192.oam_count = sizeof(oam192) / sizeof(oam192[0]);
    base192.backdrop_bgr555 = backdrop;

    dust_gpu_scene_desc base384 = base192;
    base384.bg_tile_data = bg8;
    base384.bg_tile_data_len = sizeof(bg8);
    base384.bg_bpp = DUST_GPU_TILE_BPP_8;
    base384.scroll_x = 1u;
    base384.scroll_y = 7u;
    base384.vertices = solid384;
    base384.vertex_count = nsolid384;
    base384.obj_tile_data = obj8;
    base384.obj_tile_data_len = sizeof(obj8);
    base384.obj_bpp = DUST_GPU_TILE_BPP_8;
    base384.oam = oam384;
    base384.oam_count = sizeof(oam384) / sizeof(oam384[0]);

    int failed = 0;
    dust_gpu_scene_desc d;

    // OBJ-only scene: priority grouping and semi-transparent blending, normal
    // and affine entry points, both destination formats.
    d = base192;
    d.bg_mode = DUST_GPU_SCENE_BG_NONE;
    d.vertex_count = 0;
    failed |= run_scene_case(gpu, "scene OBJ only priority/semi 256x192 RGBA",
                             &d, 256u, 192u, 0, 1);
    d = base192;
    d.bg_mode = DUST_GPU_SCENE_BG_NONE;
    d.vertex_count = 0;
    d.obj_affine = 1u;
    d.oam = oam_aff192;
    d.oam_count = sizeof(oam_aff192) / sizeof(oam_aff192[0]);
    failed |= run_scene_case(gpu, "scene OBJ only affine priority/semi 256x192 BGRA",
                             &d, 256u, 192u, 1, 1);

    // BG + OBJ with priority behind/above BG and semi-transparency, 4/8bpp.
    d = base192;
    d.vertex_count = 0;
    failed |= run_scene_case(gpu, "scene BG+OBJ tilemap priority/semi 256x192 RGBA",
                             &d, 256u, 192u, 0, 1);
    d = base384;
    d.vertex_count = 0;
    failed |= run_scene_case(gpu, "scene BG+OBJ tilemap priority/semi 256x384 BGRA",
                             &d, 256u, 384u, 1, 1);

    // Full BG+3D+OBJ scene in all layer orders with priority/semi OBJ.
    for (int order = 0; order < 3; order++) {
        d = base192;
        d.layer_order = (dust_gpu_scene_order)order;
        const char *names[3] = {
            "scene full BG_3D_OBJ priority/semi 256x192 RGBA",
            "scene full 3D_BG_OBJ priority/semi 256x192 RGBA",
            "scene full BG_OBJ_3D priority/semi 256x192 RGBA",
        };
        failed |= run_scene_case(gpu, names[order], &d, 256u, 192u, 0, 1);
    }
    d = base384;
    d.layer_order = DUST_GPU_SCENE_BG_3D_OBJ;
    failed |= run_scene_case(gpu, "scene full BG_3D_OBJ priority/semi 256x384 BGRA",
                             &d, 256u, 384u, 1, 1);
    d = base384;
    d.layer_order = DUST_GPU_SCENE_BG_OBJ_3D;
    failed |= run_scene_case(gpu, "scene full BG_OBJ_3D priority/semi 256x384 BGRA",
                             &d, 256u, 384u, 1, 1);

    // Affine BG + affine OBJ priority/semi combinations.
    d = base192;
    d.bg_mode = DUST_GPU_SCENE_BG_AFFINE;
    d.pa = 256; d.pb = 0; d.pc = 0; d.pd = 256;
    d.ref_x = (128 + 5) * 256;
    d.ref_y = (96 + 9) * 256;
    d.map_mode = DUST_GPU_AFFINE_WRAP;
    d.obj_affine = 1u;
    d.oam = oam_aff192;
    d.oam_count = sizeof(oam_aff192) / sizeof(oam_aff192[0]);
    failed |= run_scene_case(gpu, "scene affine BG+3D+affine OBJ priority/semi 256x192 RGBA",
                             &d, 256u, 192u, 0, 1);
    d = base384;
    d.bg_mode = DUST_GPU_SCENE_BG_AFFINE;
    d.pa = 222; d.pb = -128; d.pc = 128; d.pd = 222;
    d.ref_x = 128 * 256;
    d.ref_y = 192 * 256;
    d.map_mode = DUST_GPU_AFFINE_CLAMP;
    d.obj_affine = 1u;
    d.oam = oam_aff384;
    d.oam_count = sizeof(oam_aff384) / sizeof(oam_aff384[0]);
    d.layer_order = DUST_GPU_SCENE_BG_3D_OBJ;
    failed |= run_scene_case(gpu, "scene affine BG+3D+affine OBJ priority/semi 256x384 BGRA",
                             &d, 256u, 384u, 1, 1);

    // Wrong priority: BG_OBJ_3D/3D_BG_OBJ must still keep behind sprites below
    // BG while above sprites stay in the OBJ layer.
    d = base192;
    d.layer_order = DUST_GPU_SCENE_3D_BG_OBJ;
    d.obj_affine = 1u;
    d.oam = oam_aff192;
    d.oam_count = sizeof(oam_aff192) / sizeof(oam_aff192[0]);
    failed |= run_scene_case(gpu, "scene affine 3D_BG_OBJ priority/semi 256x192 RGBA",
                             &d, 256u, 192u, 0, 1);

    // Extended FFI bridge matches the struct API with priority/semi OAM fields.
    {
        size_t npix = 256u * 192u;
        uint8_t *a = malloc(npix * 4u);
        uint8_t *b = malloc(npix * 4u);
        if (!a || !b) {
            free(a);
            free(b);
            fprintf(stderr, "FAIL: scene attr ex ffi OOM\n");
            failed = 1;
        } else {
            dust_gpu_scene_desc ad = base192;
            int rc1 = dust_gpu_render_scene(
                gpu, &ad, a, npix * 4u, 256u, 192u, DUST_GPU_PIXEL_RGBA8);
            int rc2 = dust_gpu_render_scene_ex_ffi(
                gpu,
                ad.bg_tile_data, ad.bg_tile_data_len, ad.bg_mode, ad.bg_bpp,
                ad.bg_palette, ad.bg_palette_len, ad.bg_map, ad.bg_map_len,
                ad.map_width, ad.map_height, ad.scroll_x, ad.scroll_y,
                ad.pa, ad.pb, ad.pc, ad.pd, ad.ref_x, ad.ref_y, ad.map_mode,
                ad.vertices, ad.vertex_count,
                ad.texture_pixels, ad.texture_len,
                ad.texture_width, ad.texture_height,
                (uint32_t)ad.texture_format, ad.blend,
                ad.texture_paletted, ad.texture_bpp,
                ad.palette, ad.palette_len, ad.palette_bank, ad.tex_wrap,
                0u, ad.fog, 0u, ad.edge, ad.polygon_ids, ad.polygon_id_count,
                ad.obj_tile_data, ad.obj_tile_data_len, ad.obj_bpp,
                ad.obj_palette, ad.obj_palette_len, ad.oam, ad.oam_count,
                (uint32_t)ad.layer_order, ad.backdrop_bgr555,
                b, npix * 4u, 256u, 192u, (uint32_t)DUST_GPU_PIXEL_RGBA8, 0u);
            if (rc1 != 0 || rc2 != 0 || memcmp(a, b, npix * 4u) != 0) {
                fprintf(stderr, "FAIL: scene attr ex ffi mismatch (%s)\n",
                        dust_gpu_last_error(gpu));
                failed = 1;
            } else {
                printf("PASS scene: priority/semi ex ffi matches struct API\n");
            }
            free(a);
            free(b);
        }
    }

    // Invalid scene priority/semi fields rejected in both normal and affine OBJ.
    size_t pixels = 256u * 192u;
    uint8_t *scratch = malloc(pixels * 4u);
    if (!scratch) {
        fprintf(stderr, "FAIL: scene attr test OOM\n");
        return 1;
    }
    const dust_gpu_oam_entry bad_prio = {
        .x = 0, .y = 0, .tile = 0, .w = 8, .h = 8, .priority = 2u,
    };
    const dust_gpu_oam_entry bad_semi = {
        .x = 0, .y = 0, .tile = 0, .w = 8, .h = 8, .semi_transparent = 2u,
    };
    for (int aff = 0; aff < 2; aff++) {
        dust_gpu_scene_desc bad = base192;
        bad.obj_affine = aff ? 1u : 0u;
        for (int which = 0; which < 2; which++) {
            bad.oam = which ? &bad_semi : &bad_prio;
            bad.oam_count = 1u;
            if (dust_gpu_render_scene(gpu, &bad, scratch, pixels * 4u,
                                      256u, 192u, DUST_GPU_PIXEL_RGBA8) == 0) {
                fprintf(stderr, "FAIL: scene accepted invalid OAM attrs (aff=%d, which=%d)\n",
                        aff, which);
                failed = 1;
            }
        }
    }
    free(scratch);
    if (!failed) {
        printf("PASS scene: priority/semi OBJ attrs complete\n");
    }
    return failed;
}

static int test_scene_blend(dust_gpu_handle gpu) {
    enum { BG_TILES = 2u, OBJ_TILES = 64u };
    static uint8_t simple4[BG_TILES * 32u];
    static uint8_t simple8[BG_TILES * 64u];
    static uint8_t rich4[BG_TILES * 32u];
    static uint8_t rich8[BG_TILES * 64u];
    static uint8_t obj4[OBJ_TILES * 32u];
    static uint8_t obj8[OBJ_TILES * 64u];
    static uint16_t map_fill[32u * 32u];
    static uint16_t map_checker[32u * 32u];
    uint16_t simple_palette[256];
    uint16_t bg_palette[256];
    uint16_t obj_palette[256];
    const uint16_t blue = 0x7C00u; // pure blue backdrop
    const uint16_t red = 0x001Fu;  // pure red BG color 1
    int failed = 0;

    // Exact CPU formula oracle (manually computed floor division).
    {
        static const struct {
            uint8_t s, d;
            uint32_t eva, evb;
            uint8_t want;
        } oracle[] = {
            { 255, 0, 16, 0, 255 },
            { 255, 0, 0, 16, 0 },
            { 255, 0, 8, 8, 127 },
            { 255, 0, 6, 10, 95 },
            { 255, 0, 10, 6, 159 },
            { 0, 255, 6, 10, 159 },
            { 200, 100, 16, 0, 200 },
            { 200, 100, 0, 16, 100 },
            { 200, 100, 8, 8, 150 },
            { 200, 100, 6, 10, 137 },
            { 255, 255, 16, 16, 255 },
            { 7, 9, 8, 8, 8 },
        };
        for (size_t i = 0; i < sizeof(oracle) / sizeof(oracle[0]); i++) {
            uint8_t got = cpu_blend_channel(oracle[i].s, oracle[i].d,
                                            oracle[i].eva, oracle[i].evb);
            if (got != oracle[i].want) {
                fprintf(stderr, "FAIL: blend oracle[%zu] got %u want %u\n",
                        i, (unsigned)got, (unsigned)oracle[i].want);
                failed = 1;
            }
        }
        if (cpu_blend_half(255, 0) != 128u ||
            cpu_blend_half(200, 100) != 150u ||
            cpu_blend_half(7, 8) != 8u) {
            fprintf(stderr, "FAIL: blend half oracle\n");
            failed = 1;
        }
    }

    memset(simple4, 0, sizeof(simple4));
    memset(simple8, 0, sizeof(simple8));
    memset(simple4 + 32u, 0x11, 32u);
    memset(simple8 + 64u, 1, 64u);
    for (uint32_t i = 0; i < 256u; i++) simple_palette[i] = 0x7FFFu;
    simple_palette[1] = red;
    for (uint32_t i = 0; i < 32u * 32u; i++) map_fill[i] = 1u;
    for (uint32_t y = 0; y < 32u; y++) {
        for (uint32_t x = 0; x < 32u; x++) {
            map_checker[y * 32u + x] = ((x + y) & 1u) ? 1u : 0u;
        }
    }

    // Rich 4bpp/8bpp BG tile 1 with zero transparent tile 0 + checkerboard
    // map (hflip and bank 2 on 4bpp so palette banks are exercised).
    test_rng_state = 0x0B1E0D01u;
    memset(rich4, 0, sizeof(rich4));
    memset(rich8, 0, sizeof(rich8));
    for (uint32_t y = 0; y < 8u; y++) {
        for (uint32_t x = 0; x < 8u; x++) {
            uint32_t i4 = 1u + ((x * 5u + y * 3u) % 15u);
            if (x & 1u) rich4[32u + y * 4u + (x >> 1u)] |= (uint8_t)(i4 << 4u);
            else rich4[32u + y * 4u + (x >> 1u)] |= (uint8_t)i4;
            rich8[64u + y * 8u + x] =
                (uint8_t)(1u + ((x * 13u + y * 7u + 3u) % 255u));
        }
    }
    for (uint32_t i = 0; i < 256u; i++) {
        bg_palette[i] = (uint16_t)(test_rng() & 0x7FFFu);
        obj_palette[i] = (uint16_t)(test_rng() & 0x7FFFu);
    }
    for (uint32_t b = 0; b < 16u; b++) obj_palette[b * 16u] = 0x7FFFu;
    gen_obj_tiles(obj4, 4u, OBJ_TILES);
    gen_obj_tiles(obj8, 8u, OBJ_TILES);
    for (uint32_t y = 0; y < 32u; y++) {
        for (uint32_t x = 0; x < 32u; x++) {
            map_checker[y * 32u + x] = ((x + y) & 1u)
                ? (uint16_t)(1u | 0x400u | (2u << 12u)) : 0u;
        }
    }

    // Exact EVA/EVB weights on BG over backdrop (red BG over blue backdrop).
    dust_gpu_scene_desc simple;
    memset(&simple, 0, sizeof(simple));
    simple.layer_order = DUST_GPU_SCENE_BG_3D_OBJ;
    simple.bg_mode = DUST_GPU_SCENE_BG_TILEMAP;
    simple.bg_tile_data = simple4;
    simple.bg_tile_data_len = sizeof(simple4);
    simple.bg_bpp = DUST_GPU_TILE_BPP_4;
    simple.bg_palette = simple_palette;
    simple.bg_palette_len = 256u;
    simple.bg_map = map_fill;
    simple.bg_map_len = 32u * 32u;
    simple.map_width = 32u;
    simple.map_height = 32u;
    simple.backdrop_bgr555 = blue;
    simple.layer_blend.enabled = 1u;

    static const struct {
        uint32_t eva, evb;
        const char *name;
    } weights[] = {
        { 0u, 16u, "0/16" },
        { 8u, 8u, "8/8" },
        { 6u, 10u, "6/10" },
        { 10u, 6u, "10/6" },
        { 16u, 0u, "16/0" },
        { 0u, 0u, "0/0" },
        { 16u, 16u, "16/16 clamp" },
    };
    for (size_t i = 0; i < sizeof(weights) / sizeof(weights[0]); i++) {
        dust_gpu_scene_desc d = simple;
        d.layer_blend.eva = weights[i].eva;
        d.layer_blend.evb = weights[i].evb;
        char name[96];
        snprintf(name, sizeof(name),
                 "blend BG over backdrop eva/evb %s 256x192 RGBA",
                 weights[i].name);
        failed |= run_scene_case(gpu, name, &d, 256u, 192u, 0, 0);
    }

    // 8bpp BG over backdrop 256x384 BGRA with weight 6/10.
    {
        dust_gpu_scene_desc d = simple;
        d.bg_tile_data = simple8;
        d.bg_tile_data_len = sizeof(simple8);
        d.bg_bpp = DUST_GPU_TILE_BPP_8;
        d.layer_blend.eva = 6u;
        d.layer_blend.evb = 10u;
        failed |= run_scene_case(gpu,
            "blend BG 8bpp over backdrop 6/10 256x384 BGRA",
            &d, 256u, 384u, 1, 0);
    }

    // Transparent BG index 0: remains unblended backdrop (no behind sprites).
    {
        dust_gpu_scene_desc d = simple;
        d.bg_map = map_checker;
        d.layer_blend.eva = 6u;
        d.layer_blend.evb = 10u;
        failed |= run_scene_case(gpu,
            "blend BG transparent index0 over backdrop 256x192 RGBA",
            &d, 256u, 192u, 0, 0);
    }

    // Rich scene: BG + OBJ tilemap, 4/8bpp, 256x192/256x384, RGBA8/BGRA8.
    const dust_gpu_oam_entry oam192[] = {
        { .x = 8, .y = 12, .tile = 0, .w = 32, .h = 32,
          .priority = 1u, .semi_transparent = 1u },
        { .x = 24, .y = 20, .tile = 8, .w = 32, .h = 32,
          .priority = 0u, .semi_transparent = 1u },
        { .x = 100, .y = 40, .tile = 16, .w = 32, .h = 32,
          .priority = 1u },
        { .x = 120, .y = 44, .tile = 24, .w = 16, .h = 16,
          .priority = 0u },
        { .x = 200, .y = 140, .tile = 32, .w = 32, .h = 32,
          .flags = DUST_GPU_OAM_HFLIP | (3u << DUST_GPU_OAM_BANK_SHIFT),
          .priority = 0u, .semi_transparent = 1u },
    };
    const dust_gpu_oam_entry oam384[] = {
        { .x = 20, .y = 40, .tile = 0, .w = 32, .h = 32,
          .priority = 1u, .semi_transparent = 1u },
        { .x = 48, .y = 52, .tile = 8, .w = 32, .h = 32,
          .priority = 0u, .semi_transparent = 1u },
        { .x = 160, .y = 210, .tile = 16, .w = 32, .h = 32,
          .priority = 1u },
        { .x = 188, .y = 230, .tile = 24, .w = 32, .h = 32,
          .priority = 0u },
        { .x = 32, .y = 320, .tile = 32, .w = 32, .h = 32,
          .priority = 1u, .semi_transparent = 1u },
        { .x = 64, .y = 300, .tile = 40, .w = 16, .h = 16,
          .priority = 0u, .semi_transparent = 1u },
    };
    const dust_gpu_oam_entry aff192[] = {
        { .x = 12, .y = 14, .tile = 0, .w = 32, .h = 32,
          .flags = DUST_GPU_OAM_AFFINE,
          .pa = 222, .pb = -128, .pc = 128, .pd = 222,
          .priority = 1u, .semi_transparent = 1u },
        { .x = 60, .y = 20, .tile = 16, .w = 32, .h = 32,
          .flags = DUST_GPU_OAM_AFFINE | DUST_GPU_OAM_DOUBLE_SIZE,
          .pa = 128, .pb = 0, .pc = 0, .pd = 128,
          .priority = 0u },
        { .x = 120, .y = 60, .tile = 32, .w = 16, .h = 16,
          .flags = DUST_GPU_OAM_AFFINE,
          .pa = 256, .pb = 0, .pc = 0, .pd = 256,
          .priority = 1u, .semi_transparent = 1u },
        { .x = 160, .y = 80, .tile = 40, .w = 16, .h = 16,
          .flags = DUST_GPU_OAM_AFFINE | DUST_GPU_OAM_HFLIP,
          .pa = 0, .pb = 256, .pc = -256, .pd = 0,
          .priority = 0u },
    };
    const dust_gpu_oam_entry aff384[] = {
        { .x = 24, .y = 32, .tile = 0, .w = 32, .h = 32,
          .flags = DUST_GPU_OAM_AFFINE,
          .pa = 0, .pb = 256, .pc = -256, .pd = 0,
          .priority = 1u, .semi_transparent = 1u },
        { .x = 80, .y = 40, .tile = 16, .w = 32, .h = 32,
          .flags = DUST_GPU_OAM_AFFINE | DUST_GPU_OAM_DOUBLE_SIZE,
          .pa = 160, .pb = -80, .pc = 80, .pd = 160,
          .priority = 0u, .semi_transparent = 1u },
        { .x = 40, .y = 250, .tile = 24, .w = 32, .h = 32,
          .flags = DUST_GPU_OAM_AFFINE,
          .pa = 256, .pb = 0, .pc = 0, .pd = 256,
          .priority = 1u },
        { .x = 140, .y = 300, .tile = 40, .w = 16, .h = 16,
          .flags = DUST_GPU_OAM_AFFINE,
          .pa = 512, .pb = 0, .pc = 0, .pd = 512,
          .priority = 0u, .semi_transparent = 1u },
    };

    float ortho192[4][4], ortho384[4][4];
    ortho_pixel_matrix(ortho192, 256.0f, 192.0f);
    ortho_pixel_matrix(ortho384, 256.0f, 384.0f);
    dust_gpu_vertex_3d solid192[6], solid384[12];
    size_t nsolid192 = 0, nsolid384 = 0;
    const float col[4] = {
        140.0f / 255.0f, 190.0f / 255.0f, 80.0f / 255.0f, 1.0f,
    };
    push_quad(solid192, &nsolid192, ortho192, 96.0f, 48.0f, 176.0f, 144.0f,
              0.5f, col, 0.0f, 0.0f, 1.0f, 1.0f);
    push_quad(solid384, &nsolid384, ortho384, 96.0f, 48.0f, 176.0f, 144.0f,
              0.5f, col, 0.0f, 0.0f, 1.0f, 1.0f);
    push_quad(solid384, &nsolid384, ortho384, 96.0f, 216.0f, 176.0f, 312.0f,
              0.5f, col, 0.0f, 0.0f, 1.0f, 1.0f);

    dust_gpu_scene_desc base;
    memset(&base, 0, sizeof(base));
    base.layer_order = DUST_GPU_SCENE_BG_3D_OBJ;
    base.bg_mode = DUST_GPU_SCENE_BG_TILEMAP;
    base.bg_tile_data = rich4;
    base.bg_tile_data_len = sizeof(rich4);
    base.bg_bpp = DUST_GPU_TILE_BPP_4;
    base.bg_palette = bg_palette;
    base.bg_palette_len = 256u;
    base.bg_map = map_checker;
    base.bg_map_len = 32u * 32u;
    base.map_width = 32u;
    base.map_height = 32u;
    base.scroll_x = 3u;
    base.scroll_y = 5u;
    base.vertices = solid192;
    base.vertex_count = nsolid192;
    base.texture_format = DUST_GPU_PIXEL_RGBA8;
    base.obj_tile_data = obj4;
    base.obj_tile_data_len = sizeof(obj4);
    base.obj_bpp = DUST_GPU_TILE_BPP_4;
    base.obj_palette = obj_palette;
    base.obj_palette_len = 256u;
    base.oam = oam192;
    base.oam_count = sizeof(oam192) / sizeof(oam192[0]);
    base.backdrop_bgr555 = blue;
    base.layer_blend.enabled = 1u;
    base.layer_blend.eva = 6u;
    base.layer_blend.evb = 10u;

    dust_gpu_scene_desc base384 = base;
    base384.bg_tile_data = rich8;
    base384.bg_tile_data_len = sizeof(rich8);
    base384.bg_bpp = DUST_GPU_TILE_BPP_8;
    base384.scroll_x = 1u;
    base384.scroll_y = 7u;
    base384.vertices = solid384;
    base384.vertex_count = nsolid384;
    base384.obj_tile_data = obj8;
    base384.obj_tile_data_len = sizeof(obj8);
    base384.obj_bpp = DUST_GPU_TILE_BPP_8;
    base384.oam = oam384;
    base384.oam_count = sizeof(oam384) / sizeof(oam384[0]);

    dust_gpu_scene_desc d;
    // OBJ over BG (behind/above, semi override and force-alpha) 4/8bpp.
    d = base;
    d.vertex_count = 0;
    failed |= run_scene_case(gpu,
        "blend OBJ over BG tilemap 6/10 256x192 RGBA",
        &d, 256u, 192u, 0, 0);
    d.layer_blend.force_alpha_blend = 1u;
    failed |= run_scene_case(gpu,
        "blend OBJ over BG force alpha 6/10 256x192 RGBA",
        &d, 256u, 192u, 0, 0);
    d = base384;
    d.vertices = solid384;
    d.vertex_count = 0;
    failed |= run_scene_case(gpu,
        "blend OBJ over BG tilemap 6/10 256x384 BGRA",
        &d, 256u, 384u, 1, 0);

    // OBJ only over backdrop (semi override vs forced alpha).
    d = base;
    d.bg_mode = DUST_GPU_SCENE_BG_NONE;
    d.vertex_count = 0;
    d.layer_blend.eva = 8u;
    d.layer_blend.evb = 8u;
    failed |= run_scene_case(gpu,
        "blend OBJ over backdrop 8/8 256x192 RGBA",
        &d, 256u, 192u, 0, 0);
    d.layer_blend.force_alpha_blend = 1u;
    failed |= run_scene_case(gpu,
        "blend OBJ over backdrop force alpha 8/8 256x192 RGBA",
        &d, 256u, 192u, 0, 0);

    // OBJ over 3D (no BG) and full BG+3D+OBJ in all layer orders.
    d = base;
    d.bg_mode = DUST_GPU_SCENE_BG_NONE;
    d.layer_blend.eva = 10u;
    d.layer_blend.evb = 6u;
    failed |= run_scene_case(gpu,
        "blend OBJ over 3D 10/6 256x192 RGBA",
        &d, 256u, 192u, 0, 1);
    for (int order = 0; order < 3; order++) {
        d = base;
        d.layer_order = (dust_gpu_scene_order)order;
        const char *names[3] = {
            "blend full BG_3D_OBJ 6/10 256x192 RGBA",
            "blend full 3D_BG_OBJ 6/10 256x192 RGBA",
            "blend full BG_OBJ_3D 6/10 256x192 RGBA",
        };
        failed |= run_scene_case(gpu, names[order], &d, 256u, 192u, 0, 1);
    }
    d = base384;
    failed |= run_scene_case(gpu,
        "blend full BG_3D_OBJ 6/10 256x384 BGRA",
        &d, 256u, 384u, 1, 1);

    // Affine BG + affine OBJ combinations.
    d = base;
    d.vertex_count = 0;
    d.bg_mode = DUST_GPU_SCENE_BG_AFFINE;
    d.pa = 256; d.pb = 0; d.pc = 0; d.pd = 256;
    d.ref_x = (128 + 5) * 256;
    d.ref_y = (96 + 9) * 256;
    d.map_mode = DUST_GPU_AFFINE_WRAP;
    d.obj_affine = 1u;
    d.oam = aff192;
    d.oam_count = sizeof(aff192) / sizeof(aff192[0]);
    failed |= run_scene_case(gpu,
        "blend affine BG+OBJ 6/10 256x192 RGBA",
        &d, 256u, 192u, 0, 0);
    d = base384;
    d.vertices = solid384;
    d.vertex_count = 0;
    d.bg_mode = DUST_GPU_SCENE_BG_AFFINE;
    d.pa = 222; d.pb = -128; d.pc = 128; d.pd = 222;
    d.ref_x = 128 * 256;
    d.ref_y = 192 * 256;
    d.map_mode = DUST_GPU_AFFINE_CLAMP;
    d.obj_affine = 1u;
    d.oam = aff384;
    d.oam_count = sizeof(aff384) / sizeof(aff384[0]);
    failed |= run_scene_case(gpu,
        "blend affine BG+OBJ 6/10 256x384 BGRA",
        &d, 256u, 384u, 1, 1);

    // Extended FFI bridge with blend descriptor matches struct API.
    {
        dust_gpu_scene_desc ad = base;
        ad.vertex_count = 0;
        size_t npix = 256u * 192u;
        uint8_t *a = malloc(npix * 4u);
        uint8_t *b = malloc(npix * 4u);
        if (!a || !b) {
            free(a);
            free(b);
            fprintf(stderr, "FAIL: scene blend ex2 ffi OOM\n");
            failed = 1;
        } else {
            int rc1 = dust_gpu_render_scene(
                gpu, &ad, a, npix * 4u, 256u, 192u, DUST_GPU_PIXEL_RGBA8);
            int rc2 = dust_gpu_render_scene_ex2_ffi(
                gpu,
                ad.bg_tile_data, ad.bg_tile_data_len, ad.bg_mode, ad.bg_bpp,
                ad.bg_palette, ad.bg_palette_len, ad.bg_map, ad.bg_map_len,
                ad.map_width, ad.map_height, ad.scroll_x, ad.scroll_y,
                ad.pa, ad.pb, ad.pc, ad.pd, ad.ref_x, ad.ref_y, ad.map_mode,
                ad.vertices, ad.vertex_count,
                ad.texture_pixels, ad.texture_len,
                ad.texture_width, ad.texture_height,
                (uint32_t)ad.texture_format, ad.blend,
                ad.texture_paletted, ad.texture_bpp,
                ad.palette, ad.palette_len, ad.palette_bank, ad.tex_wrap,
                0u, ad.fog, 0u, ad.edge, ad.polygon_ids, ad.polygon_id_count,
                ad.obj_tile_data, ad.obj_tile_data_len, ad.obj_bpp,
                ad.obj_palette, ad.obj_palette_len, ad.oam, ad.oam_count,
                (uint32_t)ad.layer_order, ad.backdrop_bgr555,
                b, npix * 4u, 256u, 192u, (uint32_t)DUST_GPU_PIXEL_RGBA8,
                0u, &ad.layer_blend);
            if (rc1 != 0 || rc2 != 0 || memcmp(a, b, npix * 4u) != 0) {
                fprintf(stderr, "FAIL: scene blend ex2 ffi mismatch (%s)\n",
                        dust_gpu_last_error(gpu));
                failed = 1;
            } else {
                printf("PASS scene: blend ex2 ffi matches struct API 256x192 RGBA\n");
            }
            free(a);
            free(b);
        }
    }

    // Invalid EVA/EVB/flags rejected (enabled or disabled).
    {
        size_t pixels = 256u * 192u;
        uint8_t *scratch = malloc(pixels * 4u);
        if (!scratch) {
            fprintf(stderr, "FAIL: scene blend test OOM\n");
            return 1;
        }
#define EXPECT_BLEND_REJECT(what, stmt) do { \
            dust_gpu_scene_desc bad = base; \
            stmt; \
            if (dust_gpu_render_scene(gpu, &bad, scratch, pixels * 4u, \
                                      256u, 192u, DUST_GPU_PIXEL_RGBA8) == 0) { \
                fprintf(stderr, "FAIL: scene blend accepted %s\n", what); \
                failed = 1; \
            } \
        } while (0)
        EXPECT_BLEND_REJECT("EVA 17", bad.layer_blend.eva = 17u);
        EXPECT_BLEND_REJECT("EVB 17", bad.layer_blend.evb = 17u);
        EXPECT_BLEND_REJECT("enabled 2", bad.layer_blend.enabled = 2u);
        EXPECT_BLEND_REJECT("force_alpha_blend 2",
                            bad.layer_blend.force_alpha_blend = 2u);
        EXPECT_BLEND_REJECT("disabled EVA 17",
                            bad.layer_blend.enabled = 0u;
                            bad.layer_blend.eva = 17u);
        EXPECT_BLEND_REJECT("disabled EVB 17",
                            bad.layer_blend.enabled = 0u;
                            bad.layer_blend.evb = 17u);
#undef EXPECT_BLEND_REJECT
        if (!failed) printf("PASS scene: blend invalid EVA/EVB/flags rejections\n");
        free(scratch);
    }
    if (!failed) printf("PASS scene: EVA/EVB blend pixel-diff cases complete\n");
    return failed;
}

static int run_brightness_case(
    dust_gpu_handle gpu, const char *name,
    const uint8_t *src, uint32_t w, uint32_t h,
    int format_bgra, uint32_t mode, uint32_t evy
) {
    size_t pixels = (size_t)w * h;
    size_t bytes = pixels * 4u;
    uint8_t *got = malloc(bytes);
    uint8_t *exp = malloc(bytes);
    if (!got || !exp) {
        free(got);
        free(exp);
        fprintf(stderr, "FAIL: %s out of memory\n", name);
        return 1;
    }
    memcpy(exp, src, bytes);
    cpu_apply_brightness_buffer(exp, pixels, mode, evy);
    dust_gpu_brightness b = { .mode = mode, .evy = evy };
    int rc = dust_gpu_apply_brightness(
        gpu, src, bytes, w, h,
        format_bgra ? DUST_GPU_PIXEL_BGRA8 : DUST_GPU_PIXEL_RGBA8,
        &b, got, bytes);
    int failed;
    if (rc != 0) {
        failed = fail(name, gpu);
    } else {
        failed = compare_exact(name, got, exp, w, h, gpu);
    }
    if (!failed) printf("PASS brightness: %s\n", name);
    free(got);
    free(exp);
    return failed;
}

static int test_mosaic(dust_gpu_handle gpu) {
    enum { BG_TILES = 16u, OBJ_TILES = 64u };
    static uint8_t bg4[BG_TILES * 32u];
    static uint8_t bg8[BG_TILES * 64u];
    static uint8_t obj4[OBJ_TILES * 32u];
    static uint8_t obj8[OBJ_TILES * 64u];
    uint16_t bg_palette[256];
    uint16_t obj_palette[256];
    static uint16_t map32[32u * 32u];
    const uint16_t backdrop = 0x03E0u; // pure green
    int failed = 0;

    test_rng_state = 0x0A0BA1C1u;
    gen_bg_tiles(bg4, 4u, BG_TILES);
    gen_bg_tiles(bg8, 8u, BG_TILES);
    gen_bg_palette(bg_palette);
    gen_bg_map(map32, 32u, 32u, BG_TILES);
    gen_obj_tiles(obj4, 4u, OBJ_TILES);
    gen_obj_tiles(obj8, 8u, OBJ_TILES);
    for (uint32_t i = 0; i < 256u; i++) {
        obj_palette[i] = (uint16_t)(test_rng() & 0x7FFFu);
    }
    for (uint32_t b = 0; b < 16u; b++) obj_palette[b * 16u] = 0x7FFFu;

    dust_gpu_scene_desc bg;
    memset(&bg, 0, sizeof(bg));
    bg.layer_order = DUST_GPU_SCENE_BG_3D_OBJ;
    bg.bg_mode = DUST_GPU_SCENE_BG_TILEMAP;
    bg.bg_tile_data = bg4;
    bg.bg_tile_data_len = sizeof(bg4);
    bg.bg_bpp = DUST_GPU_TILE_BPP_4;
    bg.bg_palette = bg_palette;
    bg.bg_palette_len = 256u;
    bg.bg_map = map32;
    bg.bg_map_len = 32u * 32u;
    bg.map_width = 32u;
    bg.map_height = 32u;
    bg.scroll_x = 37u;
    bg.scroll_y = 211u;
    bg.backdrop_bgr555 = backdrop;

    dust_gpu_scene_desc d = bg;
    d.mosaic.bg_h = 2u; d.mosaic.bg_v = 2u;
    failed |= run_scene_case(gpu, "mosaic BG tilemap 2x2 256x192 RGBA",
                             &d, 256u, 192u, 0, 0);
    d.mosaic.bg_h = 4u; d.mosaic.bg_v = 2u;
    failed |= run_scene_case(gpu, "mosaic BG tilemap 4x2 256x192 RGBA",
                             &d, 256u, 192u, 0, 0);
    d = bg;
    d.bg_tile_data = bg8;
    d.bg_tile_data_len = sizeof(bg8);
    d.bg_bpp = DUST_GPU_TILE_BPP_8;
    d.mosaic.bg_h = 8u; d.mosaic.bg_v = 8u;
    failed |= run_scene_case(gpu, "mosaic BG tilemap 8x8 8bpp 256x384 BGRA",
                             &d, 256u, 384u, 1, 0);
    d.mosaic.bg_h = 8u; d.mosaic.bg_v = 4u;
    failed |= run_scene_case(gpu, "mosaic BG tilemap 8x4 8bpp 256x192 BGRA",
                             &d, 256u, 192u, 1, 0);
    // Disabled axes (0 and 1) keep the unmosaic path byte-exact.
    d = bg;
    d.mosaic.bg_h = 1u; d.mosaic.bg_v = 1u;
    failed |= run_scene_case(gpu, "mosaic BG disabled size 1 256x192 RGBA",
                             &d, 256u, 192u, 0, 0);
    d.mosaic.bg_h = 0u; d.mosaic.bg_v = 1u;
    failed |= run_scene_case(gpu, "mosaic BG disabled size 0/1 256x192 BGRA",
                             &d, 256u, 192u, 1, 0);

    // Affine BG mosaic (wrap and clamp, rotated/scaled, 4/8bpp).
    dust_gpu_scene_desc aff = bg;
    aff.bg_mode = DUST_GPU_SCENE_BG_AFFINE;
    aff.pa = 222; aff.pb = -128; aff.pc = 128; aff.pd = 222;
    aff.ref_x = (128 + 37) * 256;
    aff.ref_y = (96 + 211) * 256;
    aff.map_mode = DUST_GPU_AFFINE_WRAP;
    d = aff;
    d.mosaic.bg_h = 4u; d.mosaic.bg_v = 4u;
    failed |= run_scene_case(gpu, "mosaic affine BG 4x4 wrap 256x192 RGBA",
                             &d, 256u, 192u, 0, 0);
    d.mosaic.bg_h = 8u; d.mosaic.bg_v = 2u;
    failed |= run_scene_case(gpu, "mosaic affine BG 8x2 wrap 256x192 BGRA",
                             &d, 256u, 192u, 1, 0);
    d = aff;
    d.bg_tile_data = bg8;
    d.bg_tile_data_len = sizeof(bg8);
    d.bg_bpp = DUST_GPU_TILE_BPP_8;
    d.pa = 180; d.pb = 90; d.pc = -90; d.pd = 180;
    d.ref_x = -400 * 256;
    d.ref_y = -200 * 256;
    d.map_mode = DUST_GPU_AFFINE_CLAMP;
    d.mosaic.bg_h = 2u; d.mosaic.bg_v = 8u;
    failed |= run_scene_case(gpu, "mosaic affine BG 2x8 8bpp clamp 256x384 BGRA",
                             &d, 256u, 384u, 1, 0);

    // OBJ mosaic (normal sprites): aligned/non-aligned, flips, banks,
    // offscreen clipping, priority groups.
    const dust_gpu_oam_entry oam_normal[] = {
        { .x = 13, .y = 17, .tile = 0, .w = 32, .h = 32,
          .flags = DUST_GPU_OAM_HFLIP | (2u << DUST_GPU_OAM_BANK_SHIFT),
          .priority = 1u },
        { .x = 101, .y = 59, .tile = 8, .w = 16, .h = 16,
          .flags = DUST_GPU_OAM_VFLIP, .priority = 0u },
        { .x = -5, .y = 150, .tile = 16, .w = 32, .h = 32,
          .priority = 0u },
        { .x = 251, .y = 180, .tile = 24, .w = 32, .h = 32,
          .flags = (5u << DUST_GPU_OAM_BANK_SHIFT), .priority = 1u },
    };
    dust_gpu_scene_desc obj;
    memset(&obj, 0, sizeof(obj));
    obj.layer_order = DUST_GPU_SCENE_BG_3D_OBJ;
    obj.bg_mode = DUST_GPU_SCENE_BG_NONE;
    obj.obj_tile_data = obj4;
    obj.obj_tile_data_len = sizeof(obj4);
    obj.obj_bpp = DUST_GPU_TILE_BPP_4;
    obj.obj_palette = obj_palette;
    obj.obj_palette_len = 256u;
    obj.oam = oam_normal;
    obj.oam_count = sizeof(oam_normal) / sizeof(oam_normal[0]);
    obj.backdrop_bgr555 = backdrop;
    d = obj;
    d.mosaic.obj_h = 4u; d.mosaic.obj_v = 4u;
    failed |= run_scene_case(gpu, "mosaic OBJ 4x4 256x192 RGBA",
                             &d, 256u, 192u, 0, 0);
    d.mosaic.obj_h = 8u; d.mosaic.obj_v = 2u;
    failed |= run_scene_case(gpu, "mosaic OBJ 8x2 256x192 BGRA",
                             &d, 256u, 192u, 1, 0);
    d = obj;
    d.obj_tile_data = obj8;
    d.obj_tile_data_len = sizeof(obj8);
    d.obj_bpp = DUST_GPU_TILE_BPP_8;
    d.mosaic.obj_h = 2u; d.mosaic.obj_v = 8u;
    failed |= run_scene_case(gpu, "mosaic OBJ 2x8 8bpp 256x384 RGBA",
                             &d, 256u, 384u, 0, 0);
    d = obj;
    d.mosaic.obj_h = 1u; d.mosaic.obj_v = 1u;
    failed |= run_scene_case(gpu, "mosaic OBJ disabled size 1 256x192 RGBA",
                             &d, 256u, 192u, 0, 0);

    // Affine OBJ mosaic including double-size, rotation, clip box, edge
    // clipping and offscreen skip.
    const dust_gpu_oam_entry oam_aff[] = {
        { .x = 12, .y = 16, .tile = 0, .w = 32, .h = 32,
          .flags = DUST_GPU_OAM_AFFINE | DUST_GPU_OAM_HFLIP |
                   (2u << DUST_GPU_OAM_BANK_SHIFT),
          .pa = 222, .pb = -128, .pc = 128, .pd = 222 },
        { .x = 96, .y = 48, .tile = 8, .w = 16, .h = 16,
          .flags = DUST_GPU_OAM_AFFINE | DUST_GPU_OAM_DOUBLE_SIZE |
                   DUST_GPU_OAM_VFLIP,
          .pa = 128, .pb = 0, .pc = 0, .pd = 128, .priority = 1u },
        { .x = 176, .y = 64, .tile = 16, .w = 32, .h = 32,
          .flags = DUST_GPU_OAM_AFFINE | DUST_GPU_OAM_HFLIP |
                   (5u << DUST_GPU_OAM_BANK_SHIFT),
          .pa = 0, .pb = 256, .pc = -256, .pd = 0,
          .clip_x = 180, .clip_y = 68, .clip_w = 20, .clip_h = 24 },
        { .x = -10, .y = 148, .tile = 32, .w = 32, .h = 32,
          .flags = DUST_GPU_OAM_AFFINE,
          .pa = 512, .pb = 0, .pc = 0, .pd = 512, .priority = 1u },
        { .x = 250, .y = 190, .tile = 40,
          .w = 32, .h = 32, .flags = DUST_GPU_OAM_AFFINE,
          .pa = 256, .pb = 0, .pc = 0, .pd = 256 },
    };
    dust_gpu_scene_desc oa = obj;
    oa.obj_affine = 1u;
    oa.oam = oam_aff;
    oa.oam_count = sizeof(oam_aff) / sizeof(oam_aff[0]);
    d = oa;
    d.mosaic.obj_h = 4u; d.mosaic.obj_v = 4u;
    failed |= run_scene_case(gpu, "mosaic affine OBJ 4x4 256x192 RGBA",
                             &d, 256u, 192u, 0, 0);
    d.mosaic.obj_h = 8u; d.mosaic.obj_v = 2u;
    failed |= run_scene_case(gpu, "mosaic affine OBJ 8x2 256x192 BGRA",
                             &d, 256u, 192u, 1, 0);
    d = oa;
    d.obj_tile_data = obj8;
    d.obj_tile_data_len = sizeof(obj8);
    d.obj_bpp = DUST_GPU_TILE_BPP_8;
    d.mosaic.obj_h = 2u; d.mosaic.obj_v = 4u;
    failed |= run_scene_case(gpu, "mosaic affine OBJ 2x4 8bpp 256x384 RGBA",
                             &d, 256u, 384u, 0, 0);

    // Combined BG + OBJ scene with priority, semi-transparency and EVA/EVB.
    const dust_gpu_oam_entry oam_mix[] = {
        { .x = 13, .y = 17, .tile = 0, .w = 32, .h = 32,
          .flags = DUST_GPU_OAM_HFLIP | (2u << DUST_GPU_OAM_BANK_SHIFT),
          .priority = 1u, .semi_transparent = 1u },
        { .x = 61, .y = 43, .tile = 8, .w = 32, .h = 32,
          .priority = 0u },
        { .x = -5, .y = 150, .tile = 16, .w = 32, .h = 32,
          .priority = 1u },
        { .x = 199, .y = 101, .tile = 24, .w = 16, .h = 16,
          .flags = DUST_GPU_OAM_VFLIP, .priority = 0u,
          .semi_transparent = 1u },
    };
    dust_gpu_scene_desc combo = bg;
    combo.obj_tile_data = obj4;
    combo.obj_tile_data_len = sizeof(obj4);
    combo.obj_bpp = DUST_GPU_TILE_BPP_4;
    combo.obj_palette = obj_palette;
    combo.obj_palette_len = 256u;
    combo.oam = oam_mix;
    combo.oam_count = sizeof(oam_mix) / sizeof(oam_mix[0]);
    d = combo;
    d.mosaic.bg_h = 4u; d.mosaic.bg_v = 2u;
    d.mosaic.obj_h = 8u; d.mosaic.obj_v = 4u;
    failed |= run_scene_case(gpu,
        "mosaic combo BG 4x2 OBJ 8x4 priority/semi 256x192 RGBA",
        &d, 256u, 192u, 0, 1);

    dust_gpu_scene_desc aff384 = aff;
    aff384.bg_tile_data = bg8;
    aff384.bg_tile_data_len = sizeof(bg8);
    aff384.bg_bpp = DUST_GPU_TILE_BPP_8;
    aff384.pa = 180; aff384.pb = 90; aff384.pc = -90; aff384.pd = 180;
    aff384.ref_x = 128 * 256; aff384.ref_y = 192 * 256;
    aff384.map_mode = DUST_GPU_AFFINE_WRAP;
    d = aff384;
    d.layer_order = DUST_GPU_SCENE_BG_OBJ_3D;
    d.obj_tile_data = obj8;
    d.obj_tile_data_len = sizeof(obj8);
    d.obj_bpp = DUST_GPU_TILE_BPP_8;
    d.obj_palette = obj_palette;
    d.obj_palette_len = 256u;
    d.obj_affine = 1u;
    d.oam = oam_aff;
    d.oam_count = sizeof(oam_aff) / sizeof(oam_aff[0]);
    d.mosaic.bg_h = 8u; d.mosaic.bg_v = 2u;
    d.mosaic.obj_h = 2u; d.mosaic.obj_v = 8u;
    failed |= run_scene_case(gpu,
        "mosaic combo affine BG 8x2 affine OBJ 2x8 256x384 BGRA",
        &d, 256u, 384u, 1, 0);

    d = combo;
    d.mosaic.bg_h = 2u; d.mosaic.bg_v = 8u;
    d.mosaic.obj_h = 4u; d.mosaic.obj_v = 4u;
    d.layer_blend.enabled = 1u;
    d.layer_blend.eva = 6u;
    d.layer_blend.evb = 10u;
    d.layer_blend.force_alpha_blend = 0u;
    failed |= run_scene_case(gpu,
        "mosaic combo BG 2x8 OBJ 4x4 EVA/EVB 6/10 256x192 RGBA",
        &d, 256u, 192u, 0, 0);
    d.layer_blend.force_alpha_blend = 1u;
    failed |= run_scene_case(gpu,
        "mosaic combo BG 2x8 OBJ 4x4 EVA/EVB force-alpha 256x384 BGRA",
        &d, 256u, 384u, 1, 1);

    // Extended FFI bridge matches the struct API, and invalid sizes >16
    // are rejected for every component.
    {
        dust_gpu_scene_desc ad = d;
        size_t npix = 256u * 384u;
        uint8_t *a = malloc(npix * 4u);
        uint8_t *b = malloc(npix * 4u);
        if (!a || !b) {
            free(a); free(b);
            fprintf(stderr, "FAIL: mosaic ex3 ffi OOM\n");
            failed = 1;
        } else {
            int rc1 = dust_gpu_render_scene(
                gpu, &ad, a, npix * 4u, 256u, 384u,
                DUST_GPU_PIXEL_BGRA8);
            dust_gpu_mosaic mos = ad.mosaic;
            int rc2 = dust_gpu_render_scene_ex3_ffi(
                gpu,
                ad.bg_tile_data, ad.bg_tile_data_len, ad.bg_mode, ad.bg_bpp,
                ad.bg_palette, ad.bg_palette_len, ad.bg_map, ad.bg_map_len,
                ad.map_width, ad.map_height, ad.scroll_x, ad.scroll_y,
                ad.pa, ad.pb, ad.pc, ad.pd, ad.ref_x, ad.ref_y, ad.map_mode,
                ad.vertices, ad.vertex_count,
                ad.texture_pixels, ad.texture_len,
                ad.texture_width, ad.texture_height,
                (uint32_t)ad.texture_format, ad.blend,
                ad.texture_paletted, ad.texture_bpp,
                ad.palette, ad.palette_len, ad.palette_bank, ad.tex_wrap,
                0u, ad.fog, 0u, ad.edge, ad.polygon_ids, ad.polygon_id_count,
                ad.obj_tile_data, ad.obj_tile_data_len, ad.obj_bpp,
                ad.obj_palette, ad.obj_palette_len, ad.oam, ad.oam_count,
                (uint32_t)ad.layer_order, ad.backdrop_bgr555,
                b, npix * 4u, 256u, 384u, (uint32_t)DUST_GPU_PIXEL_BGRA8,
                ad.obj_affine, &ad.layer_blend, &mos);
            if (rc1 != 0 || rc2 != 0 || memcmp(a, b, npix * 4u) != 0) {
                fprintf(stderr, "FAIL: mosaic ex3 ffi mismatch (%s)\n",
                        dust_gpu_last_error(gpu));
                failed = 1;
            } else {
                printf("PASS scene: mosaic ex3 ffi matches struct API 256x384 BGRA\n");
            }
            free(a); free(b);
        }
    }
    {
        size_t pixels = 256u * 192u;
        uint8_t *scratch = malloc(pixels * 4u);
        if (!scratch) {
            fprintf(stderr, "FAIL: mosaic test OOM\n");
            return 1;
        }
#define EXPECT_MOSAIC_REJECT(what, stmt) do { \
            dust_gpu_scene_desc bad = combo; \
            stmt; \
            if (dust_gpu_render_scene(gpu, &bad, scratch, pixels * 4u, \
                                      256u, 192u, DUST_GPU_PIXEL_RGBA8) == 0) { \
                fprintf(stderr, "FAIL: scene mosaic accepted %s\n", what); \
                failed = 1; \
            } \
        } while (0)
        EXPECT_MOSAIC_REJECT("bg_h 17", bad.mosaic.bg_h = 17u);
        EXPECT_MOSAIC_REJECT("bg_v 17", bad.mosaic.bg_v = 17u);
        EXPECT_MOSAIC_REJECT("obj_h 17", bad.mosaic.obj_h = 17u);
        EXPECT_MOSAIC_REJECT("obj_v 17", bad.mosaic.obj_v = 17u);
        EXPECT_MOSAIC_REJECT("bg_h max u32", bad.mosaic.bg_h = 0xFFFFFFFFu);
#undef EXPECT_MOSAIC_REJECT
        free(scratch);
        if (!failed) printf("PASS scene: mosaic invalid size rejections\n");
    }
    if (!failed) printf("PASS scene: 2D mosaic pixel-diff cases complete\n");
    return failed;
}

static int test_brightness(dust_gpu_handle gpu) {
    int failed = 0;
    const uint32_t W = DS_W;
    const uint32_t H192 = 192u;
    const uint32_t H384 = DS_H;
    uint8_t *rgba192 = malloc((size_t)W * H192 * 4u);
    uint8_t *bgra192 = malloc((size_t)W * H192 * 4u);
    uint8_t *rgba384 = malloc((size_t)W * H384 * 4u);
    uint8_t *bgra384 = malloc((size_t)W * H384 * 4u);
    if (!rgba192 || !bgra192 || !rgba384 || !bgra384) {
        fprintf(stderr, "FAIL: brightness test OOM\n");
        failed = 1;
        goto done;
    }
    make_ds_pattern(rgba192, W, H192);
    rgba_to_bgra(rgba192, bgra192, (size_t)W * H192);
    make_ds_pattern(rgba384, W, H384);
    rgba_to_bgra(rgba384, bgra384, (size_t)W * H384);

    // Identity: NONE (any EVY), and EVY 0 for increase/decrease.
    failed |= run_brightness_case(gpu, "none identity 256x192 RGBA",
                                  rgba192, W, H192, 0,
                                  DUST_GPU_BRIGHTNESS_NONE, 0u);
    failed |= run_brightness_case(gpu, "none evy16 identity 256x192 BGRA",
                                  bgra192, W, H192, 1,
                                  DUST_GPU_BRIGHTNESS_NONE, 16u);
    failed |= run_brightness_case(gpu, "increase evy0 identity 256x192 RGBA",
                                  rgba192, W, H192, 0,
                                  DUST_GPU_BRIGHTNESS_INCREASE, 0u);
    failed |= run_brightness_case(gpu, "decrease evy0 identity 256x192 BGRA",
                                  bgra192, W, H192, 1,
                                  DUST_GPU_BRIGHTNESS_DECREASE, 0u);

    // EVY 1/8/16 increase/decrease on 256x192 and 256x384, RGBA8/BGRA8.
    failed |= run_brightness_case(gpu, "increase evy1 256x192 RGBA",
                                  rgba192, W, H192, 0,
                                  DUST_GPU_BRIGHTNESS_INCREASE, 1u);
    failed |= run_brightness_case(gpu, "decrease evy1 256x192 RGBA",
                                  rgba192, W, H192, 0,
                                  DUST_GPU_BRIGHTNESS_DECREASE, 1u);
    failed |= run_brightness_case(gpu, "increase evy8 256x192 BGRA",
                                  bgra192, W, H192, 1,
                                  DUST_GPU_BRIGHTNESS_INCREASE, 8u);
    failed |= run_brightness_case(gpu, "decrease evy8 256x192 BGRA",
                                  bgra192, W, H192, 1,
                                  DUST_GPU_BRIGHTNESS_DECREASE, 8u);
    failed |= run_brightness_case(gpu, "increase evy16 256x384 RGBA",
                                  rgba384, W, H384, 0,
                                  DUST_GPU_BRIGHTNESS_INCREASE, 16u);
    failed |= run_brightness_case(gpu, "decrease evy16 256x384 RGBA",
                                  rgba384, W, H384, 0,
                                  DUST_GPU_BRIGHTNESS_DECREASE, 16u);
    failed |= run_brightness_case(gpu, "increase evy5 256x384 BGRA",
                                  bgra384, W, H384, 1,
                                  DUST_GPU_BRIGHTNESS_INCREASE, 5u);
    failed |= run_brightness_case(gpu, "decrease evy13 256x384 BGRA",
                                  bgra384, W, H384, 1,
                                  DUST_GPU_BRIGHTNESS_DECREASE, 13u);

    // Explicit black/white/saturated colors and varied alpha preservation.
    {
        const uint8_t colors[][4] = {
            { 0, 0, 0, 0 }, { 255, 255, 255, 1 },
            { 255, 0, 0, 127 }, { 0, 255, 0, 128 },
            { 0, 0, 255, 254 }, { 31, 63, 127, 255 },
            { 128, 128, 128, 64 }, { 17, 200, 99, 200 },
        };
        const size_t n = sizeof(colors) / sizeof(colors[0]);
        uint8_t colors_bgra[sizeof(colors)];
        rgba_to_bgra(&colors[0][0], colors_bgra, n);
        failed |= run_brightness_case(gpu, "saturated increase evy8 8x1 RGBA",
                                      &colors[0][0], (uint32_t)n, 1u, 0,
                                      DUST_GPU_BRIGHTNESS_INCREASE, 8u);
        failed |= run_brightness_case(gpu, "saturated decrease evy8 8x1 RGBA",
                                      &colors[0][0], (uint32_t)n, 1u, 0,
                                      DUST_GPU_BRIGHTNESS_DECREASE, 8u);
        failed |= run_brightness_case(gpu, "saturated increase evy16 8x1 BGRA",
                                      colors_bgra, (uint32_t)n, 1u, 1,
                                      DUST_GPU_BRIGHTNESS_INCREASE, 16u);
        failed |= run_brightness_case(gpu, "saturated decrease evy16 8x1 BGRA",
                                      colors_bgra, (uint32_t)n, 1u, 1,
                                      DUST_GPU_BRIGHTNESS_DECREASE, 16u);
    }

    // In-place application (src == dst) matches out-of-place.
    {
        size_t bytes = (size_t)W * H192 * 4u;
        uint8_t *inplace = malloc(bytes);
        uint8_t *exp = malloc(bytes);
        if (!inplace || !exp) {
            free(inplace);
            free(exp);
            fprintf(stderr, "FAIL: brightness in-place test OOM\n");
            failed = 1;
        } else {
            memcpy(inplace, rgba192, bytes);
            memcpy(exp, rgba192, bytes);
            cpu_apply_brightness_buffer(exp, (size_t)W * H192,
                                        DUST_GPU_BRIGHTNESS_INCREASE, 8u);
            dust_gpu_brightness b = {
                .mode = DUST_GPU_BRIGHTNESS_INCREASE, .evy = 8u,
            };
            if (dust_gpu_apply_brightness(
                    gpu, inplace, bytes, W, H192, DUST_GPU_PIXEL_RGBA8,
                    &b, inplace, bytes) != 0) {
                failed |= fail("brightness in-place RGBA", gpu);
            } else {
                failed |= compare_exact("brightness in-place RGBA",
                                        inplace, exp, W, H192, gpu);
            }
            free(inplace);
            free(exp);
        }
    }

    // Invalid inputs.
    {
        uint8_t buf[16u * 4u];
        memset(buf, 0x55, sizeof(buf));
        uint8_t out[16u * 4u];
        dust_gpu_brightness good = {
            .mode = DUST_GPU_BRIGHTNESS_INCREASE, .evy = 8u,
        };
        dust_gpu_brightness bad_mode = {
            .mode = 3u, .evy = 8u,
        };
        dust_gpu_brightness bad_evy = {
            .mode = DUST_GPU_BRIGHTNESS_INCREASE, .evy = 17u,
        };
        int rejected_all = 1;
#define EXPECT_BRIGHT_REJECT(expr, desc) do { \
        if ((expr) == 0) { \
            fprintf(stderr, "FAIL: brightness accepted %s\n", desc); \
            rejected_all = 0; \
        } \
    } while (0)
        EXPECT_BRIGHT_REJECT(dust_gpu_apply_brightness(
            0, buf, sizeof(buf), 4u, 4u, DUST_GPU_PIXEL_RGBA8,
            &good, out, sizeof(out)), "null gpu");
        EXPECT_BRIGHT_REJECT(dust_gpu_apply_brightness(
            gpu, NULL, sizeof(buf), 4u, 4u, DUST_GPU_PIXEL_RGBA8,
            &good, out, sizeof(out)), "null src");
        EXPECT_BRIGHT_REJECT(dust_gpu_apply_brightness(
            gpu, buf, sizeof(buf), 4u, 4u, DUST_GPU_PIXEL_RGBA8,
            &good, NULL, sizeof(out)), "null dst");
        EXPECT_BRIGHT_REJECT(dust_gpu_apply_brightness(
            gpu, buf, sizeof(buf), 4u, 4u, DUST_GPU_PIXEL_RGBA8,
            NULL, out, sizeof(out)), "null descriptor");
        EXPECT_BRIGHT_REJECT(dust_gpu_apply_brightness(
            gpu, buf, sizeof(buf), 0u, 4u, DUST_GPU_PIXEL_RGBA8,
            &good, out, sizeof(out)), "zero width");
        EXPECT_BRIGHT_REJECT(dust_gpu_apply_brightness(
            gpu, buf, sizeof(buf), 4u, 0u, DUST_GPU_PIXEL_RGBA8,
            &good, out, sizeof(out)), "zero height");
        EXPECT_BRIGHT_REJECT(dust_gpu_apply_brightness(
            gpu, buf, sizeof(buf), 4u, 4u, (dust_gpu_pixel_format)2,
            &good, out, sizeof(out)), "bad format");
        EXPECT_BRIGHT_REJECT(dust_gpu_apply_brightness(
            gpu, buf, sizeof(buf), 4u, 4u, DUST_GPU_PIXEL_RGBA8,
            &good, out, sizeof(out) - 4u), "short dst");
        EXPECT_BRIGHT_REJECT(dust_gpu_apply_brightness(
            gpu, buf, sizeof(buf) - 4u, 4u, 4u, DUST_GPU_PIXEL_RGBA8,
            &good, out, sizeof(out)), "short src");
        EXPECT_BRIGHT_REJECT(dust_gpu_apply_brightness(
            gpu, buf, sizeof(buf), 4u, 4u, DUST_GPU_PIXEL_RGBA8,
            &bad_mode, out, sizeof(out)), "mode 3");
        EXPECT_BRIGHT_REJECT(dust_gpu_apply_brightness(
            gpu, buf, sizeof(buf), 4u, 4u, DUST_GPU_PIXEL_RGBA8,
            &bad_evy, out, sizeof(out)), "evy 17");
        EXPECT_BRIGHT_REJECT(dust_gpu_apply_brightness(
            gpu, buf, sizeof(buf), 4u, 4u, DUST_GPU_PIXEL_RGBA8,
            &bad_evy, out, sizeof(out) - 4u), "evy 17 short dst");
#undef EXPECT_BRIGHT_REJECT
        if (!rejected_all) failed = 1;
        else printf("PASS brightness: invalid input rejections\n");
    }
done:
    free(rgba192);
    free(bgra192);
    free(rgba384);
    free(bgra384);
    return failed;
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

    if (test_present(gpu)) {
        dust_gpu_destroy(gpu);
        return 1;
    }
    if (test_tiles(gpu)) {
        dust_gpu_destroy(gpu);
        return 1;
    }
    if (test_bg_tilemap(gpu)) {
        dust_gpu_destroy(gpu);
        return 1;
    }
    if (test_bg_affine(gpu)) {
        dust_gpu_destroy(gpu);
        return 1;
    }
    if (test_render_3d(gpu)) {
        dust_gpu_destroy(gpu);
        return 1;
    }
    if (test_render_3d_paletted(gpu)) {
        dust_gpu_destroy(gpu);
        return 1;
    }
    if (test_render_3d_cull(gpu)) {
        dust_gpu_destroy(gpu);
        return 1;
    }
    if (test_render_3d_fog(gpu)) {
        dust_gpu_destroy(gpu);
        return 1;
    }
    if (test_render_3d_edge(gpu)) {
        dust_gpu_destroy(gpu);
        return 1;
    }
    if (test_objs(gpu)) {
        dust_gpu_destroy(gpu);
        return 1;
    }
    if (test_objs_affine(gpu)) {
        dust_gpu_destroy(gpu);
        return 1;
    }
    if (test_obj_priority_semi(gpu)) {
        dust_gpu_destroy(gpu);
        return 1;
    }
    if (test_brightness(gpu)) {
        dust_gpu_destroy(gpu);
        return 1;
    }
    if (test_scenes(gpu)) {
        dust_gpu_destroy(gpu);
        return 1;
    }
    if (test_scene_obj_priority_semi(gpu)) {
        dust_gpu_destroy(gpu);
        return 1;
    }
    if (test_scene_blend(gpu)) {
        dust_gpu_destroy(gpu);
        return 1;
    }
    if (test_mosaic(gpu)) {
        dust_gpu_destroy(gpu);
        return 1;
    }

    dust_gpu_destroy(gpu);
    printf("dust_gpu C test OK: fullscreen RGBA8/BGRA8, 256x384 presentation "
           "(1x/2x, rotation 90/180/270, letterbox), alpha-blended tile scene, "
           "DS tilemap background pixel-diff gate (4bpp/8bpp, banks, flips, "
           "scroll/wrap, backdrop), DS affine BG tilemap pixel-diff gate "
           "(identity/scroll, 2x/0.5x scale, 90/180/270 rotation, arbitrary "
           "fixed-point angle, fractional ref, wrap/clamp, 4bpp/8bpp, banks/"
           "flips, transparency/backdrop, RGBA8/BGRA8), 3D triangle pipeline pixel-diff gate "
           "(solid quad/triangle, nearest texture, depth test both orders, "
           "alpha blend, perspective trapezoid, RGBA8/BGRA8), 3D paletted texture "
           "pixel-diff gate (4bpp/8bpp, palette banks, nibble order, hflip/negative "
           "UV, wrap/clamp, index0 transparency, vertex color modulation, blend, "
           "depth both orders, perspective, 256x192/256x384, RGBA8/BGRA8), 3D face-culling "
           "pixel-diff gate (none/back/front, clip-CCW/CW winding, solid/textured/"
           "paletted, depth/blend, 256x192/256x384, RGBA8/BGRA8, scene ex4, "
           "invalid enums), 3D linear fog "
           "pixel-diff gate (solid/textured/paletted, BGR555 colors, alpha/depth range "
           "clamping, depth+blend, interpolated depth, 256x192/256x384, RGBA8/BGRA8, "
           "invalid inputs), 3D edge marking pixel-diff gate (single triangle/"
           "quad silhouettes, overlapping triangles/quads with different IDs, "
           "same-ID seams, depth threshold, alpha/coverage blending, textured/"
           "paletted paths, blend, 256x192/256x384, RGBA8/BGRA8, invalid inputs), "
           "and DS OBJ sprite "
           "pixel-diff gate (8x8..64x64, 4bpp/8bpp, banks, flips, transparency, "
           "overlap order, edge clipping/offscreen skip, BG+OBJ composite with "
           "backdrop), DS affine OBJ sprite pixel-diff gate (identity/translation, "
           "2x/0.5x scale, double-size, 90/180/270 rotation, 30deg arbitrary matrix, "
           "hflip/vflip+matrix, clip box, edge clipping/offscreen skip, overlap "
           "order, 4bpp/8bpp banks, transparency/backdrop, 256x192/256x384, "
           "RGBA8/BGRA8, BG+affine OBJ composite, invalid inputs), DS OBJ "
           "priority/semi-transparent pixel-diff gate (behind/above BG, "
           "checkerboard BG transparency, semi over backdrop/BG/sprites, "
           "affine combos, 4/8bpp, 256x192/256x384, RGBA8/BGRA8, invalid "
           "priority/semi fields), and "
           "multi-layer scene compositor pixel-diff gate "
           "(BG/3D/OBJ layer orders BG_3D_OBJ / 3D_BG_OBJ / BG_OBJ_3D, "
           "tilemap+affine BG, opaque/blended/textured/paletted 3D, "
           "scene 3D fog and edge marking incl. fog+edge, BG+3D, 3D+OBJ, "
           "full scene, affine OBJ layer across layer orders/rotations/angles, "
           "4bpp/8bpp banks, transparency/backdrop, 256x192/256x384, RGBA8/BGRA8, "
           "priority/semi OBJ in all layer orders/affine BG/FFI, "
           "fog/edge/fog+edge combos, extended FFI, invalid inputs), and DS "
           "master brightness post-process pixel-diff gate (none/EVY 0/1/8/16 "
           "increase/decrease, black/white/saturated colors, alpha "
           "preservation, in-place, 256x192/256x384, RGBA8/BGRA8, scene "
           "compositing + brightness, invalid inputs), and DS EVA/EVB scene "
           "layer blend pixel-diff gate (0/16, 8/8, 6/10, 16/0, 0/16, 0/0, "
           "16/16 clamp, BG over backdrop, OBJ over BG/3D/backdrop, 4/8bpp, "
           "affine BG/OBJ, transparent index0, semi force-alpha, 256x192/"
           "256x384, RGBA8/BGRA8, ex2 FFI, invalid EVA/EVB/flags), and "
           "DS-style 2D mosaic pixel-diff gate (BG tilemap/affine and "
           "OBJ/affine OBJ 2/4/8 block sizes, disabled 0/1, offscreen/clip, "
           "4/8bpp, 256x192/256x384, RGBA8/BGRA8, combined priority/semi/blend, "
           "ex3 FFI, invalid >16 sizes) verified\n");
    return 0;
}
