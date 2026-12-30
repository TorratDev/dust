#include "dust_jni.h"
#include "dust_core.h"

#include <stdint.h>
#include <stdlib.h>

/* Thin JNI marshalling over the Dust C ABI. No emulator logic lives here.
 * shortcut: one handle may be called from one thread at a time; the host
 * serializes all calls on its emulator thread. */

static uint64_t handle_of(jlong handle) {
    return (uint64_t)handle;
}

JNIEXPORT jint JNICALL Java_com_torratdev_dust_NativeCore_nativeAbiVersion(
    JNIEnv *env, jobject thiz
) {
    (void)env;
    (void)thiz;
    return (jint)dust_core_abi_version();
}

JNIEXPORT jlong JNICALL Java_com_torratdev_dust_NativeCore_nativeCreate(
    JNIEnv *env, jobject thiz, jint console_kind, jbyteArray rom
) {
    (void)thiz;
    if (rom == NULL) return 0;
    jsize len = (*env)->GetArrayLength(env, rom);
    if (len <= 0) return 0;
    jbyte *bytes = (*env)->GetByteArrayElements(env, rom, NULL);
    if (bytes == NULL) return 0;
    uint64_t handle = dust_core_create(
        (uint32_t)console_kind, (const uint8_t *)bytes, (size_t)len
    );
    (*env)->ReleaseByteArrayElements(env, rom, bytes, JNI_ABORT);
    return (jlong)handle;
}

JNIEXPORT jint JNICALL Java_com_torratdev_dust_NativeCore_nativeDestroy(
    JNIEnv *env, jobject thiz, jlong handle
) {
    (void)env;
    (void)thiz;
    return (jint)dust_core_destroy(handle_of(handle));
}

JNIEXPORT jint JNICALL Java_com_torratdev_dust_NativeCore_nativeFramebufferLayout(
    JNIEnv *env, jobject thiz, jlong handle, jintArray out_layout
) {
    (void)thiz;
    if (out_layout == NULL) return -1;
    if ((*env)->GetArrayLength(env, out_layout) < 5) return -1;
    uint32_t layout[5] = {0, 0, 0, 0, 0};
    int32_t rc = dust_core_screen_layout(handle_of(handle), layout, 5);
    if (rc != 0) return (jint)rc;
    jint *out = (*env)->GetIntArrayElements(env, out_layout, NULL);
    if (out == NULL) return -1;
    for (size_t i = 0; i < 5; i++) out[i] = (jint)layout[i];
    (*env)->ReleaseIntArrayElements(env, out_layout, out, 0);
    return 0;
}

JNIEXPORT jint JNICALL Java_com_torratdev_dust_NativeCore_nativeFramebufferSize(
    JNIEnv *env, jobject thiz, jlong handle
) {
    (void)env;
    (void)thiz;
    uint32_t layout[5] = {0, 0, 0, 0, 0};
    int32_t rc = dust_core_screen_layout(handle_of(handle), layout, 5);
    if (rc != 0) return -1;
    uint64_t total = (uint64_t)layout[0] * (uint64_t)layout[1];
    if (layout[4] >= 2u) total += (uint64_t)layout[2] * (uint64_t)layout[3];
    if (total > (uint64_t)INT32_MAX) return -1;
    return (jint)total;
}

JNIEXPORT jint JNICALL Java_com_torratdev_dust_NativeCore_nativeSetInput(
    JNIEnv *env, jobject thiz, jlong handle,
    jint buttons, jint lx, jint ly, jint rx, jint ry,
    jboolean touch_down, jint touch_x, jint touch_y
) {
    (void)env;
    (void)thiz;
    return (jint)dust_core_set_input(
        handle_of(handle), (uint32_t)buttons, (int32_t)lx, (int32_t)ly,
        (int32_t)rx, (int32_t)ry, touch_down ? 1u : 0u,
        (uint32_t)touch_x, (uint32_t)touch_y
    );
}

JNIEXPORT jint JNICALL Java_com_torratdev_dust_NativeCore_nativeRunFrame(
    JNIEnv *env, jobject thiz, jlong handle, jintArray fb_out, jshortArray audio_out
) {
    (void)thiz;
    if (fb_out == NULL) return -1;
    jsize fb_len = (*env)->GetArrayLength(env, fb_out);
    jint *fb = NULL;
    if (fb_len > 0) {
        fb = (*env)->GetIntArrayElements(env, fb_out, NULL);
        if (fb == NULL) return -1;
    }
    jsize audio_len = 0;
    jshort *audio = NULL;
    if (audio_out != NULL) {
        audio_len = (*env)->GetArrayLength(env, audio_out);
        if (audio_len > 0) {
            audio = (*env)->GetShortArrayElements(env, audio_out, NULL);
            if (audio == NULL) {
                if (fb != NULL) {
                    (*env)->ReleaseIntArrayElements(env, fb_out, fb, JNI_ABORT);
                }
                return -1;
            }
        }
    }
    int32_t rc = dust_core_run_frame(
        handle_of(handle), (uint32_t *)fb, (size_t)fb_len,
        (int16_t *)audio, (size_t)audio_len
    );
    if (fb != NULL) (*env)->ReleaseIntArrayElements(env, fb_out, fb, 0);
    if (audio != NULL) (*env)->ReleaseShortArrayElements(env, audio_out, audio, 0);
    return (jint)rc;
}

