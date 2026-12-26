#include <assert.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "dust_core.h"

static void put_le32(uint8_t *p, uint32_t v) {
    p[0] = (uint8_t)(v & 0xFFu);
    p[1] = (uint8_t)((v >> 8) & 0xFFu);
    p[2] = (uint8_t)((v >> 16) & 0xFFu);
    p[3] = (uint8_t)((v >> 24) & 0xFFu);
}

static void put_le16(uint8_t *p, uint16_t v) {
    p[0] = (uint8_t)(v & 0xFFu);
    p[1] = (uint8_t)((v >> 8) & 0xFFu);
}

static void test_console(uint32_t kind, const uint8_t *rom, size_t rom_len, size_t fb_pixels, uint64_t mem_addr, const char *label) {
    uint64_t h = dust_core_create(kind, rom, rom_len);
    assert(h != 0);

    uint32_t layout[5] = {0};
    assert(dust_core_screen_layout(h, layout, 5) == 0);
    assert(layout[0] > 0 && layout[1] > 0);

    assert(dust_core_set_input(h, 1u, 100, -100, 0, 0, 0, 0, 0) == 0);

    uint32_t *fb = (uint32_t *)calloc(fb_pixels, sizeof(uint32_t));
    int16_t aud[1024];
    memset(aud, 0, sizeof(aud));
    assert(fb != NULL);
    int32_t rc = dust_core_run_frame(h, fb, fb_pixels, aud, 1024);
    assert(rc >= 0);

    uint8_t pattern[4] = {0xDE, 0xAD, 0xBE, 0xEF};
    uint8_t readback[4] = {0};
    assert(dust_core_write_memory(h, mem_addr, pattern, 4) == 0);
    assert(dust_core_read_memory(h, mem_addr, readback, 4) == 0);
    assert(memcmp(pattern, readback, 4) == 0);

    uint64_t need = 0;
    int32_t sr = dust_core_save_state(h, NULL, 0, &need, 1);
    assert(sr == -2 && need > 0);
    uint8_t *save_buf = (uint8_t *)malloc((size_t)need);
    assert(save_buf != NULL);
    assert(dust_core_save_state(h, save_buf, (size_t)need, &need, 1) == 0);
    assert(dust_core_load_state(h, save_buf, (size_t)need) == 0);
    free(save_buf);

    uint64_t gpu_cmds = dust_core_gpu_cmd_count(h);
    uint64_t gpu_need = 0;
    (void)dust_core_read_gpu_cmds(h, NULL, 0, &gpu_need, 1);
    if (gpu_need > 0) {
        uint8_t *gbuf = (uint8_t *)malloc((size_t)gpu_need);
        assert(gbuf != NULL);
        assert(dust_core_read_gpu_cmds(h, gbuf, (size_t)gpu_need, &gpu_need, 1) == 0);
        assert(memcmp(gbuf, "DGPU", 4) == 0);
        free(gbuf);
    }

    assert(dust_core_reset(h) == 0);
    assert(dust_core_destroy(h) == 0);
    free(fb);
    printf("CABI OK %s: layout=%ux%u cmds=%llu\n", label, layout[0], layout[1], (unsigned long long)gpu_cmds);
}

int main(void) {
    assert(dust_core_abi_version() == 1u);

    // 1. Minimal NDS ROM
    uint8_t nds[0x20000];
    memset(nds, 0, sizeof(nds));
    memcpy(nds, "DUSTTEST", 8);
    put_le32(nds + 0x20, 0x200);
    put_le32(nds + 0x24, 0x02000000);
    put_le32(nds + 0x28, 0x02000000);
    put_le32(nds + 0x2C, 4);
    put_le32(nds + 0x30, 0x280);
    put_le32(nds + 0x34, 0x02380000);
    put_le32(nds + 0x38, 0x02380000);
    put_le32(nds + 0x3C, 4);
    put_le32(nds + 0x200, 0xEAFFFFFEu);
    put_le32(nds + 0x280, 0xEAFFFFFEu);
    test_console(0, nds, sizeof(nds), 256u * 384u, 0x02001000u, "ds");

    // 2. Minimal 3DSX ROM (SVC 0x0A SleepThread + branch loop)
    uint8_t ctr[0x1044];
    memset(ctr, 0, sizeof(ctr));
    memcpy(ctr, "3DSX", 4);
    put_le16(ctr + 4, 0x20);
    put_le16(ctr + 6, 0x0C);
    put_le32(ctr + 0x10, 0x1000);
    put_le32(ctr + 0x44, 0xEF00000Au);
    put_le32(ctr + 0x48, 0xEAFFFFFDu);
    test_console(1, ctr, sizeof(ctr), 400u * 240u + 320u * 240u, 0x0FFF8000u, "3ds");

    // 3. Minimal NRO ROM (NOP + SVC 0x0A + B .)
    uint8_t nx[0x1080];
    memset(nx, 0, sizeof(nx));
    memcpy(nx + 0x10, "NRO0", 4);
    put_le32(nx + 0x18, 0x1080);
    put_le32(nx + 0x20, 0x80);
    put_le32(nx + 0x24, 0x1000);
    put_le32(nx + 0x80, 0xD503201Fu);
    put_le32(nx + 0x84, 0xD4000141u);
    put_le32(nx + 0x88, 0x17FFFFFFu);
    test_console(2, nx, sizeof(nx), 1280u * 720u, 0x0EFFF000u, "switch");

    printf("ALL CABI TESTS PASSED\n");
    return 0;
}
