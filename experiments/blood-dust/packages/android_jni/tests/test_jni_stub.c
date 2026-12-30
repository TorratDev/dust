#include "dust_jni.h"
#include "jni_stub.h"

#include <assert.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static void put_le32(uint8_t *p, uint32_t v) {
    p[0] = (uint8_t)(v & 0xFFu);
    p[1] = (uint8_t)((v >> 8) & 0xFFu);
    p[2] = (uint8_t)((v >> 16) & 0xFFu);
    p[3] = (uint8_t)((v >> 24) & 0xFFu);
}

static uint8_t *read_file(const char *path, size_t *out_len) {
    FILE *f = fopen(path, "rb");
    if (f == NULL) return NULL;
    if (fseek(f, 0, SEEK_END) != 0) {
        fclose(f);
        return NULL;
    }
    long sz = ftell(f);
    if (sz <= 0) {
        fclose(f);
        return NULL;
    }
    if (fseek(f, 0, SEEK_SET) != 0) {
        fclose(f);
        return NULL;
    }
    uint8_t *buf = (uint8_t *)malloc((size_t)sz);
    if (buf == NULL) {
        fclose(f);
        return NULL;
    }
    if (fread(buf, 1, (size_t)sz, f) != (size_t)sz) {
        free(buf);
        fclose(f);
        return NULL;
    }
    fclose(f);
    *out_len = (size_t)sz;
    return buf;
}

static uint8_t *make_synthetic_nds(size_t *out_len) {
    size_t len = 0x20000;
    uint8_t *nds = (uint8_t *)calloc(1, len);
    assert(nds != NULL);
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
    *out_len = len;
    return nds;
}

static void test_error_paths(JNIEnv *env, jobject thiz) {
    assert(Java_com_torratdev_dust_NativeCore_nativeAbiVersion(env, thiz) == 1);
    assert(Java_com_torratdev_dust_NativeCore_nativeLastTrapCode(env, thiz) >= 0);
    jstring msg = Java_com_torratdev_dust_NativeCore_nativeLastTrapMessage(env, thiz);
    assert(msg != NULL);
    const char *utf = (*env)->GetStringUTFChars(env, msg, NULL);
    assert(utf != NULL);
    (*env)->ReleaseStringUTFChars(env, msg, utf);
    jni_stub_free_string(msg);

    assert(Java_com_torratdev_dust_NativeCore_nativeCreate(env, thiz, 0, NULL) == 0);
    jbyteArray empty = jni_stub_byte_array(NULL, 0);
    assert(empty != NULL);
    assert(Java_com_torratdev_dust_NativeCore_nativeCreate(env, thiz, 0, empty) == 0);
    jni_stub_free_array(empty);

    assert(Java_com_torratdev_dust_NativeCore_nativeDestroy(env, thiz, 0) == -1);
    assert(Java_com_torratdev_dust_NativeCore_nativeFramebufferSize(env, thiz, 0) == -1);
    jintArray layout = jni_stub_int_array(5);
    assert(Java_com_torratdev_dust_NativeCore_nativeFramebufferLayout(env, thiz, 0, layout) == -1);
    jni_stub_free_array(layout);

    jintArray fb = jni_stub_int_array(1);
    jshortArray audio = jni_stub_short_array(1);
    assert(Java_com_torratdev_dust_NativeCore_nativeRunFrame(env, thiz, 0, fb, audio) == -1);
    assert(Java_com_torratdev_dust_NativeCore_nativeRunFrame(env, thiz, 0, NULL, audio) == -1);
    assert(Java_com_torratdev_dust_NativeCore_nativeSetInput(env, thiz, 0, 0, 0, 0, 0, 0, JNI_FALSE, 0, 0) == -1);
    assert(Java_com_torratdev_dust_NativeCore_nativeReset(env, thiz, 0) == -1);
    jbyteArray bytes = jni_stub_byte_array("abcd", 4);
    assert(Java_com_torratdev_dust_NativeCore_nativeReadMemory(env, thiz, 0, 0x02000000L, bytes) == -1);
    assert(Java_com_torratdev_dust_NativeCore_nativeWriteMemory(env, thiz, 0, 0x02000000L, bytes) == -1);
    assert(Java_com_torratdev_dust_NativeCore_nativeSaveState(env, thiz, 0) == NULL);
    assert(Java_com_torratdev_dust_NativeCore_nativeLoadState(env, thiz, 0, bytes) == -1);
    assert(Java_com_torratdev_dust_NativeCore_nativeSetBackup(env, thiz, 0, 1) == -1);
    assert(Java_com_torratdev_dust_NativeCore_nativeBackupKind(env, thiz, 0) == -1);
    assert(Java_com_torratdev_dust_NativeCore_nativeBatterySize(env, thiz, 0) == 0);
    assert(Java_com_torratdev_dust_NativeCore_nativeBatteryRead(env, thiz, 0) == NULL);
    assert(Java_com_torratdev_dust_NativeCore_nativeBatteryWrite(env, thiz, 0, bytes) == -1);
    assert(Java_com_torratdev_dust_NativeCore_nativeAudioSampleRate(env, thiz, 0) == 0);
    assert(Java_com_torratdev_dust_NativeCore_nativeAudioChannels(env, thiz, 0) == 0);
    assert(Java_com_torratdev_dust_NativeCore_nativeAudioSampleCount(env, thiz, 0) == 0);
    assert(Java_com_torratdev_dust_NativeCore_nativeReadAudio(env, thiz, 0, audio) == -1);
    jni_stub_free_array(bytes);
    jni_stub_free_array(fb);
    jni_stub_free_array(audio);
}

