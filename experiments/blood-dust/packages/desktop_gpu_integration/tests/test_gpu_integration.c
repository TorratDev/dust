#include "dust_core.h"
#include "dust_gpu.h"
#include "dust_gpu_host.h"

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#if defined(__BYTE_ORDER__) && defined(__ORDER_LITTLE_ENDIAN__) && \
    __BYTE_ORDER__ != __ORDER_LITTLE_ENDIAN__
#error "test_gpu_integration assumes a little-endian host (C ABI fb byte layout)"
#endif

static int test_little_endian(void) {
    const uint16_t one = 1u;
    return *(const uint8_t *)&one == 1u;
}

#define DS_W 256u
#define DS_H 384u
#define FB_PIXELS ((size_t)DS_W * (size_t)DS_H)
#define FB_BYTES (FB_PIXELS * 4u)
#define FRAMES 30u

#define FNV_OFFSET 0xcbf29ce484222325ull
#define FNV_PRIME 0x100000001b3ull

typedef struct {
    const char *file;
    uint64_t fb_hash;
} RomCase;

static const RomCase ROM_CASES[] = {
    { "homebrew_ds.nds", 0xd441745aa1af2325ull },
    { "homebrew_ds_bg4.nds", 0x85b79a202ddf56aaull },
    { "homebrew_ds_obj.nds", 0x9a024109e3df4494ull },
    { "homebrew_ds_affine.nds", 0x4bb1203367c3b2b8ull },
    { "homebrew_ds_3d.nds", 0xbc52c854787b4034ull },
};

static uint64_t fnv1a_bytes(uint64_t h, const uint8_t *data, size_t len) {
    for (size_t i = 0; i < len; i++) {
        h ^= data[i];
        h *= FNV_PRIME;
    }
    return h;
}

// Matches dust_common.fnv1a_u32: hash each packed u32 as little-endian bytes.
static uint64_t fnv1a_fb_u32_le(const uint32_t *pixels, size_t count) {
    uint64_t h = FNV_OFFSET;
    for (size_t i = 0; i < count; i++) {
        uint32_t px = pixels[i];
        uint8_t b[4] = {
            (uint8_t)(px & 0xFFu),
            (uint8_t)((px >> 8) & 0xFFu),
            (uint8_t)((px >> 16) & 0xFFu),
            (uint8_t)((px >> 24) & 0xFFu),
        };
        h = fnv1a_bytes(h, b, 4u);
    }
    return h;
}

static uint8_t *read_file(const char *path, size_t *out_len) {
    FILE *f = fopen(path, "rb");
    if (!f) {
        fprintf(stderr, "FAIL: cannot open ROM %s\n", path);
        return NULL;
    }
    if (fseek(f, 0, SEEK_END) != 0) {
        fprintf(stderr, "FAIL: cannot seek ROM %s\n", path);
        fclose(f);
        return NULL;
    }
    long n = ftell(f);
    if (n <= 0) {
        fprintf(stderr, "FAIL: empty or unseekable ROM %s\n", path);
        fclose(f);
        return NULL;
    }
    if (fseek(f, 0, SEEK_SET) != 0) {
        fprintf(stderr, "FAIL: cannot rewind ROM %s\n", path);
        fclose(f);
        return NULL;
    }
    uint8_t *buf = (uint8_t *)malloc((size_t)n);
    if (!buf) {
        fprintf(stderr, "FAIL: out of memory reading ROM %s\n", path);
        fclose(f);
        return NULL;
    }
    if (fread(buf, 1u, (size_t)n, f) != (size_t)n) {
        fprintf(stderr, "FAIL: short read on ROM %s\n", path);
        free(buf);
        fclose(f);
        return NULL;
    }
    fclose(f);
    *out_len = (size_t)n;
    return buf;
}

