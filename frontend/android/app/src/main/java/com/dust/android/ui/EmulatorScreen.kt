package com.dust.android.ui

import android.annotation.SuppressLint
import android.view.MotionEvent
import android.view.SurfaceHolder
import android.view.SurfaceView
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import com.dust.android.DsKey
import com.dust.android.TurboMode
import kotlin.math.roundToInt

@SuppressLint("ClickableViewAccessibility")
@Composable
fun EmulatorScreen(
    surfaceCallback: SurfaceHolder.Callback,
    turboMode: TurboMode,
    paused: Boolean,
    showHud: Boolean,
    emuFps: Float,
    dispFps: Float,
    jitActive: Boolean,
    onVirtualKeysChanged: (Int) -> Unit,
    onTouchChanged: (Int, Int, Boolean) -> Unit,
    onCycleTurbo: () -> Unit,
    onTogglePause: () -> Unit,
    onQuickSave: () -> Unit,
    onQuickLoad: () -> Unit,
    onExit: () -> Unit,
) {
    var pressedMask by remember { mutableIntStateOf(0) }

    fun updateKey(bit: Int, down: Boolean) {
        val next = if (down) pressedMask or bit else pressedMask and bit.inv()
        if (next != pressedMask) {
            pressedMask = next
            onVirtualKeysChanged(next)
        }
    }

    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(Color.Black)
    ) {
        Column(
            modifier = Modifier.fillMaxSize(),
            horizontalAlignment = Alignment.CenterHorizontally
        ) {
            // Top bar: HUD + Quick actions
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 8.dp, vertical = 6.dp),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                if (showHud) {
                    Text(
                        text = "${emuFps.roundToInt()}e/${dispFps.roundToInt()}d FPS • ${if (jitActive) "JIT" else "INT"}",
                        color = Color(0xFF9BE7FF),
                        fontSize = 11.sp,
                        fontWeight = FontWeight.Medium
                    )
                } else {
                    Spacer(Modifier.width(1.dp))
                }

                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    ActionPill(
                        label = "TURBO ${turboMode.label}",
                        highlight = turboMode != TurboMode.NORMAL,
                        onClick = onCycleTurbo
                    )
                    ActionPill(label = "QS", onClick = onQuickSave)
                    ActionPill(label = "QL", onClick = onQuickLoad)
                    ActionPill(label = if (paused) "PLAY" else "PAUSE", onClick = onTogglePause)
                    ActionPill(label = "EXIT", onClick = onExit)
                }
            }

            // DS Dual-Screen SurfaceView (256x384 = 2:3 aspect ratio)
            Box(
                modifier = Modifier
                    .weight(1f)
                    .fillMaxWidth(),
                contentAlignment = Alignment.Center
            ) {
                AndroidView(
                    modifier = Modifier
                        .fillMaxHeight()
                        .aspectRatio(256f / 384f),
                    factory = { context ->
                        SurfaceView(context).apply {
                            holder.addCallback(surfaceCallback)
                            setOnTouchListener { v, event ->
                                val w = v.width.coerceAtLeast(1)
                                val h = v.height.coerceAtLeast(1)
                                val halfH = h / 2f
                                when (event.actionMasked) {
                                    MotionEvent.ACTION_DOWN,
                                    MotionEvent.ACTION_MOVE -> {
                                        if (event.y >= halfH) {
                                            val nx = ((event.x / w) * 256f).roundToInt().coerceIn(0, 255)
                                            val ny = (((event.y - halfH) / halfH) * 192f).roundToInt().coerceIn(0, 191)
                                            onTouchChanged(nx, ny, true)
                                        } else {
                                            onTouchChanged(0, 0, false)
                                        }
                                    }
                                    MotionEvent.ACTION_UP,
                                    MotionEvent.ACTION_CANCEL -> {
                                        onTouchChanged(0, 0, false)
                                    }
                                }
                                true
                            }
                        }
                    }
                )
            }

            // Virtual Controller Pad
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 14.dp, vertical = 10.dp),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                // Left: L + D-Pad
                Column(horizontalAlignment = Alignment.CenterHorizontally) {
                    PadButton("L", Modifier.size(64.dp, 28.dp)) { down -> updateKey(DsKey.L, down) }
                    Spacer(Modifier.height(6.dp))
                    DPad { bit, down -> updateKey(bit, down) }
                }

                // Center: Select / Start
                Row(
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                    verticalAlignment = Alignment.Bottom
                ) {
                    PadButton("SEL", Modifier.size(48.dp, 28.dp)) { down -> updateKey(DsKey.SELECT, down) }
                    PadButton("STA", Modifier.size(48.dp, 28.dp)) { down -> updateKey(DsKey.START, down) }
                }

                // Right: R + ABXY
                Column(horizontalAlignment = Alignment.CenterHorizontally) {
                    PadButton("R", Modifier.size(64.dp, 28.dp)) { down -> updateKey(DsKey.R, down) }
                    Spacer(Modifier.height(6.dp))
                    AbxyCluster { bit, down -> updateKey(bit, down) }
                }
            }
        }
    }
}