JNIEXPORT jint JNICALL Java_com_torratdev_dust_NativeCore_nativeReset(
    JNIEnv *env, jobject thiz, jlong handle
) {
    (void)env;
    (void)thiz;
    return (jint)dust_core_reset(handle_of(handle));
}

JNIEXPORT jint JNICALL Java_com_torratdev_dust_NativeCore_nativeReadMemory(
    JNIEnv *env, jobject thiz, jlong handle, jlong addr, jbyteArray dst
) {
    (void)thiz;
    if (dst == NULL) return -1;
    jsize len = (*env)->GetArrayLength(env, dst);
    jbyte *bytes = NULL;
    uint8_t dummy = 0;
    if (len > 0) {
        bytes = (*env)->GetByteArrayElements(env, dst, NULL);
        if (bytes == NULL) return -1;
    }
    int32_t rc = dust_core_read_memory(
        handle_of(handle), (uint64_t)addr,
        bytes != NULL ? (uint8_t *)bytes : &dummy, (size_t)len
    );
    if (bytes != NULL) (*env)->ReleaseByteArrayElements(env, dst, bytes, 0);
    return (jint)rc;
}

JNIEXPORT jint JNICALL Java_com_torratdev_dust_NativeCore_nativeWriteMemory(
    JNIEnv *env, jobject thiz, jlong handle, jlong addr, jbyteArray src
) {
    (void)thiz;
    if (src == NULL) return -1;
    jsize len = (*env)->GetArrayLength(env, src);
    jbyte *bytes = NULL;
    uint8_t dummy = 0;
    if (len > 0) {
        bytes = (*env)->GetByteArrayElements(env, src, NULL);
        if (bytes == NULL) return -1;
    }
    int32_t rc = dust_core_write_memory(
        handle_of(handle), (uint64_t)addr,
        bytes != NULL ? (const uint8_t *)bytes : &dummy, (size_t)len
    );
    if (bytes != NULL) (*env)->ReleaseByteArrayElements(env, src, bytes, JNI_ABORT);
    return (jint)rc;
}

JNIEXPORT jbyteArray JNICALL Java_com_torratdev_dust_NativeCore_nativeSaveState(
    JNIEnv *env, jobject thiz, jlong handle
) {
    (void)thiz;
    uint64_t needed = 0;
    int32_t rc = dust_core_save_state(
        handle_of(handle), NULL, 0, &needed, 1
    );
    if (rc != -2 || needed == 0 || needed > (uint64_t)INT32_MAX) return NULL;
    uint8_t *buf = (uint8_t *)malloc((size_t)needed);
    if (buf == NULL) return NULL;
    uint64_t written = 0;
    rc = dust_core_save_state(
        handle_of(handle), buf, (size_t)needed, &written, 1
    );
    if (rc != 0 || written != needed) {
        free(buf);
        return NULL;
    }
    jbyteArray out = (*env)->NewByteArray(env, (jsize)needed);
    if (out != NULL) {
        (*env)->SetByteArrayRegion(
            env, out, 0, (jsize)needed, (const jbyte *)buf
        );
    }
    free(buf);
    return out;
}

JNIEXPORT jint JNICALL Java_com_torratdev_dust_NativeCore_nativeLoadState(
    JNIEnv *env, jobject thiz, jlong handle, jbyteArray data
) {
    (void)thiz;
    if (data == NULL) return -1;
    jsize len = (*env)->GetArrayLength(env, data);
    if (len <= 0) return -1;
    jbyte *bytes = (*env)->GetByteArrayElements(env, data, NULL);
    if (bytes == NULL) return -1;
    int32_t rc = dust_core_load_state(
        handle_of(handle), (const uint8_t *)bytes, (size_t)len
    );
    (*env)->ReleaseByteArrayElements(env, data, bytes, JNI_ABORT);
    return (jint)rc;
}

JNIEXPORT jint JNICALL Java_com_torratdev_dust_NativeCore_nativeSetBackup(
    JNIEnv *env, jobject thiz, jlong handle, jint kind
) {
    (void)env;
    (void)thiz;
    return (jint)dust_core_set_backup(handle_of(handle), (uint32_t)kind);
}

JNIEXPORT jint JNICALL Java_com_torratdev_dust_NativeCore_nativeBackupKind(
    JNIEnv *env, jobject thiz, jlong handle
) {
    (void)env;
    (void)thiz;
    return (jint)dust_core_backup_kind(handle_of(handle));
}