static void fb_to_rgba_le(const uint32_t *pixels, uint8_t *out, size_t count) {
    for (size_t i = 0; i < count; i++) {
        uint32_t px = pixels[i];
        out[i * 4u + 0u] = (uint8_t)(px & 0xFFu);
        out[i * 4u + 1u] = (uint8_t)((px >> 8) & 0xFFu);
        out[i * 4u + 2u] = (uint8_t)((px >> 16) & 0xFFu);
        out[i * 4u + 3u] = (uint8_t)((px >> 24) & 0xFFu);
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

static int run_present_case(
    dust_gpu_handle gpu, const uint8_t *src_rgba, const char *rom_name,
    uint32_t rot, uint32_t scale, uint32_t dst_w, uint32_t dst_h,
    int src_bgra, int dst_bgra, int *cases_run
) {
    const size_t src_pixels = FB_PIXELS;
    const size_t dst_pixels = (size_t)dst_w * (size_t)dst_h;
    uint8_t *src_buf = (uint8_t *)malloc(FB_BYTES);
    uint8_t *dst_buf = (uint8_t *)malloc(dst_pixels * 4u);
    uint8_t *exp_buf = (uint8_t *)malloc(dst_pixels * 4u);
    if (!src_buf || !dst_buf || !exp_buf) {
        fprintf(stderr, "FAIL: %s out of memory for present case\n", rom_name);
        free(src_buf);
        free(dst_buf);
        free(exp_buf);
        return 1;
    }
    if (src_bgra) {
        rgba_to_bgra(src_rgba, src_buf, src_pixels);
    } else {
        memcpy(src_buf, src_rgba, FB_BYTES);
    }
    expected_present(exp_buf, src_rgba, DS_W, DS_H, rot, scale, dst_w, dst_h, dst_bgra);

    int rc = dust_gpu_present_framebuffer(
        gpu, src_buf, FB_BYTES, DS_W, DS_H,
        src_bgra ? DUST_GPU_PIXEL_BGRA8 : DUST_GPU_PIXEL_RGBA8,
        rot, scale,
        dst_buf, dst_pixels * 4u, dst_w, dst_h,
        dst_bgra ? DUST_GPU_PIXEL_BGRA8 : DUST_GPU_PIXEL_RGBA8);
    int failed = 0;
    if (rc != 0) {
        fprintf(stderr, "FAIL: %s present rot=%u scale=%u %ux%u src=%s dst=%s rc=%d (%s)\n",
                rom_name, rot, scale, dst_w, dst_h,
                src_bgra ? "BGRA8" : "RGBA8", dst_bgra ? "BGRA8" : "RGBA8",
                rc, dust_gpu_last_error(gpu));
        failed = 1;
    } else if (memcmp(dst_buf, exp_buf, dst_pixels * 4u) != 0) {
        for (size_t i = 0; i < dst_pixels; i++) {
            const uint8_t *got = dst_buf + i * 4u;
            const uint8_t *want = exp_buf + i * 4u;
            if (memcmp(got, want, 4u) != 0) {
                uint32_t x = (uint32_t)(i % dst_w);
                uint32_t y = (uint32_t)(i / dst_w);
                fprintf(stderr,
                        "FAIL: %s present rot=%u scale=%u %ux%u %s->%s pixel (%u,%u) "
                        "got %02x%02x%02x%02x want %02x%02x%02x%02x\n",
                        rom_name, rot, scale, dst_w, dst_h,
                        src_bgra ? "BGRA8" : "RGBA8", dst_bgra ? "BGRA8" : "RGBA8",
                        x, y, got[0], got[1], got[2], got[3],
                        want[0], want[1], want[2], want[3]);
                break;
            }
        }
        failed = 1;
    }
    free(src_buf);
    free(dst_buf);
    free(exp_buf);
    if (!failed) (*cases_run)++;
    return failed;
}

static int check_present_hash_1x(
    dust_gpu_handle gpu, const uint8_t *src_rgba, const char *rom_name,
    uint64_t expected_hash, uint64_t *out_hash
) {
    uint8_t *dst_buf = (uint8_t *)malloc(FB_BYTES);
    if (!dst_buf) {
        fprintf(stderr, "FAIL: %s out of memory for hash check\n", rom_name);
        return 1;
    }
    int rc = dust_gpu_present_framebuffer(
        gpu, src_rgba, FB_BYTES, DS_W, DS_H, DUST_GPU_PIXEL_RGBA8,
        DUST_GPU_ROTATION_0, 1u,
        dst_buf, FB_BYTES, DS_W, DS_H, DUST_GPU_PIXEL_RGBA8);
    int failed = 0;
    if (rc != 0) {
        fprintf(stderr, "FAIL: %s 1x hash present rc=%d (%s)\n",
                rom_name, rc, dust_gpu_last_error(gpu));
        failed = 1;
    } else {
        if (memcmp(dst_buf, src_rgba, FB_BYTES) != 0) {
            fprintf(stderr, "FAIL: %s 1x rot0 output bytes differ from source\n", rom_name);
            failed = 1;
        }
        uint64_t hash = fnv1a_bytes(FNV_OFFSET, dst_buf, FB_BYTES);
        if (hash != expected_hash) {
            fprintf(stderr, "FAIL: %s 1x rot0 output hash 0x%016llx != expected 0x%016llx\n",
                    rom_name, (unsigned long long)hash,
                    (unsigned long long)expected_hash);
            failed = 1;
        }
        *out_hash = hash;
    }
    free(dst_buf);
    return failed;
}

static int run_host_present_case(
    dust_gpu_handle host, const uint32_t *fb, const uint8_t *src_rgba,
    const char *rom_name, const char *label, uint32_t rot, uint32_t scale,
    uint32_t dst_w, uint32_t dst_h, int *checks_run
) {
    const size_t dst_pixels = (size_t)dst_w * (size_t)dst_h;
    uint8_t *dst_buf = (uint8_t *)malloc(dst_pixels * 4u);
    uint8_t *exp_buf = (uint8_t *)malloc(dst_pixels * 4u);
    if (!dst_buf || !exp_buf) {
        fprintf(stderr, "FAIL: %s out of memory for host shim %s\n", rom_name, label);
        free(dst_buf);
        free(exp_buf);
        return 1;
    }
    expected_present(exp_buf, src_rgba, DS_W, DS_H, rot, scale, dst_w, dst_h, 0);
    int rc = dust_gpu_host_present_rgba_u32(
        host, fb, DS_W, DS_H, rot, scale,
        dst_buf, dst_pixels * 4u, dst_w, dst_h);
    int failed = 0;
    if (rc != 0) {
        fprintf(stderr, "FAIL: %s host shim %s rc=%d (%s)\n",
                rom_name, label, rc, dust_gpu_host_last_error(host));
        failed = 1;
    } else if (memcmp(dst_buf, exp_buf, dst_pixels * 4u) != 0) {
        fprintf(stderr, "FAIL: %s host shim %s output differs from reference\n",
                rom_name, label);
        failed = 1;
    }
    free(dst_buf);
    free(exp_buf);
    if (!failed) (*checks_run)++;
    return failed;
}

static int check_host_shim(
    dust_gpu_handle host, const uint32_t *fb, const uint8_t *src_rgba,
    const char *rom_name, uint64_t expected_hash, int *checks_run
) {
    uint8_t *dst_buf = (uint8_t *)malloc(FB_BYTES);
    if (!dst_buf) {
        fprintf(stderr, "FAIL: %s out of memory for host shim checks\n", rom_name);
        return 1;
    }
    int failed = 0;

    int rc = dust_gpu_host_present_rgba_u32(
        host, fb, DS_W, DS_H, DUST_GPU_ROTATION_0, 1u,
        dst_buf, FB_BYTES, DS_W, DS_H);
    if (rc != 0) {
        fprintf(stderr, "FAIL: %s host shim 1x rot0 rc=%d (%s)\n",
                rom_name, rc, dust_gpu_host_last_error(host));
        failed = 1;
    } else {
        if (memcmp(dst_buf, src_rgba, FB_BYTES) != 0) {
            fprintf(stderr, "FAIL: %s host shim 1x rot0 bytes differ\n", rom_name);
            failed = 1;
        }
        uint64_t hash = fnv1a_bytes(FNV_OFFSET, dst_buf, FB_BYTES);
        if (hash != expected_hash) {
            fprintf(stderr,
                    "FAIL: %s host shim 1x rot0 hash 0x%016llx != expected 0x%016llx\n",
                    rom_name, (unsigned long long)hash,
                    (unsigned long long)expected_hash);
            failed = 1;
        }
        if (!failed) (*checks_run)++;
    }
    free(dst_buf);

    failed |= run_host_present_case(host, fb, src_rgba, rom_name, "rot90 1x",
        DUST_GPU_ROTATION_90, 1u, DS_H, DS_W, checks_run);
    failed |= run_host_present_case(host, fb, src_rgba, rom_name, "rot180 1x",
        DUST_GPU_ROTATION_180, 1u, DS_W, DS_H, checks_run);
    failed |= run_host_present_case(host, fb, src_rgba, rom_name, "rot270 1x",
        DUST_GPU_ROTATION_270, 1u, DS_H, DS_W, checks_run);
    failed |= run_host_present_case(host, fb, src_rgba, rom_name, "2x scale",
        DUST_GPU_ROTATION_0, 2u, DS_W * 2u, DS_H * 2u, checks_run);
    failed |= run_host_present_case(host, fb, src_rgba, rom_name,
        "rot270 2x letterbox odd margins",
        DUST_GPU_ROTATION_270, 2u, 801u, 801u, checks_run);
    return failed;
}

static int check_host_rejections(dust_gpu_handle host, int *checks_run) {
    uint32_t src[16];
    uint8_t dst[16u * 16u * 4u];
    memset(src, 0, sizeof(src));
    memset(dst, 0, sizeof(dst));
    int failed = 0;
    struct {
        const char *name;
        dust_gpu_handle gpu;
        const uint32_t *src;
        uint32_t sw;
        uint32_t sh;
        uint32_t rot;
        uint32_t scale;
        uint8_t *dst;
        size_t cap;
        uint32_t dw;
        uint32_t dh;
        int want_rc;
        const char *want_error;
    } cases[] = {
        { "invalid handle", 0u, src, 4u, 4u, 0u, 1u, dst, sizeof(dst), 4u, 4u,
          -1, "invalid GPU handle" },
        { "null source", host, NULL, 4u, 4u, 0u, 1u, dst, sizeof(dst), 4u, 4u,
          -2, "null source buffer" },
        { "null destination", host, src, 4u, 4u, 0u, 1u, NULL, sizeof(dst), 4u, 4u,
          -2, "null destination buffer" },
        { "short destination", host, src, 4u, 4u, 0u, 1u, dst, 4u * 4u * 4u - 1u, 4u, 4u,
          -5, "destination buffer too small" },
        { "zero source width", host, src, 0u, 4u, 0u, 1u, dst, sizeof(dst), 4u, 4u,
          -3, "zero source dimension" },
        { "zero source height", host, src, 4u, 0u, 0u, 1u, dst, sizeof(dst), 4u, 4u,
          -3, "zero source dimension" },
        { "zero destination width", host, src, 4u, 4u, 0u, 1u, dst, sizeof(dst), 0u, 4u,
          -3, "zero destination dimension" },
        { "zero destination height", host, src, 4u, 4u, 0u, 1u, dst, sizeof(dst), 4u, 0u,
          -3, "zero destination dimension" },
        { "overflow source dims", host, src, 0x80000000u, 0x80000000u, 0u, 1u,
          dst, sizeof(dst), 4u, 4u, -3, "source dimensions too large" },
        { "oversized source dims", host, src, DUST_GPU_MAX_IMAGE_DIM + 1u, 4u, 0u, 1u,
          dst, sizeof(dst), 4u, 4u, -3, "source dimensions too large" },
        { "source image too large", host, src, DUST_GPU_MAX_IMAGE_DIM,
          DUST_GPU_MAX_IMAGE_DIM, 0u, 1u, dst, sizeof(dst), 4u, 4u,
          -3, "source image too large" },
        { "overflow destination dims", host, src, 4u, 4u, 0u, 1u, dst, sizeof(dst),
          0x80000000u, 0x80000000u, -3, "destination dimensions too large" },
        { "oversized destination dims", host, src, 4u, 4u, 0u, 1u, dst, sizeof(dst),
          DUST_GPU_MAX_IMAGE_DIM + 1u, 4u, -3, "destination dimensions too large" },
        { "destination image too large", host, src, 4u, 4u, 0u, 1u, dst, sizeof(dst),
          DUST_GPU_MAX_IMAGE_DIM, DUST_GPU_MAX_IMAGE_DIM,
          -3, "destination image too large" },
        { "invalid rotation", host, src, 4u, 4u, 4u, 1u, dst, sizeof(dst), 4u, 4u,
          -6, "invalid rotation or scale" },
        { "zero scale", host, src, 4u, 4u, 0u, 0u, dst, sizeof(dst), 4u, 4u,
          -6, "invalid rotation or scale" },
        { "does not fit", host, src, 4u, 4u, 0u, 2u, dst, sizeof(dst), 4u, 4u,
          -6, "scaled framebuffer does not fit destination target" },
        { "scale overflow", host, src, 4u, 4u, 0u, 0xFFFFFFFFu,
          dst, sizeof(dst), 16u, 16u, -6,
          "scaled framebuffer does not fit destination target" },
        { "rotated does not fit", host, src, 4u, 8u, DUST_GPU_ROTATION_90, 1u,
          dst, sizeof(dst), 4u, 8u, -6,
          "scaled framebuffer does not fit destination target" },
    };
    const int count = (int)(sizeof(cases) / sizeof(cases[0]));
    for (int i = 0; i < count; i++) {
        int rc = dust_gpu_host_present_rgba_u32(
            cases[i].gpu, cases[i].src, cases[i].sw, cases[i].sh,
            cases[i].rot, cases[i].scale, cases[i].dst, cases[i].cap,
            cases[i].dw, cases[i].dh);
        const char *err = dust_gpu_host_last_error(cases[i].gpu);
        if (rc != cases[i].want_rc || !err ||
            strcmp(err, cases[i].want_error) != 0) {
            fprintf(stderr,
                    "FAIL: host shim %s rc=%d (want %d) error='%s' (want '%s')\n",
                    cases[i].name, rc, cases[i].want_rc,
                    err ? err : "<null>", cases[i].want_error);
            failed = 1;
        } else {
            (*checks_run)++;
        }
    }
    if (!dust_gpu_host_last_error(0) || !dust_gpu_host_last_error(host)) {
        fprintf(stderr, "FAIL: host shim last_error returned NULL\n");
        failed = 1;
    }
    return failed;
}

static int run_rom_gpu_cases(
    dust_gpu_handle gpu, const char *rom_name, const uint8_t *src_rgba,
    int *cases_run
) {
    int failed = 0;
    for (uint32_t rot = DUST_GPU_ROTATION_0; rot <= DUST_GPU_ROTATION_270; rot++) {
        uint32_t swaps = (rot == DUST_GPU_ROTATION_90 || rot == DUST_GPU_ROTATION_270);
        uint32_t rot_w = swaps ? DS_H : DS_W;
        uint32_t rot_h = swaps ? DS_W : DS_H;
        for (uint32_t scale = 1u; scale <= 2u; scale++) {
            uint32_t base_w = rot_w * scale;
            uint32_t base_h = rot_h * scale;
            for (uint32_t src_bgra = 0u; src_bgra < 2u; src_bgra++) {
                failed |= run_present_case(
                    gpu, src_rgba, rom_name, rot, scale,
                    base_w, base_h, (int)src_bgra, 0, cases_run);
            }
            // Odd margins exercise centered letterbox floor offsets.
            failed |= run_present_case(
                gpu, src_rgba, rom_name, rot, scale,
                base_w + 33u, base_h + 47u, 0, 0, cases_run);
            // BGRA8 destination path.
            failed |= run_present_case(
                gpu, src_rgba, rom_name, rot, scale,
                base_w, base_h, 0, 1, cases_run);
        }
    }
    return failed;
}

static int test_rom(
    dust_gpu_handle gpu, dust_gpu_handle host, const char *rom_dir,
    const RomCase *rc, int *cases_run, int *host_checks_run
) {
    char path[4096];
    int n = snprintf(path, sizeof(path), "%s/%s", rom_dir, rc->file);
    if (n <= 0 || (size_t)n >= sizeof(path)) {
        fprintf(stderr, "FAIL: ROM path too long for %s\n", rc->file);
        return 1;
    }
    size_t rom_len = 0;
    uint8_t *rom = read_file(path, &rom_len);
    if (!rom) return 1;

    uint64_t handle = dust_core_create(0u, rom, rom_len);
    free(rom);
    if (handle == 0u) {
        fprintf(stderr, "FAIL: %s dust_core_create returned 0\n", rc->file);
        return 1;
    }

    uint32_t layout[5] = {0};
    int failed = 0;
    if (dust_core_screen_layout(handle, layout, 5u) != 0 ||
        layout[0] != DS_W || layout[1] != DS_H / 2u ||
        layout[2] != DS_W || layout[3] != DS_H / 2u ||
        layout[4] != 2u) {
        fprintf(stderr, "FAIL: %s unexpected DS layout %ux%u+%ux%u screens=%u\n",
                rc->file, layout[0], layout[1], layout[2], layout[3], layout[4]);
        failed = 1;
        goto done;
    }

    uint32_t *fb = (uint32_t *)calloc(FB_PIXELS, sizeof(uint32_t));
    int16_t audio[1024];
    memset(audio, 0, sizeof(audio));
    if (!fb) {
        fprintf(stderr, "FAIL: %s out of memory for framebuffer\n", rc->file);
        failed = 1;
        goto done;
    }

    static const uint32_t buttons[8] = {
        1u << 0, 1u << 1, 1u << 13, 1u << 12,
        1u << 11, 1u << 10, 1u << 8, 1u << 9,
    };
    for (uint32_t f = 0; f < FRAMES; f++) {
        if (dust_core_set_input(handle, buttons[f % 8u], 0, 0, 0, 0, 0, 0, 0) != 0) {
            fprintf(stderr, "FAIL: %s set_input failed at frame %u\n", rc->file, f);
            failed = 1;
            break;
        }
        int32_t run_rc = dust_core_run_frame(handle, fb, FB_PIXELS, audio, 1024u);
        if (run_rc < 0) {
            fprintf(stderr, "FAIL: %s run_frame failed at frame %u rc=%d\n",
                    rc->file, f, run_rc);
            failed = 1;
            break;
        }
    }
    if (failed) {
        free(fb);
        goto done;
    }

    uint64_t got_hash = fnv1a_fb_u32_le(fb, FB_PIXELS);
    if (got_hash != rc->fb_hash) {
        fprintf(stderr, "FAIL: %s C ABI fb_hash=0x%016llx expected=0x%016llx\n",
                rc->file, (unsigned long long)got_hash,
                (unsigned long long)rc->fb_hash);
        failed = 1;
        free(fb);
        goto done;
    }

    uint8_t *rgba = (uint8_t *)malloc(FB_BYTES);
    if (!rgba) {
        fprintf(stderr, "FAIL: %s out of memory for RGBA conversion\n", rc->file);
        failed = 1;
        free(fb);
        goto done;
    }
    fb_to_rgba_le(fb, rgba, FB_PIXELS);
    if (memcmp(fb, rgba, FB_BYTES) != 0) {
        fprintf(stderr, "FAIL: %s C ABI raw memory is not packed 0xAABBGGRR LE RGBA\n",
                rc->file);
        failed = 1;
        free(rgba);
        free(fb);
        goto done;
    }
    uint64_t rgba_hash = fnv1a_bytes(FNV_OFFSET, rgba, FB_BYTES);
    if (rgba_hash != got_hash) {
        fprintf(stderr, "FAIL: %s RGBA byte hash mismatch\n", rc->file);
        failed = 1;
        free(rgba);
        free(fb);
        goto done;
    }

    int rom_cases = 0;
    failed |= run_rom_gpu_cases(gpu, rc->file, rgba, &rom_cases);
    uint64_t out_hash = 0u;
    failed |= check_present_hash_1x(gpu, rgba, rc->file, rc->fb_hash, &out_hash);
    failed |= check_host_shim(host, fb, rgba, rc->file, rc->fb_hash,
                              host_checks_run);
    *cases_run += rom_cases;
    free(fb);
    free(rgba);

    if (failed) {
        fprintf(stderr, "FAIL: %s gpu integration\n", rc->file);
    } else {
        printf("PASS %s fb_hash=0x%016llx transforms=%d hash_1x=0x%016llx\n",
               rc->file, (unsigned long long)got_hash, rom_cases,
               (unsigned long long)out_hash);
    }

done:
    if (dust_core_destroy(handle) != 0) {
        fprintf(stderr, "FAIL: %s dust_core_destroy failed\n", rc->file);
        failed = 1;
    }
    return failed;
}

int main(int argc, char **argv) {
    const char *rom_dir = argc > 1 ? argv[1] : "target/roms";
    if (!test_little_endian()) {
        fprintf(stderr, "FAIL: test_gpu_integration requires a little-endian host\n");
        return 1;
    }
    if (dust_core_abi_version() != 1u) {
        fprintf(stderr, "FAIL: unexpected dust_core_abi_version=%u\n",
                dust_core_abi_version());
        return 1;
    }
    dust_gpu_handle gpu = dust_gpu_create();
    if (!gpu) {
        fprintf(stderr, "FAIL: dust_gpu_create failed (%s)\n", dust_gpu_last_error(0));
        return 1;
    }
    dust_gpu_handle host = dust_gpu_host_create();
    if (!host) {
        fprintf(stderr, "FAIL: dust_gpu_host_create failed (%s)\n",
                dust_gpu_host_last_error(0));
        dust_gpu_destroy(gpu);
        return 1;
    }

    int failed = 0;
    int passed_roms = 0;
    int total_cases = 0;
    int host_checks = 0;
    const int rom_count = (int)(sizeof(ROM_CASES) / sizeof(ROM_CASES[0]));
    for (int i = 0; i < rom_count; i++) {
        if (test_rom(gpu, host, rom_dir, &ROM_CASES[i], &total_cases,
                     &host_checks) == 0) {
            passed_roms++;
        } else {
            failed = 1;
        }
    }
    const int host_positive = host_checks;
    failed |= check_host_rejections(host, &host_checks);
    const int host_rejection = host_checks - host_positive;
    dust_gpu_host_destroy(host);
    dust_gpu_destroy(gpu);

    if (failed) {
        fprintf(stderr, "GPU integration gate FAIL: %d/%d ROMs passed, %d present cases\n",
                passed_roms, rom_count, total_cases);
        return 1;
    }
    printf("GPU host shim PASS: %d positive + %d rejection checks (%d total)\n",
           host_positive, host_rejection, host_checks);
    printf("GPU integration gate PASS: %d/%d ROMs, %d pixel-exact present cases "
           "+ %d 1x hash-preservation checks\n",
           passed_roms, rom_count, total_cases, rom_count);
    return 0;
}
