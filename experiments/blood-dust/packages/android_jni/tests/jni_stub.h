#ifndef DUST_JNI_STUB_H
#define DUST_JNI_STUB_H

/* Minimal host-side JNI stand-in: enough of jni.h to compile dust_jni.c and
 * drive its exported Java_com_torratdev_dust_NativeCore_* functions without
 * an Android NDK. Not a JNI implementation for production. */

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef uint8_t jboolean;
typedef int8_t jbyte;
typedef uint16_t jchar;
typedef int16_t jshort;
typedef int32_t jint;
typedef int64_t jlong;
typedef float jfloat;
typedef double jdouble;
typedef jint jsize;

typedef void *jobject;
typedef jobject jclass;
typedef jobject jstring;
typedef jobject jthrowable;
typedef jobject jarray;
typedef jarray jbooleanArray;
typedef jarray jbyteArray;
typedef jarray jcharArray;
typedef jarray jshortArray;
typedef jarray jintArray;
typedef jarray jlongArray;
typedef jarray jfloatArray;
typedef jarray jdoubleArray;
typedef jarray jobjectArray;

#ifdef __cplusplus
}
#endif

struct JNINativeInterface_;
typedef const struct JNINativeInterface_ *JNIEnv;

#ifndef JNIEXPORT
#define JNIEXPORT __attribute__((visibility("default")))
#endif
#ifndef JNICALL
#define JNICALL
#endif
#ifndef JNI_TRUE
#define JNI_TRUE ((jboolean)1)
#define JNI_FALSE ((jboolean)0)
#endif
#ifndef JNI_COMMIT
#define JNI_COMMIT 1
#define JNI_ABORT 2
#endif

struct JNINativeInterface_ {
    jsize (*GetArrayLength)(JNIEnv *, jarray);
    jbyte *(*GetByteArrayElements)(JNIEnv *, jbyteArray, jboolean *);
    void (*ReleaseByteArrayElements)(JNIEnv *, jbyteArray, jbyte *, jint);
    jshort *(*GetShortArrayElements)(JNIEnv *, jshortArray, jboolean *);
    void (*ReleaseShortArrayElements)(JNIEnv *, jshortArray, jshort *, jint);
    jint *(*GetIntArrayElements)(JNIEnv *, jintArray, jboolean *);
    void (*ReleaseIntArrayElements)(JNIEnv *, jintArray, jint *, jint);
    void (*SetByteArrayRegion)(JNIEnv *, jbyteArray, jsize, jsize, const jbyte *);
    jbyteArray (*NewByteArray)(JNIEnv *, jsize);
    jshortArray (*NewShortArray)(JNIEnv *, jsize);
    jintArray (*NewIntArray)(JNIEnv *, jsize);
    jstring (*NewStringUTF)(JNIEnv *, const char *);
    const char *(*GetStringUTFChars)(JNIEnv *, jstring, jboolean *);
    void (*ReleaseStringUTFChars)(JNIEnv *, jstring, const char *);
    jint (*ThrowNew)(JNIEnv *, jclass, const char *);
};

enum {
    JNI_STUB_KIND_BYTE = 1,
    JNI_STUB_KIND_SHORT = 2,
    JNI_STUB_KIND_INT = 3
};

typedef struct JniStubArray {
    int kind;
    jsize len;
    void *data;
} JniStubArray;

JNIEnv jni_stub_env(void);
jarray jni_stub_new_array(int kind, jsize len);
jbyteArray jni_stub_byte_array(const void *bytes, size_t len);
jshortArray jni_stub_short_array(size_t len);
jintArray jni_stub_int_array(size_t len);
void jni_stub_free_array(jarray arr);
void jni_stub_free_string(jstring str);

#endif
