#ifndef DUST_JNI_H
#define DUST_JNI_H

#ifdef DUST_JNI_USE_STUB
#include "jni_stub.h"
#else
#include <jni.h>
#endif

#ifdef __cplusplus
extern "C" {
#endif

/* JNI exports for com.torratdev.dust.NativeCore (Kotlin object).
 * Marshalling only: every symbol forwards to target/dust_core.h. */

JNIEXPORT jint JNICALL Java_com_torratdev_dust_NativeCore_nativeAbiVersion(JNIEnv *env, jobject thiz);

JNIEXPORT jlong JNICALL Java_com_torratdev_dust_NativeCore_nativeCreate(
    JNIEnv *env, jobject thiz, jint console_kind, jbyteArray rom);
JNIEXPORT jint JNICALL Java_com_torratdev_dust_NativeCore_nativeDestroy(
    JNIEnv *env, jobject thiz, jlong handle);

JNIEXPORT jint JNICALL Java_com_torratdev_dust_NativeCore_nativeFramebufferLayout(
    JNIEnv *env, jobject thiz, jlong handle, jintArray out_layout);
JNIEXPORT jint JNICALL Java_com_torratdev_dust_NativeCore_nativeFramebufferSize(
    JNIEnv *env, jobject thiz, jlong handle);

JNIEXPORT jint JNICALL Java_com_torratdev_dust_NativeCore_nativeSetInput(
    JNIEnv *env, jobject thiz, jlong handle,
    jint buttons, jint lx, jint ly, jint rx, jint ry,
    jboolean touch_down, jint touch_x, jint touch_y);
JNIEXPORT jint JNICALL Java_com_torratdev_dust_NativeCore_nativeRunFrame(
    JNIEnv *env, jobject thiz, jlong handle, jintArray fb_out, jshortArray audio_out);
JNIEXPORT jint JNICALL Java_com_torratdev_dust_NativeCore_nativeReset(
    JNIEnv *env, jobject thiz, jlong handle);

JNIEXPORT jint JNICALL Java_com_torratdev_dust_NativeCore_nativeReadMemory(
    JNIEnv *env, jobject thiz, jlong handle, jlong addr, jbyteArray dst);
JNIEXPORT jint JNICALL Java_com_torratdev_dust_NativeCore_nativeWriteMemory(
    JNIEnv *env, jobject thiz, jlong handle, jlong addr, jbyteArray src);

JNIEXPORT jbyteArray JNICALL Java_com_torratdev_dust_NativeCore_nativeSaveState(
    JNIEnv *env, jobject thiz, jlong handle);
JNIEXPORT jint JNICALL Java_com_torratdev_dust_NativeCore_nativeLoadState(
    JNIEnv *env, jobject thiz, jlong handle, jbyteArray data);

JNIEXPORT jint JNICALL Java_com_torratdev_dust_NativeCore_nativeSetBackup(
    JNIEnv *env, jobject thiz, jlong handle, jint kind);
JNIEXPORT jint JNICALL Java_com_torratdev_dust_NativeCore_nativeBackupKind(
    JNIEnv *env, jobject thiz, jlong handle);
JNIEXPORT jlong JNICALL Java_com_torratdev_dust_NativeCore_nativeBatterySize(
    JNIEnv *env, jobject thiz, jlong handle);
JNIEXPORT jbyteArray JNICALL Java_com_torratdev_dust_NativeCore_nativeBatteryRead(
    JNIEnv *env, jobject thiz, jlong handle);
JNIEXPORT jint JNICALL Java_com_torratdev_dust_NativeCore_nativeBatteryWrite(
    JNIEnv *env, jobject thiz, jlong handle, jbyteArray data);

JNIEXPORT jint JNICALL Java_com_torratdev_dust_NativeCore_nativeAudioSampleRate(
    JNIEnv *env, jobject thiz, jlong handle);
JNIEXPORT jint JNICALL Java_com_torratdev_dust_NativeCore_nativeAudioChannels(
    JNIEnv *env, jobject thiz, jlong handle);
JNIEXPORT jlong JNICALL Java_com_torratdev_dust_NativeCore_nativeAudioSampleCount(
    JNIEnv *env, jobject thiz, jlong handle);
JNIEXPORT jint JNICALL Java_com_torratdev_dust_NativeCore_nativeReadAudio(
    JNIEnv *env, jobject thiz, jlong handle, jshortArray out);

JNIEXPORT jint JNICALL Java_com_torratdev_dust_NativeCore_nativeThreadEnter(JNIEnv *env, jobject thiz);
JNIEXPORT void JNICALL Java_com_torratdev_dust_NativeCore_nativeThreadLeave(JNIEnv *env, jobject thiz);
JNIEXPORT jint JNICALL Java_com_torratdev_dust_NativeCore_nativeLastTrapCode(JNIEnv *env, jobject thiz);
JNIEXPORT jstring JNICALL Java_com_torratdev_dust_NativeCore_nativeLastTrapMessage(JNIEnv *env, jobject thiz);

#ifdef __cplusplus
}
#endif

#endif
