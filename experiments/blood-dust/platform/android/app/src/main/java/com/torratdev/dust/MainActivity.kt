package com.torratdev.dust

import android.app.Activity
import android.graphics.Color
import android.os.Bundle
import android.util.Log
import android.view.Gravity
import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.ViewGroup
import android.view.WindowManager
import android.widget.Button
import android.widget.FrameLayout
import android.widget.TextView
import android.widget.Toast
import kotlin.math.abs

// Unified dust_common.BTN_* bits (not the legacy DS key-register order).
private const val BTN_A = 1 shl 0
private const val BTN_B = 1 shl 1
private const val BTN_X = 1 shl 2
private const val BTN_Y = 1 shl 3
private const val BTN_L = 1 shl 4
private const val BTN_R = 1 shl 5
private const val BTN_ZL = 1 shl 6
private const val BTN_ZR = 1 shl 7
private const val BTN_UP = 1 shl 8
private const val BTN_DOWN = 1 shl 9
private const val BTN_LEFT = 1 shl 10
private const val BTN_RIGHT = 1 shl 11
private const val BTN_START = 1 shl 12
private const val BTN_SELECT = 1 shl 13
private const val TAG = "DustMain"

private data class LoadedRom(val bytes: ByteArray, val name: String)

class MainActivity : Activity() {
    private var host: EmulatorHost? = null
    private var statusView: TextView? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)

        val rom = loadRom()
        if (rom == null) {
            Toast.makeText(
                this,
                "Missing ROM: put it at assets/game.nds or pass \"rom\" extra",
                Toast.LENGTH_LONG
            ).show()
            finish()
            return
        }

        val emulator = EmulatorHost(rom.bytes, filesDir, rom.name)
        host = emulator
        val surfaceView = SurfaceView(this)
        surfaceView.holder.addCallback(object : SurfaceHolder.Callback {
            override fun surfaceCreated(holder: SurfaceHolder) {
                emulator.onSurfaceCreated(holder)
            }

            override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) {
                emulator.onSurfaceChanged(width, height)
            }

            override fun surfaceDestroyed(holder: SurfaceHolder) {
                emulator.onSurfaceDestroyed()
            }
        })
        surfaceView.setOnTouchListener { v, event ->
            when (event.actionMasked) {
                MotionEvent.ACTION_DOWN, MotionEvent.ACTION_MOVE -> {
                    val mapped = emulator.mapTouch(v.width, v.height, event.x, event.y)
                    if (mapped != null) {
                        emulator.setTouch(true, mapped.first, mapped.second)
                    } else {
                        emulator.setTouch(false, 0, 0)
                    }
                }
                MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                    emulator.setTouch(false, 0, 0)
                }
            }
            true
        }
        val root = FrameLayout(this)
        root.addView(
            surfaceView,
            FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT
            )
        )
        val status = TextView(this)
        status.setTextColor(Color.WHITE)
        status.setBackgroundColor(0x99000000.toInt())
        status.setPadding(12, 6, 12, 6)
        status.text = "Vol+ save / Vol- load / Shot PNG"
        root.addView(
            status,
            FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT,
                ViewGroup.LayoutParams.WRAP_CONTENT,
                Gravity.TOP or Gravity.START
            )
        )
        statusView = status
        val shotButton = Button(this)
        shotButton.text = "Shot"
        shotButton.contentDescription = "Capture screenshot"
        shotButton.isFocusable = false
        shotButton.setOnClickListener { captureScreenshot() }
        root.addView(
            shotButton,
            FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT,
                ViewGroup.LayoutParams.WRAP_CONTENT,
                Gravity.TOP or Gravity.END
            )
        )
        setContentView(root)
        emulator.start()
    }

    private fun setStatus(message: String) {
        statusView?.text = message
    }

    private fun quickSave() {
        val emulator = host ?: return
        val result = emulator.saveState(EmulatorHost.QUICK_SLOT)
        val path = result.getOrNull()
        if (path != null) {
            setStatus("Saved slot ${EmulatorHost.QUICK_SLOT}: ${java.io.File(path).name}")
        } else {
            val err = result.exceptionOrNull()
            Log.w(TAG, "quick save failed", err)
            setStatus("Save failed: ${err?.message ?: "error"}")
        }
    }

    private fun quickLoad() {
        val emulator = host ?: return
        val result = emulator.loadState(EmulatorHost.QUICK_SLOT)
        val path = result.getOrNull()
        if (path != null) {
            setStatus("Loaded slot ${EmulatorHost.QUICK_SLOT}: ${java.io.File(path).name}")
        } else {
            val err = result.exceptionOrNull()
            Log.w(TAG, "quick load failed", err)
            setStatus("Load failed: ${err?.message ?: "error"}")
        }
    }

    private fun captureScreenshot() {
        val emulator = host ?: return
        val result = emulator.captureScreenshot()
        val path = result.getOrNull()
        if (path != null) {
            setStatus("Screenshot: $path")
        } else {
            val err = result.exceptionOrNull()
            Log.w(TAG, "screenshot failed", err)
            setStatus("Screenshot failed: ${err?.message ?: "error"}")
        }
    }

    override fun onResume() {
        super.onResume()
        host?.setPaused(false)
    }

    override fun onPause() {
        host?.setPaused(true)
        val flush = host?.flushBattery()
        val flushError = flush?.exceptionOrNull()
        if (flushError != null) {
            Log.w(TAG, "battery flush on pause failed", flushError)
        }
        super.onPause()
    }

    override fun onDestroy() {
        host?.destroy()
        host = null
        super.onDestroy()
    }

    override fun onKeyDown(keyCode: Int, event: KeyEvent): Boolean {
        if (keyCode == KeyEvent.KEYCODE_VOLUME_UP || keyCode == KeyEvent.KEYCODE_VOLUME_DOWN) {
            if (!event.repeat) {
                if (keyCode == KeyEvent.KEYCODE_VOLUME_UP) quickSave() else quickLoad()
            }
            return true
        }
        val bit = keyBit(keyCode)
        if (bit != 0) {
            host?.setButton(bit, true)
            return true
        }
        return super.onKeyDown(keyCode, event)
    }

    override fun onKeyUp(keyCode: Int, event: KeyEvent): Boolean {
        if (keyCode == KeyEvent.KEYCODE_VOLUME_UP || keyCode == KeyEvent.KEYCODE_VOLUME_DOWN) {
            return true
        }
        val bit = keyBit(keyCode)
        if (bit != 0) {
            host?.setButton(bit, false)
            return true
        }
        return super.onKeyUp(keyCode, event)
    }

    override fun onGenericMotionEvent(event: MotionEvent): Boolean {
        if (event.action == MotionEvent.ACTION_MOVE &&
            (event.source and InputDevice.SOURCE_JOYSTICK) == InputDevice.SOURCE_JOYSTICK
        ) {
            host?.setAxes(
                axisToI16(event.getAxisValue(MotionEvent.AXIS_X)),
                axisToI16(event.getAxisValue(MotionEvent.AXIS_Y)),
                axisToI16(event.getAxisValue(MotionEvent.AXIS_RX)),
                axisToI16(event.getAxisValue(MotionEvent.AXIS_RY))
            )
            return true
        }
        return super.onGenericMotionEvent(event)
    }

    private fun loadRom(): LoadedRom? {
        val path = intent?.getStringExtra("rom")
        if (!path.isNullOrBlank()) {
            try {
                val file = java.io.File(path)
                if (file.isFile) {
                    val bytes = file.readBytes()
                    if (bytes.isNotEmpty()) return LoadedRom(bytes, file.name)
                }
            } catch (_: Throwable) {
                // Fall through to the bundled asset.
            }
        }
        return try {
            assets.open("game.nds").use { input ->
                val bytes = input.readBytes()
                if (bytes.isNotEmpty()) LoadedRom(bytes, "game.nds") else null
            }
        } catch (_: Throwable) {
            null
        }
    }

    private fun keyBit(keyCode: Int): Int = when (keyCode) {
        KeyEvent.KEYCODE_X, KeyEvent.KEYCODE_BUTTON_A -> BTN_A
        KeyEvent.KEYCODE_Z, KeyEvent.KEYCODE_BUTTON_B -> BTN_B
        KeyEvent.KEYCODE_S, KeyEvent.KEYCODE_BUTTON_X -> BTN_X
        KeyEvent.KEYCODE_A, KeyEvent.KEYCODE_BUTTON_Y -> BTN_Y
        KeyEvent.KEYCODE_Q, KeyEvent.KEYCODE_BUTTON_L1 -> BTN_L
        KeyEvent.KEYCODE_W, KeyEvent.KEYCODE_BUTTON_R1 -> BTN_R
        KeyEvent.KEYCODE_BUTTON_L2 -> BTN_ZL
        KeyEvent.KEYCODE_BUTTON_R2 -> BTN_ZR
        KeyEvent.KEYCODE_DPAD_UP -> BTN_UP
        KeyEvent.KEYCODE_DPAD_DOWN -> BTN_DOWN
        KeyEvent.KEYCODE_DPAD_LEFT -> BTN_LEFT
        KeyEvent.KEYCODE_DPAD_RIGHT -> BTN_RIGHT
        KeyEvent.KEYCODE_ENTER,
        KeyEvent.KEYCODE_SPACE,
        KeyEvent.KEYCODE_BUTTON_START -> BTN_START
        KeyEvent.KEYCODE_TAB, KeyEvent.KEYCODE_BUTTON_SELECT -> BTN_SELECT
        else -> 0
    }

    private fun axisToI16(value: Float): Int {
        if (!value.isFinite()) return 0
        val v = value.coerceIn(-1f, 1f)
        if (abs(v) < 0.25f) return 0
        val scaled = (abs(v) - 0.25f) / 0.75f * 32768f
        val signed = if (v < 0f) -scaled else scaled
        return signed.toInt().coerceIn(-32768, 32767)
    }
}
