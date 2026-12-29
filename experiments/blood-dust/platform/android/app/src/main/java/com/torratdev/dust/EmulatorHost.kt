package com.torratdev.dust

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.RectF
import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioTrack
import android.util.Log
import android.view.SurfaceHolder
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.FileOutputStream
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import java.text.SimpleDateFormat
import java.util.ArrayDeque
import java.util.Date
import java.util.Locale
import java.util.concurrent.CountDownLatch
import java.util.concurrent.ExecutionException
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

/**
 * Minimal Android host for the Blood Dust core.
 *
 * One dedicated emulator thread owns the DustCore handle and all JNI calls.
 * The audio thread only drains a PCM ring into AudioTrack; it never touches JNI.
 */
class EmulatorHost(
    private val rom: ByteArray,
    filesDir: File,
    romName: String
) {
    companion object {
        init {
            // libdust_jni.so has DT_NEEDED libdust_blood_core.so; load core first.
            System.loadLibrary("dust_blood_core")
            System.loadLibrary("dust_jni")
        }

        const val QUICK_SLOT = 0
        private const val MAX_SLOT_ID = 9999
        private const val BATTERY_AUTOSAVE_FRAMES = 60L
        private const val TASK_TIMEOUT_MS = 5000L
        private const val STATE_EXT = ".state"
        private const val TAG = "DustEmulator"
        private const val FRAME_NANOS = 16_666_667L // ~60 Hz
        private const val AUDIO_RING_SAMPLES = 32768
        private const val AUDIO_SCRATCH_SAMPLES = 4096

        private fun sanitizedStem(romName: String): String {
            val base = File(romName).name
            val dot = base.lastIndexOf('.')
            val stem = if (dot > 0) base.substring(0, dot) else base
            val safe = stem.replace(Regex("[^A-Za-z0-9_-]"), "_")
            return if (safe.isEmpty()) "game" else safe
        }

        private fun batteryFileName(romName: String): String = sanitizedStem(romName) + ".sav"
    }

    private val statesDir = File(filesDir, "states")
    private val screenshotsDir = File(filesDir, "screenshots")
    private val romStem = sanitizedStem(romName)
    val batteryPath: String = File(filesDir, batteryFileName(romName)).path
    private val batteryFile = File(batteryPath)
    private val screenshotExecutor = Executors.newSingleThreadExecutor { r ->
        Thread(r, "dust-screenshot").also { it.isDaemon = true }
    }

    private val emulatorLock = Any()
    private val pendingTasks = ArrayDeque<EmulatorTask<*>>()
    private var emulatorAlive = false
    private var batteryKind = NativeCore.BACKUP_NONE
    private var lastBattery: ByteArray? = null

    private val surfaceLock = Any()
    private val dstRect = RectF()
    @Volatile private var surfaceHolder: SurfaceHolder? = null
    @Volatile private var surfaceReady = false
    @Volatile private var surfaceWidth = 0
    @Volatile private var surfaceHeight = 0

    @Volatile private var paused = false
    @Volatile private var running = true
    @Volatile private var audioRunning = true

    // Layout values written by the emulator thread after core creation.
    @Volatile private var screenWidth = 256
    @Volatile private var topHeight = 192
    @Volatile private var screenHeight = 384

    // Latest ARGB framebuffer; only touched on the emulator thread (tasks included).
    private var framePixels: IntArray? = null
    private var frameWidth = 0
    private var frameHeight = 0

    private val inputLock = Any()
    private var inputState = InputState()

    private val audioRing = PcmRing(AUDIO_RING_SAMPLES)
    @Volatile private var audioThread: Thread? = null
    private var worker: Thread? = null

    fun start() {
        if (worker != null) return
        synchronized(emulatorLock) { emulatorAlive = true }
        worker = Thread({ emulatorLoop() }, "dust-emulator").also { it.start() }
    }

    fun onSurfaceCreated(holder: SurfaceHolder) {
        synchronized(surfaceLock) { surfaceHolder = holder }
    }

    fun onSurfaceChanged(width: Int, height: Int) {
        synchronized(surfaceLock) {
            surfaceWidth = width
            surfaceHeight = height
            surfaceReady = surfaceHolder != null && width > 0 && height > 0
        }
    }

    fun onSurfaceDestroyed() {
        // Waits for an in-flight drawFrame() to leave the lock before returning.
        synchronized(surfaceLock) {
            surfaceReady = false
            surfaceHolder = null
        }
    }

    fun setPaused(value: Boolean) {
        paused = value
    }

    fun setButton(bit: Int, down: Boolean) {
        synchronized(inputLock) {
            inputState = if (down) {
                inputState.copy(buttons = inputState.buttons or bit)
            } else {
                inputState.copy(buttons = inputState.buttons and bit.inv())
            }
        }
    }

    fun setAxes(lx: Int, ly: Int, rx: Int, ry: Int) {
        synchronized(inputLock) {
            inputState = inputState.copy(lx = lx, ly = ly, rx = rx, ry = ry)
        }
    }

    fun setTouch(down: Boolean, x: Int, y: Int) {
        synchronized(inputLock) {
            inputState = inputState.copy(touchDown = down, touchX = x, touchY = y)
        }
    }

    private fun inputSnapshot(): InputState = synchronized(inputLock) { inputState }

    /**
     * Maps view coordinates on the bottom screen to DS TSC 12-bit coordinates
     * (x 0..4095, y 0..3071), matching the web shell. Returns null outside the
     * bottom screen or for non-touchscreen (top) areas.
     */
    fun mapTouch(viewWidth: Int, viewHeight: Int, x: Float, y: Float): Pair<Int, Int>? {
        val sw = screenWidth
        val sh = screenHeight
        val topH = topHeight
        val bottomH = sh - topH
        if (viewWidth <= 0 || viewHeight <= 0 || sw <= 0 || bottomH <= 0) return null
        val scale = minOf(viewWidth.toFloat() / sw, viewHeight.toFloat() / sh)
        val dstW = sw * scale
        val dstH = sh * scale
        val left = (viewWidth - dstW) / 2f
        val top = (viewHeight - dstH) / 2f
        val bottomTop = top + topH * scale
        val bottomPx = bottomH * scale
        if (x < left || x >= left + dstW || y < bottomTop || y >= bottomTop + bottomPx) return null
        val tx = (((x - left) / dstW) * 4096f).toInt().coerceIn(0, 4095)
        val ty = (((y - bottomTop) / bottomPx) * 3072f).toInt().coerceIn(0, 3071)
        return tx to ty
    }

    fun destroy() {
        running = false
        audioRunning = false
        synchronized(surfaceLock) {
            surfaceReady = false
            surfaceHolder = null
        }
        synchronized(emulatorLock) { emulatorLock.notifyAll() }
        worker?.join(3000)
        audioThread?.join(1000)
        worker = null
        audioThread = null
        screenshotExecutor.shutdown()
        failPendingTasks("emulator stopped")
    }

    fun saveState(slot: Int): Result<String> {
        val file = try {
            stateFile(slot)
        } catch (t: Throwable) {
            return Result.failure(t)
        }
        return runOnEmulator { core: DustCore -> saveStateOnEmulator(core, slot, file) }
    }

    fun loadState(slot: Int): Result<String> {
        val file = try {
            stateFile(slot)
        } catch (t: Throwable) {
            return Result.failure(t)
        }
        return runOnEmulator { core: DustCore -> loadStateOnEmulator(core, slot, file) }
    }

    fun deleteState(slot: Int): Result<Unit> {
        val file = try {
            stateFile(slot)
        } catch (t: Throwable) {
            return Result.failure(t)
        }
        return runOnEmulator { _: DustCore -> deleteStateOnEmulator(slot, file) }
    }

    fun flushBattery(): Result<Unit> =
        runOnEmulator { core: DustCore -> flushBatteryOnEmulator(core) }

    /**
     * Captures the latest logical framebuffer (layout size, not the scaled
     * SurfaceView) to filesDir/screenshots/<stem>-<timestamp>.png.
     *
     * The emulator thread only copies the IntArray quickly; PNG encoding and
     * the atomic file write run on the dust-screenshot background thread. The
     * caller waits (bounded by TASK_TIMEOUT_MS) for that background result.
     */
    fun captureScreenshot(): Result<String> {
        if (screenshotExecutor.isShutdown) {
            return Result.failure(IllegalStateException("emulator stopped"))
        }
        val snapshot = runOnEmulator { _: DustCore -> copyFramebufferOnEmulator() }
        val copied = snapshot.getOrElse { return Result.failure(it) }
        val file = File(screenshotsDir, screenshotFileName())
        return try {
            val path = screenshotExecutor.submit<String> { encodeScreenshot(copied, file) }
                .get(TASK_TIMEOUT_MS, TimeUnit.MILLISECONDS)
            Result.success(path)
        } catch (t: Throwable) {
            if (t is InterruptedException) Thread.currentThread().interrupt()
            Result.failure((t as? ExecutionException)?.cause ?: t)
        }
    }

    private fun screenshotFileName(): String {
        val stamp = SimpleDateFormat("yyyyMMdd-HHmmss-SSS", Locale.US).format(Date())
        return "$romStem-$stamp.png"
    }

    private fun copyFramebufferOnEmulator(): ScreenshotSnapshot {
        val pixels = framePixels ?: error("framebuffer not ready")
        val w = frameWidth
        val h = frameHeight
        if (w <= 0 || h <= 0 || pixels.size != w * h) {
            error("invalid framebuffer layout ${w}x$h")
        }
        return ScreenshotSnapshot(pixels.copyOf(), w, h)
    }

    private fun encodeScreenshot(snapshot: ScreenshotSnapshot, file: File): String {
        if (!screenshotsDir.isDirectory && !screenshotsDir.mkdirs() && !screenshotsDir.isDirectory) {
            error("cannot create directory: ${screenshotsDir.path}")
        }
        val bitmap = Bitmap.createBitmap(
            snapshot.width,
            snapshot.height,
            Bitmap.Config.ARGB_8888
        )
        val bytes = ByteArrayOutputStream()
        try {
            bitmap.setPixels(
                snapshot.pixels,
                0,
                snapshot.width,
                0,
                0,
                snapshot.width,
                snapshot.height
            )
            if (!bitmap.compress(Bitmap.CompressFormat.PNG, 100, bytes)) {
                error("PNG compress failed")
            }
        } finally {
            bitmap.recycle()
        }
        writeBytesAtomic(file, bytes.toByteArray())
        Log.i(TAG, "screenshot saved: path=${file.path} bytes=${bytes.size()}")
        return file.path
    }

    private fun stateFile(slot: Int): File {
        require(slot in 0..MAX_SLOT_ID) { "slot must be 0..$MAX_SLOT_ID" }
        val name = if (slot == QUICK_SLOT) {
            "quicksave$STATE_EXT"
        } else {
            "slot-$slot$STATE_EXT"
        }
        return File(statesDir, name)
    }

    @Suppress("UNCHECKED_CAST")
    private fun <T> runOnEmulator(block: (DustCore) -> T): Result<T> {
        val task = EmulatorTask(block)
        synchronized(emulatorLock) {
            if (!emulatorAlive) return Result.failure(IllegalStateException("emulator not running"))
            pendingTasks.addLast(task)
            emulatorLock.notifyAll()
        }
        val finished = try {
            task.latch.await(TASK_TIMEOUT_MS, TimeUnit.MILLISECONDS)
        } catch (_: InterruptedException) {
            Thread.currentThread().interrupt()
            false
        }
        if (!finished) return Result.failure(IllegalStateException("emulator request timed out"))
        val error = task.error
        if (error != null) return Result.failure(error)
        return Result.success(task.value as T)
    }

    private fun processPendingTasks(core: DustCore) {
        while (true) {
            val task = synchronized(emulatorLock) { pendingTasks.pollFirst() } ?: return
            task.run(core)
        }
    }

    private fun failPendingTasks(message: String) {
        val remaining = synchronized(emulatorLock) {
            emulatorAlive = false
            val copy = pendingTasks.toList()
            pendingTasks.clear()
            emulatorLock.notifyAll()
            copy
        }
        for (task in remaining) task.cancel(message)
    }

    private fun emulatorLoop() {
        var entered = false
        var core: DustCore? = null
        try {
            val enterRc = NativeCore.threadEnter()
            check(enterRc == 0) { "threadEnter failed: $enterRc" }
            entered = true

            val created = DustCore.create(rom, NativeCore.CONSOLE_DS)
            core = created
            val layout = created.framebufferLayout()
            check(layout.screenCount == 2 && layout.topWidth == layout.bottomWidth) {
                "DS stacked layout only in this skeleton: $layout"
            }
            screenWidth = layout.topWidth
            topHeight = layout.topHeight
            screenHeight = layout.topHeight + layout.bottomHeight
            val pixelCount = created.framebufferSize()
            check(pixelCount == screenWidth * screenHeight) { "framebuffer size mismatch" }

            val fb = IntArray(pixelCount)
            val argb = IntArray(pixelCount)
            framePixels = argb
            frameWidth = screenWidth
            frameHeight = screenHeight
            val bitmap = Bitmap.createBitmap(screenWidth, screenHeight, Bitmap.Config.ARGB_8888)
            val noAudio = ShortArray(0)
            val audioScratch = ShortArray(AUDIO_SCRATCH_SAMPLES)

            runCatching { initializeBattery(created) }
                .onFailure { Log.w(TAG, "battery init failed: ${it.message}") }
            startAudio(created.audioSampleRate(), created.audioChannels())

            var frameCount = 0L
            var nextFrame = System.nanoTime()
            while (running) {
                processPendingTasks(created)
                if (paused || !surfaceReady) {
                    synchronized(emulatorLock) {
                        if (running && pendingTasks.isEmpty()) {
                            try {
                                emulatorLock.wait(10)
                            } catch (_: InterruptedException) {
                                // Re-check running on the next iteration.
                            }
                        }
                    }
                    nextFrame = System.nanoTime()
                    continue
                }
                created.setInput(inputSnapshot())
                val rc = created.runFrame(fb, noAudio)
                if (rc == 1) break // shutdown requested by core
                check(rc == 0) { "runFrame failed: $rc (${NativeCore.lastTrapMessage})" }
                frameCount += 1L
                if (frameCount % BATTERY_AUTOSAVE_FRAMES == 0L) {
                    runCatching { flushBatteryOnEmulator(created) }
                        .onFailure { Log.w(TAG, "battery autosave failed: ${it.message}") }
                }
                processPendingTasks(created)

                pullAudio(created, audioScratch)
                convertPixels(fb, argb)
                bitmap.setPixels(argb, 0, screenWidth, 0, 0, screenWidth, screenHeight)
                drawFrame(bitmap)

                nextFrame += FRAME_NANOS
                val waitNanos = nextFrame - System.nanoTime()
                if (waitNanos > 0) {
                    Thread.sleep(waitNanos / 1_000_000, (waitNanos % 1_000_000).toInt())
                } else if (-waitNanos > 3 * FRAME_NANOS) {
                    nextFrame = System.nanoTime()
                }
            }
        } catch (t: Throwable) {
            Log.e(TAG, "emulator loop stopped", t)
        } finally {
            audioRunning = false
            audioThread?.let { runCatching { it.join(1000) } }
            val activeCore = core
            if (activeCore != null) {
                runCatching { flushBatteryOnEmulator(activeCore) }
                    .onFailure { Log.w(TAG, "final battery flush failed: ${it.message}") }
                runCatching { activeCore.close() }
            }
            failPendingTasks("emulator stopped")
            if (entered) runCatching { NativeCore.threadLeave() }
        }
    }

    private fun initializeBattery(core: DustCore) {
        val kind = core.backupKind()
        if (kind < NativeCore.BACKUP_EEPROM4K || kind > NativeCore.BACKUP_FLASH1M) {
            batteryKind = NativeCore.BACKUP_NONE
            Log.i(TAG, "no battery backup for this ROM (kind=$kind)")
            return
        }
        val setRc = core.setBackup(kind)
        if (setRc != 0) {
            batteryKind = NativeCore.BACKUP_NONE
            Log.w(TAG, "setBackup failed: kind=$kind rc=$setRc (${NativeCore.lastTrapMessage})")
            return
        }
        batteryKind = kind
        val size = core.batterySize()
        if (size <= 0L) {
            Log.w(TAG, "battery size invalid: kind=$kind size=$size")
            batteryKind = NativeCore.BACKUP_NONE
            return
        }
        var restored = false
        if (batteryFile.isFile) {
            val data = try {
                batteryFile.readBytes()
            } catch (t: Throwable) {
                Log.w(TAG, "battery sidecar read failed: ${batteryFile.path}: ${t.message}")
                null
            }
            if (data != null) {
                if (data.size.toLong() != size) {
                    Log.w(
                        TAG,
                        "battery sidecar size mismatch: ${batteryFile.path} " +
                            "has ${data.size} bytes, expected $size"
                    )
                } else {
                    val rc = core.writeBattery(data)
                    if (rc == 0) {
                        lastBattery = data
                        restored = true
                        Log.i(TAG, "battery restored: path=${batteryFile.path} kind=$kind bytes=${data.size}")
                    } else {
                        Log.w(TAG, "writeBattery failed: rc=$rc (${NativeCore.lastTrapMessage})")
                    }
                }
            }
        }
        if (!restored) {
            val current = core.readBattery()
            if (current != null && current.size.toLong() == size) {
                lastBattery = current
            } else {
                Log.w(TAG, "battery snapshot unavailable: kind=$kind size=$size")
            }
        }
    }

    private fun flushBatteryOnEmulator(core: DustCore) {
        val kind = batteryKind
        if (kind < NativeCore.BACKUP_EEPROM4K || kind > NativeCore.BACKUP_FLASH1M) return
        val size = core.batterySize()
        if (size <= 0L) return
        val current = core.readBattery()
        if (current == null) error("battery read failed (expected=$size)")
        if (current.size.toLong() != size) {
            error("battery size mismatch: expected=$size got=${current.size}")
        }
        val previous = lastBattery
        if (previous != null && previous.contentEquals(current)) return
        writeBytesAtomic(batteryFile, current)
        lastBattery = current
        Log.i(TAG, "battery saved: path=${batteryFile.path} kind=$kind bytes=${current.size}")
    }

    private fun saveStateOnEmulator(core: DustCore, slot: Int, file: File): String {
        val state = core.saveState()
        if (state.isEmpty()) error("empty savestate for slot $slot")
        writeBytesAtomic(file, state)
        Log.i(TAG, "savestate saved: slot=$slot path=${file.path} bytes=${state.size}")
        return file.path
    }

    private fun loadStateOnEmulator(core: DustCore, slot: Int, file: File): String {
        if (!file.isFile) error("no savestate in slot $slot")
        val data = file.readBytes()
        if (data.isEmpty()) error("empty savestate in slot $slot: ${file.path}")
        val rc = core.loadState(data)
        if (rc != 0) error("loadState failed: $rc (${NativeCore.lastTrapMessage})")
        Log.i(TAG, "savestate loaded: slot=$slot path=${file.path} bytes=${data.size}")
        return file.path
    }

    private fun deleteStateOnEmulator(slot: Int, file: File) {
        if (!file.isFile) error("no savestate in slot $slot")
        if (!file.delete()) error("failed to delete savestate: ${file.path}")
        Log.i(TAG, "savestate deleted: slot=$slot path=${file.path}")
    }

    private fun writeBytesAtomic(target: File, data: ByteArray) {
        val parent = target.parentFile ?: error("target has no parent directory: ${target.path}")
        if (!parent.isDirectory && !parent.mkdirs() && !parent.isDirectory) {
            error("cannot create directory: ${parent.path}")
        }
        val tmp = File(parent, target.name + ".tmp")
        try {
            FileOutputStream(tmp).use { out ->
                out.write(data)
                out.flush()
                out.fd.sync()
            }
            Files.move(
                tmp.toPath(),
                target.toPath(),
                StandardCopyOption.ATOMIC_MOVE,
                StandardCopyOption.REPLACE_EXISTING
            )
        } catch (t: Throwable) {
            runCatching { if (tmp.exists()) tmp.delete() }
            throw t
        }
    }

    /** Called only on the emulator thread; copies interleaved i16 PCM into the ring. */
    private fun pullAudio(core: DustCore, scratch: ShortArray) {
        if (core.audioSampleCount() <= 0L) return
        val copied = core.readAudio(scratch)
        if (copied > 0) {
            audioRing.push(scratch, minOf(copied, scratch.size))
        }
    }

    /** C ABI pixels are 0xAABBGGRR; Android ARGB_8888 ints are 0xAARRGGBB. */
    private fun convertPixels(src: IntArray, dst: IntArray) {
        for (i in src.indices) {
            val p = src[i]
            dst[i] = (p and 0xFF00FF00.toInt()) or
                ((p and 0xFF) shl 16) or
                ((p ushr 16) and 0xFF)
        }
    }

    private fun drawFrame(bitmap: Bitmap) {
        synchronized(surfaceLock) {
            if (!surfaceReady) return
            val holder = surfaceHolder ?: return
            val canvas: Canvas = try {
                holder.lockCanvas()
            } catch (_: Throwable) {
                null
            } ?: return
            try {
                val w = surfaceWidth
                val h = surfaceHeight
                if (w <= 0 || h <= 0) return
                canvas.drawColor(Color.BLACK)
                val scale = minOf(w.toFloat() / bitmap.width, h.toFloat() / bitmap.height)
                val dw = bitmap.width * scale
                val dh = bitmap.height * scale
                val left = (w - dw) / 2f
                val top = (h - dh) / 2f
                dstRect.set(left, top, left + dw, top + dh)
                canvas.drawBitmap(bitmap, null, dstRect, null)
            } finally {
                try {
                    holder.unlockCanvasAndPost(canvas)
                } catch (_: Throwable) {
                    // Surface went away; the next surfaceChanged will set ready again.
                }
            }
        }
    }

    private fun startAudio(sampleRate: Int, channels: Int) {
        if (sampleRate <= 0 || channels <= 0) return
        val thread = Thread({
            var track: AudioTrack? = null
            try {
                val channelMask = if (channels >= 2) {
                    AudioFormat.CHANNEL_OUT_STEREO
                } else {
                    AudioFormat.CHANNEL_OUT_MONO
                }
                val minBytes = AudioTrack.getMinBufferSize(
                    sampleRate,
                    channelMask,
                    AudioFormat.ENCODING_PCM_16BIT
                )
                val bufferBytes = if (minBytes > 0) maxOf(minBytes, 4096) else 4096
                val built = AudioTrack.Builder()
                    .setAudioAttributes(
                        AudioAttributes.Builder()
                            .setUsage(AudioAttributes.USAGE_GAME)
                            .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
                            .build()
                    )
                    .setAudioFormat(
                        AudioFormat.Builder()
                            .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                            .setSampleRate(sampleRate)
                            .setChannelMask(channelMask)
                            .build()
                    )
                    .setBufferSizeInBytes(bufferBytes)
                    .setTransferMode(AudioTrack.MODE_STREAM)
                    .build()
                track = built
                if (built.state != AudioTrack.STATE_INITIALIZED) {
                    Log.w(TAG, "AudioTrack not initialized (state=${built.state})")
                } else {
                    built.play()
                    val chunk = ShortArray(2048)
                    while (audioRunning) {
                        val n = audioRing.pop(chunk)
                        if (n <= 0) {
                            Thread.sleep(2)
                            continue
                        }
                        val usable = if (channels >= 2) n and 0xFFFE else n
                        if (usable > 0) built.write(chunk, 0, usable)
                    }
                }
            } catch (t: Throwable) {
                Log.w(TAG, "audio output disabled: ${t.message}")
            } finally {
                track?.let { t ->
                    runCatching { t.pause() }
                    runCatching { t.flush() }
                    runCatching { t.release() }
                }
            }
        }, "dust-audio")
        thread.isDaemon = true
        audioThread = thread
        thread.start()
    }
}

