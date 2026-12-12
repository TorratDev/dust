package com.dust.android

import android.content.Context
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.PowerManager
import android.view.KeyEvent
import android.view.SurfaceHolder
import android.view.WindowManager
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import com.dust.android.ui.EmulatorScreen
import kotlinx.coroutines.delay

class EmulatorActivity : ComponentActivity() {
    companion object {
        const val EXTRA_ROM_URI = "rom_uri"
        const val EXTRA_ROM_TITLE = "rom_title"
    }

    private var core: NativeCore? = null
    private var gamepadMask: Int = 0
    private var virtualMask: Int = 0
    private var touchX: Int = 0
    private var touchY: Int = 0
    private var touching: Boolean = false
    private var thermalListener: PowerManager.OnThermalStatusChangedListener? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        enableImmersiveMode()

        val uriString = intent.getStringExtra(EXTRA_ROM_URI)
        if (uriString == null) {
            finish()
            return
        }
        val repo = RomRepository(this)
        val settings = repo.loadSettings()
        val native = NativeCore(repo.buildConfigJson(settings))
        if (!native.isValid) {
            Toast.makeText(this, "Failed to initialize native core", Toast.LENGTH_LONG).show()
            finish()
            return
        }
        core = native

        val pfd = try {
            contentResolver.openFileDescriptor(Uri.parse(uriString), "r")
        } catch (_: Exception) {
            null
        }
        if (pfd == null) {
            Toast.makeText(this, "Cannot open ROM file", Toast.LENGTH_LONG).show()
            finish()
            return
        }

        val savePath = repo.saveFileFor(uriString).absolutePath
        val loaded = native.loadRom(pfd.detachFd(), savePath)
        if (!loaded) {
            Toast.makeText(this, "Invalid or unsupported DS ROM", Toast.LENGTH_LONG).show()
            finish()
            return
        }

        val statePath = repo.stateFileFor(uriString, 0).absolutePath

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            val pm = getSystemService(Context.POWER_SERVICE) as PowerManager
            val listener = PowerManager.OnThermalStatusChangedListener { status ->
                core?.setThermalStatus(status)
            }
            pm.addThermalStatusListener(mainExecutor, listener)
            thermalListener = listener
        }

        val surfaceCallback = object : SurfaceHolder.Callback {
            override fun surfaceCreated(holder: SurfaceHolder) {
                core?.setSurface(holder.surface)
            }

            override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) {
                core?.setSurface(holder.surface)
            }

            override fun surfaceDestroyed(holder: SurfaceHolder) {
                core?.setSurface(null)
            }
        }

        setContent {
            MaterialTheme(colorScheme = darkColorScheme()) {
                var turboMode by remember {
                    mutableStateOf(TurboMode.entries.getOrElse(settings.defaultTurboCode) { TurboMode.NORMAL })
                }
                var paused by remember { mutableStateOf(false) }
                var emuFps by remember { mutableStateOf(0f) }
                var dispFps by remember { mutableStateOf(0f) }
                var jitActive by remember { mutableStateOf(false) }
                var tick by remember { mutableIntStateOf(0) }

                LaunchedEffect(Unit) {
                    core?.setTurbo(turboMode)
                    while (true) {
                        delay(500)
                        val stats = core?.getStats()
                        if (stats != null && stats.size >= 3) {
                            emuFps = stats[0]
                            dispFps = stats[1]
                            jitActive = stats[2] > 0.5f
                        }
                        tick++
                    }
                }

                EmulatorScreen(
                    surfaceCallback = surfaceCallback,
                    turboMode = turboMode,
                    paused = paused,
                    showHud = settings.showFps,
                    emuFps = emuFps,
                    dispFps = dispFps,
                    jitActive = jitActive,
                    onVirtualKeysChanged = { mask ->
                        virtualMask = mask
                        pushInput()
                    },
                    onTouchChanged = { x, y, down ->
                        touchX = x
                        touchY = y
                        touching = down
                        pushInput()
                    },
                    onCycleTurbo = {
                        turboMode = turboMode.next()
                        core?.setTurbo(turboMode)
                    },
                    onTogglePause = {
                        paused = !paused
                        core?.setPaused(paused)
                    },
                    onQuickSave = {
                        val ok = core?.saveState(statePath) == true
                        Toast.makeText(this, if (ok) "State saved" else "Save failed", Toast.LENGTH_SHORT).show()
                    },
                    onQuickLoad = {
                        val ok = core?.loadState(statePath) == true
                        Toast.makeText(this, if (ok) "State loaded" else "No saved state", Toast.LENGTH_SHORT).show()
                    },
                    onExit = { finish() }
                )
            }
        }
    }

    private fun pushInput() {
        core?.setInput(gamepadMask or virtualMask, touchX, touchY, touching)
    }

    override fun onKeyDown(keyCode: Int, event: KeyEvent): Boolean {
        val bit = mapKeyCode(keyCode)
        if (bit != 0) {
            gamepadMask = gamepadMask or bit
            pushInput()
            return true
        }
        return super.onKeyDown(keyCode, event)
    }

    override fun onKeyUp(keyCode: Int, event: KeyEvent): Boolean {
        val bit = mapKeyCode(keyCode)
        if (bit != 0) {
            gamepadMask = gamepadMask and bit.inv()
            pushInput()
            return true
        }
        return super.onKeyUp(keyCode, event)
    }

    private fun mapKeyCode(keyCode: Int): Int = when (keyCode) {
        KeyEvent.KEYCODE_BUTTON_A -> DsKey.B
        KeyEvent.KEYCODE_BUTTON_B -> DsKey.A
        KeyEvent.KEYCODE_BUTTON_X -> DsKey.Y
        KeyEvent.KEYCODE_BUTTON_Y -> DsKey.X
        KeyEvent.KEYCODE_BUTTON_L1 -> DsKey.L
        KeyEvent.KEYCODE_BUTTON_R1 -> DsKey.R
        KeyEvent.KEYCODE_BUTTON_START -> DsKey.START
        KeyEvent.KEYCODE_BUTTON_SELECT -> DsKey.SELECT
        KeyEvent.KEYCODE_DPAD_UP -> DsKey.UP
        KeyEvent.KEYCODE_DPAD_DOWN -> DsKey.DOWN
        KeyEvent.KEYCODE_DPAD_LEFT -> DsKey.LEFT
        KeyEvent.KEYCODE_DPAD_RIGHT -> DsKey.RIGHT
        else -> 0
    }

    private fun enableImmersiveMode() {
        WindowCompat.setDecorFitsSystemWindows(window, false)
        WindowInsetsControllerCompat(window, window.decorView).apply {
            hide(WindowInsetsCompat.Type.systemBars())
            systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        }
    }

    override fun onPause() {
        super.onPause()
        core?.setPaused(true)
    }

    override fun onResume() {
        super.onResume()
        core?.setPaused(false)
    }

    override fun onDestroy() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            val pm = getSystemService(Context.POWER_SERVICE) as PowerManager
            thermalListener?.let { pm.removeThermalStatusListener(it) }
        }
        core?.destroy()
        core = null
        super.onDestroy()
    }
}
