package com.torratdev.dust

/**
 * Thin Kotlin binding over c/dust_jni.c (JNI) -> target/dust_core.h (C ABI).
 *
 * The host must load the native libraries before touching this object, e.g.
 * `System.loadLibrary("dust_blood_core")` then `System.loadLibrary("dust_jni")`.
 * All calls for one DustCore handle must be serialized on one thread.
 */
object NativeCore {
    const val CONSOLE_DS: Int = 0
    const val CONSOLE_3DS: Int = 1
    const val CONSOLE_SWITCH: Int = 2

    const val BACKUP_NONE: Int = 0
    const val BACKUP_EEPROM4K: Int = 1
    const val BACKUP_FRAM8K: Int = 2
    const val BACKUP_FRAM64K: Int = 3
    const val BACKUP_FRAM128K: Int = 4
    const val BACKUP_FLASH256K: Int = 5
    const val BACKUP_FLASH512K: Int = 6
    const val BACKUP_FLASH1M: Int = 7

    external fun nativeAbiVersion(): Int
    external fun nativeCreate(consoleKind: Int, rom: ByteArray): Long
    external fun nativeDestroy(handle: Long): Int

    external fun nativeFramebufferLayout(handle: Long, outLayout: IntArray): Int
    external fun nativeFramebufferSize(handle: Long): Int

    external fun nativeSetInput(
        handle: Long,
        buttons: Int,
        lx: Int,
        ly: Int,
        rx: Int,
        ry: Int,
        touchDown: Boolean,
        touchX: Int,
        touchY: Int
    ): Int

    external fun nativeRunFrame(
        handle: Long,
        framebuffer: IntArray,
        audio: ShortArray
    ): Int
    external fun nativeReset(handle: Long): Int

    external fun nativeReadMemory(handle: Long, address: Long, dst: ByteArray): Int
    external fun nativeWriteMemory(handle: Long, address: Long, src: ByteArray): Int

    external fun nativeSaveState(handle: Long): ByteArray?
    external fun nativeLoadState(handle: Long, data: ByteArray): Int

    external fun nativeSetBackup(handle: Long, kind: Int): Int
    external fun nativeBackupKind(handle: Long): Int
    external fun nativeBatterySize(handle: Long): Long
    external fun nativeBatteryRead(handle: Long): ByteArray?
    external fun nativeBatteryWrite(handle: Long, data: ByteArray): Int

    external fun nativeAudioSampleRate(handle: Long): Int
    external fun nativeAudioChannels(handle: Long): Int
    external fun nativeAudioSampleCount(handle: Long): Long
    external fun nativeReadAudio(handle: Long, out: ShortArray): Int

    external fun nativeThreadEnter(): Int
    external fun nativeThreadLeave()
    external fun nativeLastTrapCode(): Int
    external fun nativeLastTrapMessage(): String?

    val abiVersion: Int get() = nativeAbiVersion()
    val lastTrapCode: Int get() = nativeLastTrapCode()
    val lastTrapMessage: String get() = nativeLastTrapMessage() ?: ""

    /** Must be called once on the dedicated emulator thread before other calls. */
    fun threadEnter(): Int = nativeThreadEnter()

    /** Call before the dedicated emulator thread exits. */
    fun threadLeave() = nativeThreadLeave()
}

/**
 * Input snapshot matching dust_common.InputState / dust_core_set_input.
 * `buttons` uses the unified dust_common.BTN_* bits; the host owns the
 * translation from Android key/touch state.
 */
data class InputState(
    val buttons: Int = 0,
    val lx: Int = 0,
    val ly: Int = 0,
    val rx: Int = 0,
    val ry: Int = 0,
    val touchDown: Boolean = false,
    val touchX: Int = 0,
    val touchY: Int = 0
)

/** Screen sizes reported by dust_core_screen_layout. */
data class ScreenLayout(
    val topWidth: Int,
    val topHeight: Int,
    val bottomWidth: Int,
    val bottomHeight: Int,
    val screenCount: Int
) {
    val totalPixels: Int
        get() = topWidth * topHeight +
            if (screenCount >= 2) bottomWidth * bottomHeight else 0
}