static void test_ds_core(JNIEnv *env, jobject thiz, const uint8_t *rom, size_t rom_len) {
    jbyteArray rom_arr = jni_stub_byte_array(rom, rom_len);
    assert(rom_arr != NULL);
    assert(Java_com_torratdev_dust_NativeCore_nativeCreate(env, thiz, 99, rom_arr) == 0);
    jlong h = Java_com_torratdev_dust_NativeCore_nativeCreate(env, thiz, 0, rom_arr);
    assert(h != 0);
    jni_stub_free_array(rom_arr);

    assert(Java_com_torratdev_dust_NativeCore_nativeFramebufferSize(env, thiz, h) > 0);
    jintArray layout_arr = jni_stub_int_array(5);
    jintArray short_layout = jni_stub_int_array(4);
    assert(Java_com_torratdev_dust_NativeCore_nativeFramebufferLayout(env, thiz, h, short_layout) == -1);
    assert(Java_com_torratdev_dust_NativeCore_nativeFramebufferLayout(env, thiz, h, layout_arr) == 0);
    jint *layout = (jint *)((JniStubArray *)layout_arr)->data;
    assert(layout[0] == 256 && layout[1] == 192);
    assert(layout[2] == 256 && layout[3] == 192);
    assert(layout[4] == 2);
    jint fb_size = Java_com_torratdev_dust_NativeCore_nativeFramebufferSize(env, thiz, h);
    assert(fb_size == layout[0] * layout[1] + layout[2] * layout[3]);
    jni_stub_free_array(short_layout);

    assert(Java_com_torratdev_dust_NativeCore_nativeSetInput(
        env, thiz, h, 1, 100, -100, 20, -20, JNI_TRUE, 10, 20
    ) == 0);
    jintArray fb_arr = jni_stub_int_array((size_t)fb_size);
    jshortArray audio_arr = jni_stub_short_array(2048);
    assert(Java_com_torratdev_dust_NativeCore_nativeRunFrame(env, thiz, h, fb_arr, audio_arr) >= 0);

    assert(Java_com_torratdev_dust_NativeCore_nativeAudioSampleRate(env, thiz, h) == 32768);
    assert(Java_com_torratdev_dust_NativeCore_nativeAudioChannels(env, thiz, h) == 2);
    jlong sample_count = Java_com_torratdev_dust_NativeCore_nativeAudioSampleCount(env, thiz, h);
    assert(sample_count >= 0);
    if (sample_count > 0) {
        jshortArray full_audio = jni_stub_short_array((size_t)sample_count);
        jint got = Java_com_torratdev_dust_NativeCore_nativeReadAudio(env, thiz, h, full_audio);
        assert(got == (jint)sample_count);
        jshortArray partial_audio = jni_stub_short_array(4);
        jint partial = Java_com_torratdev_dust_NativeCore_nativeReadAudio(env, thiz, h, partial_audio);
        jint expect_partial = sample_count < 4 ? (jint)sample_count : 4;
        assert(partial == expect_partial);
        const int16_t *full = (const int16_t *)((JniStubArray *)full_audio)->data;
        const int16_t *part = (const int16_t *)((JniStubArray *)partial_audio)->data;
        assert(memcmp(full, part, (size_t)expect_partial * sizeof(int16_t)) == 0);
        jni_stub_free_array(full_audio);
        jni_stub_free_array(partial_audio);
    } else {
        jshortArray one = jni_stub_short_array(1);
        assert(Java_com_torratdev_dust_NativeCore_nativeReadAudio(env, thiz, h, one) == 0);
        jni_stub_free_array(one);
    }

    const uint8_t pattern[4] = {0xDE, 0xAD, 0xBE, 0xEF};
    uint8_t readback[4] = {0};
    jbyteArray pattern_arr = jni_stub_byte_array(pattern, sizeof(pattern));
    jbyteArray readback_arr = jni_stub_byte_array(readback, sizeof(readback));
    assert(Java_com_torratdev_dust_NativeCore_nativeWriteMemory(env, thiz, h, 0x02001000L, pattern_arr) == 0);
    assert(Java_com_torratdev_dust_NativeCore_nativeReadMemory(env, thiz, h, 0x02001000L, readback_arr) == 0);
    assert(memcmp(((JniStubArray *)readback_arr)->data, pattern, sizeof(pattern)) == 0);
    jni_stub_free_array(pattern_arr);
    jni_stub_free_array(readback_arr);

    jbyteArray state = Java_com_torratdev_dust_NativeCore_nativeSaveState(env, thiz, h);
    assert(state != NULL);
    jsize state_len = ((JniStubArray *)state)->len;
    assert(state_len > 0);
    assert(Java_com_torratdev_dust_NativeCore_nativeLoadState(env, thiz, h, state) == 0);
    jbyteArray truncated = jni_stub_byte_array(((JniStubArray *)state)->data, 4);
    assert(Java_com_torratdev_dust_NativeCore_nativeLoadState(env, thiz, h, truncated) == -1);
    jni_stub_free_array(truncated);
    jni_stub_free_array(state);

    assert(Java_com_torratdev_dust_NativeCore_nativeReset(env, thiz, h) == 0);

    assert(Java_com_torratdev_dust_NativeCore_nativeBackupKind(env, thiz, h) == 0);
    assert(Java_com_torratdev_dust_NativeCore_nativeBatterySize(env, thiz, h) == 0);
    assert(Java_com_torratdev_dust_NativeCore_nativeSetBackup(env, thiz, h, 8) == -2);
    assert(Java_com_torratdev_dust_NativeCore_nativeSetBackup(env, thiz, h, 1) == 0);
    assert(Java_com_torratdev_dust_NativeCore_nativeBackupKind(env, thiz, h) == 1);
    assert(Java_com_torratdev_dust_NativeCore_nativeBatterySize(env, thiz, h) == 0x200);
    jbyteArray battery = Java_com_torratdev_dust_NativeCore_nativeBatteryRead(env, thiz, h);
    assert(battery != NULL);
    assert(((JniStubArray *)battery)->len == 0x200);
    const uint8_t *bat_bytes = (const uint8_t *)((JniStubArray *)battery)->data;
    for (size_t i = 0; i < 0x200; i++) assert(bat_bytes[i] == 0xFFu);
    jni_stub_free_array(battery);

    uint8_t bat_pattern[0x200];
    for (size_t i = 0; i < sizeof(bat_pattern); i++) {
        bat_pattern[i] = (uint8_t)((i * 37u + 11u) & 0xFFu);
    }
    jbyteArray bat_write = jni_stub_byte_array(bat_pattern, sizeof(bat_pattern));
    assert(Java_com_torratdev_dust_NativeCore_nativeBatteryWrite(env, thiz, h, bat_write) == 0);
    jni_stub_free_array(bat_write);
    jbyteArray bat_read = Java_com_torratdev_dust_NativeCore_nativeBatteryRead(env, thiz, h);
    assert(bat_read != NULL);
    assert(memcmp(((JniStubArray *)bat_read)->data, bat_pattern, sizeof(bat_pattern)) == 0);
    jni_stub_free_array(bat_read);

    jbyteArray bat_short = jni_stub_byte_array(bat_pattern, 0x10);
    assert(Java_com_torratdev_dust_NativeCore_nativeBatteryWrite(env, thiz, h, bat_short) == -2);
    jni_stub_free_array(bat_short);

    jbyteArray bat_state = Java_com_torratdev_dust_NativeCore_nativeSaveState(env, thiz, h);
    assert(bat_state != NULL);
    uint8_t mutated[0x200];
    memcpy(mutated, bat_pattern, sizeof(mutated));
    mutated[17] ^= 0x5Au;
    jbyteArray mutated_arr = jni_stub_byte_array(mutated, sizeof(mutated));
    assert(Java_com_torratdev_dust_NativeCore_nativeBatteryWrite(env, thiz, h, mutated_arr) == 0);
    jni_stub_free_array(mutated_arr);
    assert(Java_com_torratdev_dust_NativeCore_nativeLoadState(env, thiz, h, bat_state) == 0);
    jni_stub_free_array(bat_state);
    jbyteArray restored = Java_com_torratdev_dust_NativeCore_nativeBatteryRead(env, thiz, h);
    assert(restored != NULL);
    assert(memcmp(((JniStubArray *)restored)->data, bat_pattern, sizeof(bat_pattern)) == 0);
    jni_stub_free_array(restored);

    assert(Java_com_torratdev_dust_NativeCore_nativeSetBackup(env, thiz, h, 0) == 0);
    assert(Java_com_torratdev_dust_NativeCore_nativeBackupKind(env, thiz, h) == 0);
    assert(Java_com_torratdev_dust_NativeCore_nativeBatterySize(env, thiz, h) == 0);
    jbyteArray empty_bat = Java_com_torratdev_dust_NativeCore_nativeBatteryRead(env, thiz, h);
    assert(empty_bat != NULL);
    assert(((JniStubArray *)empty_bat)->len == 0);
    jni_stub_free_array(empty_bat);

    jni_stub_free_array(fb_arr);
    jni_stub_free_array(audio_arr);
    jni_stub_free_array(layout_arr);

    assert(Java_com_torratdev_dust_NativeCore_nativeDestroy(env, thiz, h) == 0);
    assert(Java_com_torratdev_dust_NativeCore_nativeDestroy(env, thiz, h) == -1);
    assert(Java_com_torratdev_dust_NativeCore_nativeRunFrame(env, thiz, h, NULL, NULL) == -1);
}

int main(int argc, char **argv) {
    JNIEnv env = jni_stub_env();
    jobject thiz = NULL;

    uint8_t *rom = NULL;
    size_t rom_len = 0;
    const char *rom_source = "synthetic NDS";
    if (argc > 1) {
        rom = read_file(argv[1], &rom_len);
        if (rom != NULL) {
            rom_source = argv[1];
        }
    }
    if (rom == NULL) {
        rom = make_synthetic_nds(&rom_len);
    }
    assert(rom != NULL && rom_len > 0);

    assert(Java_com_torratdev_dust_NativeCore_nativeThreadEnter(&env, thiz) == 0);
    test_error_paths(&env, thiz);
    test_ds_core(&env, thiz, rom, rom_len);
    Java_com_torratdev_dust_NativeCore_nativeThreadLeave(&env, thiz);

    free(rom);
    printf("JNI STUB OK using %s (%zu bytes)\n", rom_source, rom_len);
    printf("ALL JNI STUB TESTS PASSED\n");
    return 0;
}
