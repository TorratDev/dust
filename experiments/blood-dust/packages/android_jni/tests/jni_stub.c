#include "jni_stub.h"

#include <stdlib.h>
#include <string.h>

static size_t elem_size(int kind) {
    switch (kind) {
        case JNI_STUB_KIND_BYTE: return 1;
        case JNI_STUB_KIND_SHORT: return 2;
        case JNI_STUB_KIND_INT: return 4;
        default: return 0;
    }
}

static jsize stub_GetArrayLength(JNIEnv *env, jarray arr) {
    (void)env;
    if (arr == NULL) return 0;
    return ((JniStubArray *)arr)->len;
}

static void *stub_get_elems(JNIEnv *env, jarray arr, int kind, jboolean *is_copy) {
    (void)env;
    if (is_copy != NULL) *is_copy = JNI_FALSE;
    if (arr == NULL) return NULL;
    JniStubArray *a = (JniStubArray *)arr;
    if (a->kind != kind) return NULL;
    return a->data;
}

static jbyte *stub_GetByteArrayElements(JNIEnv *env, jbyteArray arr, jboolean *is_copy) {
    return (jbyte *)stub_get_elems(env, arr, JNI_STUB_KIND_BYTE, is_copy);
}

static void stub_ReleaseByteArrayElements(
    JNIEnv *env, jbyteArray arr, jbyte *elems, jint mode
) {
    (void)env;
    (void)arr;
    (void)elems;
    (void)mode;
}

static jshort *stub_GetShortArrayElements(JNIEnv *env, jshortArray arr, jboolean *is_copy) {
    return (jshort *)stub_get_elems(env, arr, JNI_STUB_KIND_SHORT, is_copy);
}

static void stub_ReleaseShortArrayElements(
    JNIEnv *env, jshortArray arr, jshort *elems, jint mode
) {
    (void)env;
    (void)arr;
    (void)elems;
    (void)mode;
}

static jint *stub_GetIntArrayElements(JNIEnv *env, jintArray arr, jboolean *is_copy) {
    return (jint *)stub_get_elems(env, arr, JNI_STUB_KIND_INT, is_copy);
}

static void stub_ReleaseIntArrayElements(
    JNIEnv *env, jintArray arr, jint *elems, jint mode
) {
    (void)env;
    (void)arr;
    (void)elems;
    (void)mode;
}

static jarray stub_NewArray(int kind, jsize len) {
    if (len < 0) return NULL;
    size_t es = elem_size(kind);
    if (es == 0) return NULL;
    JniStubArray *a = (JniStubArray *)calloc(1, sizeof(*a));
    if (a == NULL) return NULL;
    a->kind = kind;
    a->len = len;
    a->data = calloc(len > 0 ? (size_t)len : 1, es);
    if (a->data == NULL) {
        free(a);
        return NULL;
    }
    return (jarray)a;
}

static jbyteArray stub_NewByteArray(JNIEnv *env, jsize len) {
    (void)env;
    return (jbyteArray)stub_NewArray(JNI_STUB_KIND_BYTE, len);
}

static jshortArray stub_NewShortArray(JNIEnv *env, jsize len) {
    (void)env;
    return (jshortArray)stub_NewArray(JNI_STUB_KIND_SHORT, len);
}

static jintArray stub_NewIntArray(JNIEnv *env, jsize len) {
    (void)env;
    return (jintArray)stub_NewArray(JNI_STUB_KIND_INT, len);
}

static void stub_SetByteArrayRegion(
    JNIEnv *env, jbyteArray arr, jsize start, jsize len, const jbyte *buf
) {
    (void)env;
    if (arr == NULL || buf == NULL || start < 0 || len < 0) return;
    JniStubArray *a = (JniStubArray *)arr;
    if (a->kind != JNI_STUB_KIND_BYTE) return;
    if (start > a->len || len > a->len - start) return;
    if (len > 0) {
        memcpy((jbyte *)a->data + (size_t)start, buf, (size_t)len);
    }
}

static jstring stub_NewStringUTF(JNIEnv *env, const char *utf) {
    (void)env;
    if (utf == NULL) return NULL;
    size_t n = strlen(utf) + 1;
    char *copy = (char *)malloc(n);
    if (copy == NULL) return NULL;
    memcpy(copy, utf, n);
    return (jstring)copy;
}

static const char *stub_GetStringUTFChars(
    JNIEnv *env, jstring str, jboolean *is_copy
) {
    (void)env;
    if (is_copy != NULL) *is_copy = JNI_FALSE;
    if (str == NULL) return NULL;
    return (const char *)str;
}

static void stub_ReleaseStringUTFChars(
    JNIEnv *env, jstring str, const char *chars
) {
    (void)env;
    (void)str;
    (void)chars;
}

static jint stub_ThrowNew(JNIEnv *env, jclass cls, const char *msg) {
    (void)env;
    (void)cls;
    (void)msg;
    return 0;
}

static const struct JNINativeInterface_ stub_table = {
    .GetArrayLength = stub_GetArrayLength,
    .GetByteArrayElements = stub_GetByteArrayElements,
    .ReleaseByteArrayElements = stub_ReleaseByteArrayElements,
    .GetShortArrayElements = stub_GetShortArrayElements,
    .ReleaseShortArrayElements = stub_ReleaseShortArrayElements,
    .GetIntArrayElements = stub_GetIntArrayElements,
    .ReleaseIntArrayElements = stub_ReleaseIntArrayElements,
    .SetByteArrayRegion = stub_SetByteArrayRegion,
    .NewByteArray = stub_NewByteArray,
    .NewShortArray = stub_NewShortArray,
    .NewIntArray = stub_NewIntArray,
    .NewStringUTF = stub_NewStringUTF,
    .GetStringUTFChars = stub_GetStringUTFChars,
    .ReleaseStringUTFChars = stub_ReleaseStringUTFChars,
    .ThrowNew = stub_ThrowNew
};

JNIEnv jni_stub_env(void) {
    return &stub_table;
}

jarray jni_stub_new_array(int kind, jsize len) {
    return stub_NewArray(kind, len);
}

jbyteArray jni_stub_byte_array(const void *bytes, size_t len) {
    if (len > (size_t)INT32_MAX) return NULL;
    jbyteArray arr = (jbyteArray)stub_NewArray(JNI_STUB_KIND_BYTE, (jsize)len);
    if (arr == NULL) return NULL;
    if (len > 0 && bytes != NULL) {
        memcpy(((JniStubArray *)arr)->data, bytes, len);
    }
    return arr;
}

jshortArray jni_stub_short_array(size_t len) {
    if (len > (size_t)INT32_MAX) return NULL;
    return (jshortArray)stub_NewArray(JNI_STUB_KIND_SHORT, (jsize)len);
}

jintArray jni_stub_int_array(size_t len) {
    if (len > (size_t)INT32_MAX) return NULL;
    return (jintArray)stub_NewArray(JNI_STUB_KIND_INT, (jsize)len);
}

void jni_stub_free_array(jarray arr) {
    if (arr == NULL) return;
    JniStubArray *a = (JniStubArray *)arr;
    free(a->data);
    free(a);
}

void jni_stub_free_string(jstring str) {
    free((void *)str);
}
