#include "dust_gpu.h"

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

    dust_gpu_destroy(gpu);
    printf("dust_gpu C test OK: fullscreen RGBA8/BGRA8, 256x384 presentation "
           "(1x/2x, rotation 90/180/270, letterbox) and alpha-blended tile scene verified\n");
    return 0;
}