@Composable
private fun ActionPill(
    label: String,
    highlight: Boolean = false,
    onClick: () -> Unit,
) {
    Surface(
        color = if (highlight) Color(0xFF0288D1) else Color(0x55FFFFFF),
        shape = RoundedCornerShape(12.dp),
        modifier = Modifier.pointerInput(onClick) {
            detectTapGestures(onTap = { onClick() })
        }
    ) {
        Text(
            text = label,
            color = Color.White,
            fontSize = 10.sp,
            fontWeight = FontWeight.Bold,
            modifier = Modifier.padding(horizontal = 8.dp, vertical = 4.dp)
        )
    }
}

@Composable
private fun PadButton(
    label: String,
    modifier: Modifier = Modifier,
    circle: Boolean = false,
    onPressChanged: (Boolean) -> Unit,
) {
    val shape = if (circle) CircleShape else RoundedCornerShape(8.dp)
    Box(
        modifier = modifier
            .clip(shape)
            .background(Color(0x33FFFFFF))
            .border(1.dp, Color(0x66FFFFFF), shape)
            .pointerInput(Unit) {
                detectTapGestures(
                    onPress = {
                        onPressChanged(true)
                        tryAwaitRelease()
                        onPressChanged(false)
                    }
                )
            },
        contentAlignment = Alignment.Center
    ) {
        Text(label, color = Color.White, fontSize = 12.sp, fontWeight = FontWeight.Bold)
    }
}

@Composable
private fun DPad(onKey: (Int, Boolean) -> Unit) {
    val btn = Modifier.size(40.dp)
    Column(horizontalAlignment = Alignment.CenterHorizontally) {
        PadButton("▲", btn) { onKey(DsKey.UP, it) }
        Row(horizontalArrangement = Arrangement.spacedBy(32.dp)) {
            PadButton("◀", btn) { onKey(DsKey.LEFT, it) }
            PadButton("▶", btn) { onKey(DsKey.RIGHT, it) }
        }
        PadButton("▼", btn) { onKey(DsKey.DOWN, it) }
    }
}

@Composable
private fun AbxyCluster(onKey: (Int, Boolean) -> Unit) {
    val btn = Modifier.size(42.dp)
    Column(horizontalAlignment = Alignment.CenterHorizontally) {
        PadButton("X", btn, circle = true) { onKey(DsKey.X, it) }
        Row(horizontalArrangement = Arrangement.spacedBy(32.dp)) {
            PadButton("Y", btn, circle = true) { onKey(DsKey.Y, it) }
            PadButton("A", btn, circle = true) { onKey(DsKey.A, it) }
        }
        PadButton("B", btn, circle = true) { onKey(DsKey.B, it) }
    }
}
