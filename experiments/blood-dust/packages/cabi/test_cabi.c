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

static void test_console(uint32_t kind, const uint8_t *rom, size_t rom_len, size_t fb_pixels, uint64_t mem_addr, uint32_t sample_rate, const char *label) {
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

    assert(dust_core_audio_sample_rate(h) == sample_rate);
    assert(dust_core_audio_channels(h) == 2);
    uint64_t audio_count = dust_core_audio_sample_count(h);
    if (audio_count > 0) {
        int16_t *abuf = (int16_t *)malloc((size_t)audio_count * sizeof(int16_t));
        assert(abuf != NULL);
        assert(dust_core_read_audio(h, abuf, (size_t)audio_count) == (int32_t)audio_count);
        size_t cmp = audio_count < 1024 ? (size_t)audio_count : 1024;
        assert(memcmp(abuf, aud, cmp * sizeof(int16_t)) == 0);
        int16_t partial[4] = {0};
        int32_t got = dust_core_read_audio(h, partial, 4);
        int32_t expected_got = audio_count < 4 ? (int32_t)audio_count : 4;
        assert(got == expected_got);
        assert(memcmp(partial, abuf, (size_t)got * sizeof(int16_t)) == 0);
        free(abuf);
    } else {
        int16_t one = 0;
        assert(dust_core_read_audio(h, &one, 1) == 0);
        assert(one == 0);
    }
    assert(dust_core_audio_sample_rate(0) == 0);
    assert(dust_core_audio_channels(0) == 0);
    assert(dust_core_audio_sample_count(0) == 0);
    int16_t inline_audio = 0;
    assert(dust_core_read_audio(0, &inline_audio, 1) == -1);

    if (kind != 0) {
        uint8_t none[1] = {0};
        assert(dust_core_backup_kind(h) == -1);
        assert(dust_core_battery_size(h) == 0);
        assert(dust_core_set_backup(h, 1) == -2);
        assert(dust_core_battery_read(h, none, 1) == -2);
        assert(dust_core_battery_write(h, none, 1) == -2);
    }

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
    printf("CABI OK %s: layout=%ux%u cmds=%llu audio=%llu\n",
           label, layout[0], layout[1], (unsigned long long)gpu_cmds,
           (unsigned long long)audio_count);
}