private class ScreenshotSnapshot(
    val pixels: IntArray,
    val width: Int,
    val height: Int
)

private class EmulatorTask<T>(private val block: (DustCore) -> T) {
    val latch = CountDownLatch(1)
    @Volatile var value: T? = null
    @Volatile var error: Throwable? = null

    fun run(core: DustCore) {
        try {
            value = block(core)
        } catch (t: Throwable) {
            error = t
        }
        latch.countDown()
    }

    fun cancel(message: String) {
        error = IllegalStateException(message)
        latch.countDown()
    }
}

/** SPSC ring of interleaved i16 audio; push on emulator thread, pop on audio thread. */
private class PcmRing(private val capacity: Int) {
    private val buffer = ShortArray(capacity)
    private var readPos = 0
    private var writePos = 0
    private var count = 0

    @Synchronized
    fun push(src: ShortArray, length: Int) {
        var remaining = minOf(length, src.size)
        var srcPos = 0
        while (remaining > 0 && count < capacity) {
            val chunk = minOf(remaining, capacity - count, capacity - writePos)
            System.arraycopy(src, srcPos, buffer, writePos, chunk)
            writePos = (writePos + chunk) % capacity
            count += chunk
            srcPos += chunk
            remaining -= chunk
        }
    }

    @Synchronized
    fun pop(dst: ShortArray): Int {
        if (count == 0) return 0
        val chunk = minOf(dst.size, count, capacity - readPos)
        System.arraycopy(buffer, readPos, dst, 0, chunk)
        readPos = (readPos + chunk) % capacity
        count -= chunk
        return chunk
    }
}
