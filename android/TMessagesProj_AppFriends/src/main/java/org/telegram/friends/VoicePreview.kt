package org.telegram.friends

import android.graphics.Path
import android.view.HapticFeedbackConstants
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.drawscope.drawIntoCanvas
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.core.graphics.ColorUtils
import org.telegram.ui.Components.CubicBezierInterpolator
import java.io.File
import kotlin.math.abs
import kotlin.math.max
import kotlin.math.min

/**
 * Telegram's stopped recording: a bin, then the waveform to play, to listen from any place and to trim at both ends.
 * Above Send, a microphone goes on recording.
 */
@Composable
internal fun BoxScope.VoicePreview(voice: VoiceInput, file: File, painter: VoicePainter) {
    val context = LocalContext.current
    val view = LocalView.current
    val motion = voice.motion
    var shape by remember(file) { mutableStateOf(VoiceShapes.known(file)) }
    var broken by remember(file) { mutableStateOf(false) }
    LaunchedEffect(file) { if (shape == null) shape = VoiceShapes.of(file).also { broken = it == null } }
    val length = shape?.length ?: 0L
    val current = VoicePlayer.file == file
    val playing = current && VoicePlayer.playing
    LaunchedEffect(playing) { while (playing) withFrameNanos { VoicePlayer.follow() } }
    fun play() {
        if (length > 0) VoicePlayer.toggle(context, file, (voice.from * length).toLong(), (voice.to * length).toLong()) {
            voice.report("This recording can’t be played.")
        }
    }
    val tap by rememberUpdatedState(::play)

    Box(Modifier.align(Alignment.CenterStart).offset(x = 4.dp).size(44.dp).press("Delete recording", voice::delete).drawBehind {
        drawIntoCanvas { painter.bin(it.nativeCanvas, size.width / 2, size.height / 2, 0f, painter.colors.delete) }
    })
    Box(Modifier.align(Alignment.Center).fillMaxWidth().padding(start = 49.dp, end = 57.dp).height(48.dp).cover()
        .semantics {
            contentDescription = (if (playing) "Pause" else "Play") + if (length > 0) ", " + voiceTime(((voice.to - voice.from) * length).toLong()) else ""
            role = Role.Button
            onClick { tap(); true }
        }
        .pointerInput(file, length) {
            if (length <= 0) return@pointerInput
            awaitEachGesture {
                val down = awaitFirstDown()
                down.consume()
                val wide = size.width.toFloat()
                val reach = 22.dp.toPx()
                val least = min(1f, max(1000f / length, 40.dp.toPx() / wide))
                val toFrom = abs(down.position.x - voice.from * wide - 5.dp.toPx())
                val toTo = abs(down.position.x - voice.to * wide + 5.dp.toPx())
                val start = toFrom <= reach && toFrom <= toTo
                val end = !start && toTo <= reach
                val was = if (start) voice.from else voice.to
                var moved = false
                while (true) {
                    val change = awaitPointerEvent().changes.firstOrNull { it.id == down.id } ?: break
                    val dx = change.position.x - down.position.x
                    if (!moved && abs(dx) > viewConfiguration.touchSlop / 2) {
                        moved = true
                        if (start || end) {
                            VoicePlayer.pause()
                            view.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
                        }
                    }
                    if (moved && !voice.busy) when {
                        start -> { voice.from = (was + dx / wide).coerceIn(0f, max(0f, voice.to - least)); motion.trimming = true }
                        end -> { voice.to = (was + dx / wide).coerceIn(min(1f, voice.from + least), 1f); motion.trimming = true }
                        VoicePlayer.file == file -> VoicePlayer.seek(((change.position.x / wide).coerceIn(voice.from, voice.to) * length).toLong())
                    }
                    change.consume()
                    if (!change.pressed) {
                        if (!moved) tap()
                        break
                    }
                }
                motion.trimming = false
            }
        }
        .drawBehind {
            motion.frame
            val p = motion.strip()
            val accent = painter.colors.circle
            val high = 32.dp.toPx()
            val top = (size.height - high) / 2
            // It flows out of the circle, from the right.
            val eased = CubicBezierInterpolator.EASE_BOTH.getInterpolation(p)
            val left = (size.width - high) * (1 - eased)
            val seen = ((p - .35f) / .65f).coerceIn(0f, 1f)
            val dp = 1.dp.toPx()
            drawIntoCanvas { canvas ->
                val c = canvas.nativeCanvas
                val fill = painter.fill
                val from = left + (size.width - left) * voice.from
                val to = left + (size.width - left) * voice.to
                val corner = if (p < 1) (9 + 7 * (1 - eased)) * dp else 9 * dp
                fill.color = accent
                c.drawRoundRect(from, top, to, top + high, corner, corner, fill)
                if (seen <= 0) return@drawIntoCanvas
                // The bars: white where it was played, faint outside of what is kept.
                val inner = 4 * dp
                val count = ((size.width - 2 * inner) / (4 * dp)).toInt()
                val levels = shape?.levels(count)
                val at = if (current && length > 0) VoicePlayer.position / length.toFloat() else 0f
                val middle = top + high / 2
                for (bar in 0 until count) {
                    val x = inner + bar * 4 * dp + dp
                    val place = (x + dp) / size.width
                    val inside = place in voice.from..voice.to
                    val color = when {
                        !inside -> ColorUtils.setAlphaComponent(accent, 90)
                        current && place <= at -> -1
                        else -> ColorUtils.blendARGB(accent, -1, .46f)
                    }
                    fill.color = ColorUtils.setAlphaComponent(color, (android.graphics.Color.alpha(color) * seen).toInt())
                    val half = (2 + 11 * (levels?.get(bar) ?: 0f) / 31) * dp / 2 * if (inside) 1f else .7f
                    if (x >= left) c.drawRoundRect(x, middle - half, x + 2 * dp, middle + half, dp, dp, fill)
                }
                // The two ends to pull.
                val edge = 10 * dp
                val path = Path()
                fill.color = ColorUtils.setAlphaComponent(android.graphics.Color.rgb((accent shr 16 and 255) - 17, (accent shr 8 and 255) - 18,
                    (accent and 255) - 18), (255 * seen).toInt())
                path.addRoundRect(from, top, from + edge, top + high, floatArrayOf(corner, corner, 0f, 0f, 0f, 0f, corner, corner), Path.Direction.CW)
                path.addRoundRect(to - edge, top, to, top + high, floatArrayOf(0f, 0f, corner, corner, corner, corner, 0f, 0f), Path.Direction.CW)
                c.drawPath(path, fill)
                fill.color = ColorUtils.setAlphaComponent(-1, (204 * seen).toInt())
                for (x in listOf(from + edge / 2, to - edge / 2)) c.drawRoundRect(x - .8f * dp, middle - 5 * dp, x + .8f * dp, middle + 5 * dp, dp, dp, fill)
                if (length <= 0) return@drawIntoCanvas
                // Play and the length, in the middle of what is kept.
                val words = voiceTime(if (playing) (VoicePlayer.position - (voice.from * length).toLong()).coerceAtLeast(0) else ((voice.to - voice.from) * length).toLong())
                val text = painter.number
                val long = text.measureText(words)
                val room = to - from - 2 * edge
                val full = 12 * dp + 5 * dp + long + 18 * dp
                val wide = if (room > full + 6 * dp) full else 22 * dp
                val x = (from + to) / 2
                fill.color = ColorUtils.setAlphaComponent(accent, (255 * seen).toInt())
                c.drawRoundRect(x - wide / 2 - 3 * dp, middle - 13 * dp, x + wide / 2 + 3 * dp, middle + 13 * dp, 13 * dp, 13 * dp, fill)
                fill.color = ColorUtils.setAlphaComponent(-1, (56 * seen).toInt())
                c.drawRoundRect(x - wide / 2, middle - 11 * dp, x + wide / 2, middle + 11 * dp, 11 * dp, 11 * dp, fill)
                fill.color = ColorUtils.setAlphaComponent(-1, (255 * seen).toInt())
                val icon = if (wide == full) x - wide / 2 + 9 * dp + 6 * dp else x
                path.rewind()
                if (playing) {
                    path.addRoundRect(icon - 4.5f * dp, middle - 5 * dp, icon - 1.2f * dp, middle + 5 * dp, dp, dp, Path.Direction.CW)
                    path.addRoundRect(icon + 1.2f * dp, middle - 5 * dp, icon + 4.5f * dp, middle + 5 * dp, dp, dp, Path.Direction.CW)
                } else {
                    path.moveTo(icon - 3.5f * dp, middle - 5.5f * dp); path.lineTo(icon + 5.5f * dp, middle); path.lineTo(icon - 3.5f * dp, middle + 5.5f * dp); path.close()
                }
                c.drawPath(path, fill)
                if (wide == full) {
                    text.color = fill.color
                    c.drawText(words, icon + 6 * dp + 5 * dp, painter.middle(text, middle), text)
                }
                // While an end is pulled: what is kept.
                if (motion.trimming) {
                    val range = voiceTime((voice.from * length).toLong()) + " - " + voiceTime((voice.to * length).toLong())
                    painter.range(c, range, x, top - 6 * dp)
                }
            }
        })
    if (!broken && (length == 0L || length < VOICE_LIMIT - 1000)) {
        LockSpot("Continue recording", PREVIEW_MIDDLE, voice::resumeOrAsk)
        Box(Modifier.matchParentSize().drawBehind {
            motion.frame
            val p = motion.strip()
            val down = CubicBezierInterpolator.EASE_BOTH.getInterpolation(min(1f, p / .38f))
            // A held recording that was interrupted had no pill yet.
            val shown = if (motion.locked == 0L) p else 1f
            if (shown > 0) drawIntoCanvas {
                painter.pill(it.nativeCanvas, size.width - 28.dp.toPx(), size.height / 2 + (LOCKED_MIDDLE + (PREVIEW_MIDDLE - LOCKED_MIDDLE) * down - 18).dp.toPx(),
                    36f, shown, locked = 1f, move = 1f, resume = p, now = 0, held = false)
            }
        })
    }
}