static void test_ds_battery(const uint8_t *rom, size_t rom_len) {
    uint64_t h = dust_core_create(0, rom, rom_len);
    assert(h != 0);

    // Unknown/homebrew game code auto-detects NONE.
    assert(dust_core_backup_kind(h) == 0);
    assert(dust_core_battery_size(h) == 0);

    uint8_t none = 0;
    uint8_t dummy[1] = {0};
    assert(dust_core_battery_read(h, &none, 0) == 0);
    assert(dust_core_battery_write(h, dummy, 0) == 0);
    assert(dust_core_battery_write(h, dummy, 1) == -2);
    assert(dust_core_battery_read(h, &none, 1) == 0);

    // Configure EEPROM 4K backup and verify erased initial contents.
    assert(dust_core_set_backup(h, 1) == 0);
    assert(dust_core_backup_kind(h) == 1);
    const size_t sz = 0x200;
    assert(dust_core_battery_size(h) == sz);

    uint8_t buf[0x200];
    uint8_t out[0x200];
    memset(out, 0, sizeof(out));
    assert(dust_core_battery_read(h, out, sizeof(out)) == 0);
    for (size_t i = 0; i < sz; i++) {
        assert(out[i] == 0xFF);
    }
    assert(dust_core_battery_read(h, out, sz - 1) == -2);

    for (size_t i = 0; i < sz; i++) {
        buf[i] = (uint8_t)((i * 37u + 11u) & 0xFFu);
    }
    assert(dust_core_battery_write(h, buf, sz) == 0);
    assert(dust_core_battery_write(h, buf, sz - 1) == -2);
    assert(dust_core_battery_read(h, out, sz) == 0);
    assert(memcmp(buf, out, sz) == 0);

    // Battery RAM roundtrips through savestate.
    uint64_t need = 0;
    assert(dust_core_save_state(h, NULL, 0, &need, 1) == -2 && need > 0);
    uint8_t *state = (uint8_t *)malloc((size_t)need);
    assert(state != NULL);
    assert(dust_core_save_state(h, state, (size_t)need, &need, 1) == 0);

    uint8_t mutated[0x200];
    memcpy(mutated, buf, sz);
    mutated[17] ^= 0x5Au;
    assert(dust_core_battery_write(h, mutated, sz) == 0);
    assert(dust_core_battery_read(h, out, sz) == 0);
    assert(memcmp(mutated, out, sz) == 0);

    assert(dust_core_load_state(h, state, (size_t)need) == 0);
    assert(dust_core_backup_kind(h) == 1);
    assert(dust_core_battery_size(h) == sz);
    assert(dust_core_battery_read(h, out, sz) == 0);
    assert(memcmp(buf, out, sz) == 0);
    free(state);

    // Reset keeps the configured backup kind and battery contents.
    assert(dust_core_reset(h) == 0);
    assert(dust_core_backup_kind(h) == 1);
    assert(dust_core_battery_size(h) == sz);
    assert(dust_core_battery_read(h, out, sz) == 0);
    assert(memcmp(buf, out, sz) == 0);

    // All supported backup kinds map to their expected sizes.
    static const uint32_t kinds[7] = {1, 2, 3, 4, 5, 6, 7};
    static const uint64_t sizes[7] = {
        0x200u, 0x2000u, 0x10000u, 0x20000u, 0x40000u, 0x80000u, 0x100000u
    };
    for (size_t i = 0; i < 7; i++) {
        assert(dust_core_set_backup(h, kinds[i]) == 0);
        assert(dust_core_backup_kind(h) == (int32_t)kinds[i]);
        assert(dust_core_battery_size(h) == sizes[i]);
    }
    assert(dust_core_set_backup(h, 8) == -2);
    assert(dust_core_backup_kind(h) == 7);
    assert(dust_core_battery_size(h) == sizes[6]);

    assert(dust_core_set_backup(h, 0) == 0);
    assert(dust_core_backup_kind(h) == 0);
    assert(dust_core_battery_size(h) == 0);

    // Invalid handles.
    assert(dust_core_set_backup(0, 1) == -1);
    assert(dust_core_backup_kind(0) == -1);
    assert(dust_core_battery_size(0) == 0);
    assert(dust_core_battery_read(0, out, sz) == -1);
    assert(dust_core_battery_write(0, buf, sz) == -1);

    assert(dust_core_destroy(h) == 0);
    printf("CABI OK ds battery: eeprom4k=%zu bytes\n", sz);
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
    test_console(0, nds, sizeof(nds), 256u * 384u, 0x02001000u, 32768u, "ds");
    test_ds_battery(nds, sizeof(nds));

    // 2. Minimal 3DSX ROM (SVC 0x0A SleepThread + branch loop)
    uint8_t ctr[0x1044];
    memset(ctr, 0, sizeof(ctr));
    memcpy(ctr, "3DSX", 4);
    put_le16(ctr + 4, 0x20);
    put_le16(ctr + 6, 0x0C);
    put_le32(ctr + 0x10, 0x1000);
    put_le32(ctr + 0x44, 0xEF00000Au);
    put_le32(ctr + 0x48, 0xEAFFFFFDu);
    test_console(1, ctr, sizeof(ctr), 400u * 240u + 320u * 240u, 0x0FFF8000u, 32728u, "3ds");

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
    test_console(2, nx, sizeof(nx), 1280u * 720u, 0x0EFFF000u, 48000u, "switch");

    printf("ALL CABI TESTS PASSED\n");
    return 0;
}