/**
 * AutoCloseable wrapper around one native core handle.
 * Framebuffer pixels returned by [nativeRunFrame] are packed RGBA8 as
 * 0xAABBGGRR in little-endian byte order (C ABI FrameBuffer format).
 */
class DustCore private constructor(private val handle: Long) : AutoCloseable {
    private var closed = false

    private fun openHandle(): Long {
        check(!closed) { "DustCore is closed" }
        return handle
    }

    fun framebufferLayout(): ScreenLayout {
        val out = IntArray(5)
        val rc = NativeCore.nativeFramebufferLayout(openHandle(), out)
        check(rc == 0) {
            "nativeFramebufferLayout failed: $rc (${NativeCore.lastTrapMessage})"
        }
        return ScreenLayout(out[0], out[1], out[2], out[3], out[4])
    }

    fun framebufferSize(): Int {
        val size = NativeCore.nativeFramebufferSize(openHandle())
        check(size >= 0) {
            "nativeFramebufferSize failed: $size (${NativeCore.lastTrapMessage})"
        }
        return size
    }

    fun setInput(input: InputState): Int = NativeCore.nativeSetInput(
        openHandle(),
        input.buttons,
        input.lx,
        input.ly,
        input.rx,
        input.ry,
        input.touchDown,
        input.touchX,
        input.touchY
    )

    /**
     * Runs one frame, writing packed RGBA8 pixels into [framebuffer] and
     * interleaved stereo i16 samples into [audio]. Returns 0 running,
     * 1 shutdown, negative error (same as dust_core_run_frame).
     */
    fun runFrame(framebuffer: IntArray, audio: ShortArray = ShortArray(0)): Int =
        NativeCore.nativeRunFrame(openHandle(), framebuffer, audio)

    fun reset(): Int = NativeCore.nativeReset(openHandle())

    fun readMemory(address: Long, dst: ByteArray): Int =
        NativeCore.nativeReadMemory(openHandle(), address, dst)

    fun writeMemory(address: Long, src: ByteArray): Int =
        NativeCore.nativeWriteMemory(openHandle(), address, src)

    fun saveState(): ByteArray =
        NativeCore.nativeSaveState(openHandle())
            ?: error("nativeSaveState failed (${NativeCore.lastTrapMessage})")

    fun loadState(data: ByteArray): Int =
        NativeCore.nativeLoadState(openHandle(), data)

    fun setBackup(kind: Int): Int = NativeCore.nativeSetBackup(openHandle(), kind)
    fun backupKind(): Int = NativeCore.nativeBackupKind(openHandle())
    fun batterySize(): Long = NativeCore.nativeBatterySize(openHandle())

    /** Returns the battery bytes, an empty array when no backup is selected, or null on failure. */
    fun readBattery(): ByteArray? = NativeCore.nativeBatteryRead(openHandle())

    fun writeBattery(data: ByteArray): Int =
        NativeCore.nativeBatteryWrite(openHandle(), data)

    fun audioSampleRate(): Int = NativeCore.nativeAudioSampleRate(openHandle())
    fun audioChannels(): Int = NativeCore.nativeAudioChannels(openHandle())
    fun audioSampleCount(): Long = NativeCore.nativeAudioSampleCount(openHandle())
    fun readAudio(out: ShortArray): Int = NativeCore.nativeReadAudio(openHandle(), out)

    override fun close() {
        if (!closed) {
            closed = true
            NativeCore.nativeDestroy(handle)
        }
    }

    companion object {
        fun create(rom: ByteArray, consoleKind: Int = NativeCore.CONSOLE_DS): DustCore {
            val handle = NativeCore.nativeCreate(consoleKind, rom)
            check(handle != 0L) {
                "nativeCreate failed (trap ${NativeCore.lastTrapCode}): ${NativeCore.lastTrapMessage}"
            }
            return DustCore(handle)
        }
    }
}