JNIEXPORT jlong JNICALL Java_com_torratdev_dust_NativeCore_nativeBatterySize(
    JNIEnv *env, jobject thiz, jlong handle
) {
    (void)env;
    (void)thiz;
    return (jlong)dust_core_battery_size(handle_of(handle));
}

JNIEXPORT jbyteArray JNICALL Java_com_torratdev_dust_NativeCore_nativeBatteryRead(
    JNIEnv *env, jobject thiz, jlong handle
) {
    (void)thiz;
    uint64_t size = dust_core_battery_size(handle_of(handle));
    if (size > (uint64_t)INT32_MAX) return NULL;
    uint8_t *buf = NULL;
    uint8_t dummy = 0;
    if (size > 0) {
        buf = (uint8_t *)malloc((size_t)size);
        if (buf == NULL) return NULL;
    }
    int32_t rc = dust_core_battery_read(
        handle_of(handle), buf != NULL ? buf : &dummy, (size_t)size
    );
    if (rc != 0) {
        free(buf);
        return NULL;
    }
    jbyteArray out = (*env)->NewByteArray(env, (jsize)size);
    if (out != NULL && size > 0) {
        (*env)->SetByteArrayRegion(
            env, out, 0, (jsize)size, (const jbyte *)buf
        );
    }
    free(buf);
    return out;
}

JNIEXPORT jint JNICALL Java_com_torratdev_dust_NativeCore_nativeBatteryWrite(
    JNIEnv *env, jobject thiz, jlong handle, jbyteArray data
) {
    (void)thiz;
    if (data == NULL) return -1;
    jsize len = (*env)->GetArrayLength(env, data);
    jbyte *bytes = NULL;
    uint8_t dummy = 0;
    if (len > 0) {
        bytes = (*env)->GetByteArrayElements(env, data, NULL);
        if (bytes == NULL) return -1;
    }
    int32_t rc = dust_core_battery_write(
        handle_of(handle),
        bytes != NULL ? (const uint8_t *)bytes : &dummy, (size_t)len
    );
    if (bytes != NULL) (*env)->ReleaseByteArrayElements(env, data, bytes, JNI_ABORT);
    return (jint)rc;
}

JNIEXPORT jint JNICALL Java_com_torratdev_dust_NativeCore_nativeAudioSampleRate(
    JNIEnv *env, jobject thiz, jlong handle
) {
    (void)env;
    (void)thiz;
    return (jint)dust_core_audio_sample_rate(handle_of(handle));
}

JNIEXPORT jint JNICALL Java_com_torratdev_dust_NativeCore_nativeAudioChannels(
    JNIEnv *env, jobject thiz, jlong handle
) {
    (void)env;
    (void)thiz;
    return (jint)dust_core_audio_channels(handle_of(handle));
}

JNIEXPORT jlong JNICALL Java_com_torratdev_dust_NativeCore_nativeAudioSampleCount(
    JNIEnv *env, jobject thiz, jlong handle
) {
    (void)env;
    (void)thiz;
    return (jlong)dust_core_audio_sample_count(handle_of(handle));
}

JNIEXPORT jint JNICALL Java_com_torratdev_dust_NativeCore_nativeReadAudio(
    JNIEnv *env, jobject thiz, jlong handle, jshortArray out
) {
    (void)thiz;
    if (out == NULL) return -1;
    jsize len = (*env)->GetArrayLength(env, out);
    jshort *elems = NULL;
    int16_t dummy = 0;
    if (len > 0) {
        elems = (*env)->GetShortArrayElements(env, out, NULL);
        if (elems == NULL) return -1;
    }
    int32_t rc = dust_core_read_audio(
        handle_of(handle), elems != NULL ? (int16_t *)elems : &dummy, (size_t)len
    );
    if (elems != NULL) (*env)->ReleaseShortArrayElements(env, out, elems, 0);
    return (jint)rc;
}

JNIEXPORT jint JNICALL Java_com_torratdev_dust_NativeCore_nativeThreadEnter(
    JNIEnv *env, jobject thiz
) {
    (void)env;
    (void)thiz;
    return (jint)blood_thread_enter();
}

JNIEXPORT void JNICALL Java_com_torratdev_dust_NativeCore_nativeThreadLeave(
    JNIEnv *env, jobject thiz
) {
    (void)env;
    (void)thiz;
    blood_thread_leave();
}

JNIEXPORT jint JNICALL Java_com_torratdev_dust_NativeCore_nativeLastTrapCode(
    JNIEnv *env, jobject thiz
) {
    (void)env;
    (void)thiz;
    return (jint)blood_last_trap_code();
}

JNIEXPORT jstring JNICALL Java_com_torratdev_dust_NativeCore_nativeLastTrapMessage(
    JNIEnv *env, jobject thiz
) {
    (void)thiz;
    const char *msg = blood_last_trap_msg();
    if (msg == NULL) msg = "";
    return (*env)->NewStringUTF(env, msg);
}
