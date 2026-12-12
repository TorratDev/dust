package com.dust.android

import android.view.Surface

object DsKey {
    const val A = 1 shl 0
    const val B = 1 shl 1
    const val SELECT = 1 shl 2
    const val START = 1 shl 3
    const val RIGHT = 1 shl 4
    const val LEFT = 1 shl 5
    const val UP = 1 shl 6
    const val DOWN = 1 shl 7
    const val R = 1 shl 8
    const val L = 1 shl 9
    const val X = 1 shl 16
    const val Y = 1 shl 17
}

enum class TurboMode(val code: Int, val label: String) {
    NORMAL(0, "1x"),
    X2(1, "2x"),
    X3(2, "3x"),
    X4(3, "4x"),
    UNCAPPED(4, "MAX");

    fun next(): TurboMode {
        val all = entries
        return all[(ordinal + 1) % all.size]
    }
}

class NativeCore(configJson: String) {
    private var handle: Long = nativeCreate(configJson)

    val isValid: Boolean
        get() = handle != 0L

    fun loadRom(romFd: Int, savePath: String): Boolean {
        if (handle == 0L) return false
        return nativeLoadRom(handle, romFd, savePath)
    }

    fun setSurface(surface: Surface?) {
        if (handle != 0L) nativeSetSurface(handle, surface)
    }

    fun setInput(keyMask: Int, touchX: Int, touchY: Int, touching: Boolean) {
        if (handle != 0L) nativeSetInput(handle, keyMask, touchX, touchY, touching)
    }

    fun setTurbo(mode: TurboMode) {
        if (handle != 0L) nativeSetTurbo(handle, mode.code)
    }

    fun setThermalStatus(status: Int) {
        if (handle != 0L) nativeSetThermalStatus(handle, status)
    }

    fun setPaused(paused: Boolean) {
        if (handle != 0L) nativeSetPaused(handle, paused)
    }

    fun saveState(path: String): Boolean {
        if (handle == 0L) return false
        return nativeSaveState(handle, path)
    }

    fun loadState(path: String): Boolean {
        if (handle == 0L) return false
        return nativeLoadState(handle, path)
    }

    fun getStats(): FloatArray {
        if (handle == 0L) return floatArrayOf(0f, 0f, 0f)
        return nativeGetStats(handle)
    }

    fun destroy() {
        if (handle != 0L) {
            nativeDestroy(handle)
            handle = 0L
        }
    }

    companion object {
        init {
            System.loadLibrary("dust_android")
        }

        @JvmStatic private external fun nativeCreate(configJson: String): Long
        @JvmStatic private external fun nativeLoadRom(handle: Long, romFd: Int, savePath: String): Boolean
        @JvmStatic private external fun nativeSetSurface(handle: Long, surface: Surface?)
        @JvmStatic private external fun nativeSetInput(handle: Long, keyMask: Int, touchX: Int, touchY: Int, touching: Boolean)
        @JvmStatic private external fun nativeSetTurbo(handle: Long, mode: Int)
        @JvmStatic private external fun nativeSetThermalStatus(handle: Long, status: Int)
        @JvmStatic private external fun nativeSetPaused(handle: Long, paused: Boolean)
        @JvmStatic private external fun nativeSaveState(handle: Long, path: String): Boolean
        @JvmStatic private external fun nativeLoadState(handle: Long, path: String): Boolean
        @JvmStatic private external fun nativeGetStats(handle: Long): FloatArray
        @JvmStatic private external fun nativeDestroy(handle: Long)
    }
}
