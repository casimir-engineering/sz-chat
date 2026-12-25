package org.telegram.friends

import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Path
import android.graphics.PorterDuff
import android.graphics.PorterDuffColorFilter
import android.graphics.RectF
import android.graphics.Typeface
import android.view.animation.DecelerateInterpolator
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalContext
import androidx.core.graphics.ColorUtils
import org.telegram.ui.Components.BlobDrawable
import org.telegram.ui.Components.CubicBezierInterpolator
import org.telegram.ui.Components.Stardust
import java.util.Locale
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.max
import kotlin.math.min
import kotlin.math.sin
import kotlin.math.sqrt
import kotlin.random.Random

// Above the middle of the button, in dp.
internal const val LOCKED_MIDDLE = -78f
internal const val PREVIEW_MIDDLE = -54f

private fun lerp(a: Float, b: Float, t: Float) = a + (b - a) * t
private fun part(t: Float) = t.coerceIn(0f, 1f)
private val both = CubicBezierInterpolator.EASE_BOTH
private val quint = CubicBezierInterpolator.EASE_OUT_QUINT

/** Where everything is while recording, and on the way in and out. Lengths in pixels. */
internal class VoiceMotion(private val density: Float) {
    enum class Exit { SEND, CANCEL, STOP, SHORT, DELETE }

    private fun dp(value: Float) = value * density
    /** The time of the frame being drawn. Reading it while drawing draws again with the next one. */
    var frame by mutableLongStateOf(0L)
    /** Until when something still moves. */
    var until by mutableLongStateOf(0L)
        private set
    var width = 0f
    /** An end of the preview is being pulled. */
    var trimming by mutableStateOf(false)
    var lastTime = 0L
    val toLock = dp(57f)

    var started = 0L; private set
    var left = 0L; private set
    var exit: Exit? = null; private set
    var locked = 0L; private set
    var hinted = 0L; private set
    var showLock = false; private set
    var showPause = false; private set
    /** 1 where the finger came down, 0 where it cancels. */
    var slide = 1f; private set
    var dx = 0f; private set
    var up = 0f; private set
    private var upAtLock = 0f
    private var dxAtLock = 0f

    fun enter(now: Long, isLocked: Boolean, again: Boolean, showLock: Boolean) {
        started = now; left = 0; exit = null; hinted = 0
        slide = 1f; dx = 0f; up = 0f; upAtLock = 0f; dxAtLock = 0f
        locked = if (isLocked) now - (if (again) 1000 else 0) else 0
        this.showLock = showLock
        showPause = false
        frame = now
    }

    fun drag(x: Float, y: Float) {
        dx = min(0f, x)
        slide = part(1 + dx / min(width * .35f, dp(140f)))
        // A still finger trembles.
        up = part((-y - dp(5f)) / (toLock - dp(5f))) * toLock
    }

    fun lock(now: Long, showPause: Boolean) {
        locked = now; upAtLock = up; dxAtLock = dx
        this.showPause = showPause
    }

    fun leave(now: Long, how: Exit) {
        if (how == Exit.DELETE) { started = 0; locked = 0; slide = 1f; dx = 0f }
        left = now; exit = how
        until = now + when (how) { Exit.SEND -> 460; Exit.CANCEL, Exit.DELETE -> 1300; Exit.STOP -> 600; Exit.SHORT -> 260 }
        frame = now
    }

    fun hint(now: Long) {
        hinted = now
        until = max(until, now + 2300)
        frame = now
    }

    private fun since(at: Long) = (frame - at).coerceAtLeast(0).toFloat()
    val out get() = if (left == 0L) 0f else since(left)
    fun seen() = started != 0L && (left == 0L || frame < until) || frame < until

    /** How much of the recording's own row is shown instead of the field. */
    fun panel(): Float {
        frame
        val shown = if (started == 0L) 0f else part(since(started) / 150)
        return when (exit) {
            null -> shown
            Exit.SEND -> shown * (1 - part((out - 150) / 300))
            Exit.CANCEL -> shown * (1 - part((out - 800) / 250))
            Exit.DELETE -> 1 - part((out - 700) / 200)
            Exit.SHORT, Exit.STOP -> shown * (1 - part(out / 200))
        }
    }
    /** The words and the time, which go sooner. */
    fun words() = if (started == 0L) 0f else part(since(started) / 150) * (if (left == 0L) 1f else 1 - part(out / 150))
    /** The size of the resting button, which the circle stands in for. */
    fun button(): Float {
        frame
        if (started == 0L) return 1f
        return when (exit) {
            null -> 0f
            Exit.SEND -> part((out - 300) / 150)
            Exit.CANCEL -> part((out - 250) / 200)
            Exit.SHORT -> if (out < 150) 0f else 1f
            Exit.STOP -> if (out < 400) 0f else 1f
            Exit.DELETE -> 1f
        }
    }
    /** The way from the circle to the preview, 0..1. */
    fun strip() = if (exit != Exit.STOP) 1f else part(out / 560)

    fun appear() = part(since(started) / 300)
    /** 1 when it goes on by itself. */
    fun lockedBy() = if (locked == 0L) 0f else quint.getInterpolation(part(since(locked) / 250))
    /** After locking, the pill comes back down. */
    fun lift() = if (locked == 0L) up else upAtLock * (1 - quint.getInterpolation(part((since(locked) - 100) / 350)))
    fun shift() = if (locked == 0L) dx else dxAtLock * (1 - quint.getInterpolation(part(since(locked) / 250)))
    fun slideNow() = if (locked == 0L) slide else lerp(slide, 1f, part(since(locked) / 200))
    fun since(at: Long, delay: Int, over: Int) = part((since(at) - delay) / over)
}

internal class VoiceColors(val circle: Int, val send: Int, val dot: Int, val time: Int, val gray: Int, val cancel: Int, val delete: Int,
                           val lock: Int, val pill: Int, val pillShadow: Int, val dark: Boolean)

@Composable
internal fun rememberVoicePainter(): VoicePainter {
    val context = LocalContext.current
    val dark = LocalAppearance.current.dark
    val colors = VoiceColors(
        circle = telegramColor("chat_messagePanelVoiceBackground", 0xFF379BE7.toInt()).toArgb(),
        send = telegramColor("chat_messagePanelSend", 0xFF229AF0.toInt()).toArgb(),
        dot = telegramColor("chat_recordedVoiceDot", 0xFFDA564D.toInt()).toArgb(),
        time = telegramColor("windowBackgroundWhiteBlackText", 0xFF222222.toInt(), -1).toArgb(),
        gray = telegramColor("chat_recordTime", 0xFF8E959B.toInt()).toArgb(),
        cancel = telegramColor("chat_recordVoiceCancel", 0xFF3A95D4.toInt()).toArgb(),
        delete = telegramColor("chat_messagePanelVoiceDelete", 0xFF737373.toInt(), -1).toArgb(),
        lock = telegramColor("chat_messagePanelVoiceLock", 0xFFA4A4A4.toInt(), -1).toArgb(),
        pill = telegramColor("chat_messagePanelVoiceLockBackground", -1, 0xFF212122.toInt()).toArgb(),
        pillShadow = telegramColor("chat_messagePanelVoiceLockShadow", 0xFF000000.toInt(), 0).toArgb(), dark = dark)
    return remember(dark, context) { VoicePainter(context, colors) }
}

internal class VoicePainter(context: Context, val colors: VoiceColors) {
    private val density = context.resources.displayMetrics.density
    fun dp(value: Float) = value * density
    val fill = Paint(Paint.ANTI_ALIAS_FLAG)
    private val line = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE; strokeCap = Paint.Cap.ROUND; strokeJoin = Paint.Join.ROUND
    }
    private val bold = Typeface.create(Typeface.DEFAULT, 600, false)
    val number = Paint(Paint.ANTI_ALIAS_FLAG).apply { textSize = dp(14f); typeface = bold; fontFeatureSettings = "tnum" }
    private val slideText = Paint(Paint.ANTI_ALIAS_FLAG).apply { textSize = dp(15f) }
    private val cancelText = Paint(Paint.ANTI_ALIAS_FLAG).apply { textSize = dp(15f); typeface = bold }
    private val tipText = Paint(Paint.ANTI_ALIAS_FLAG).apply { textSize = dp(14f); color = -1 }
    private val microphone = context.getDrawable(R.drawable.input_mic)!!.mutate()
    private val plane = context.getDrawable(R.drawable.send_plane_24)!!.mutate()
    private val shadow = context.getDrawable(R.drawable.lock_round_shadow)!!.mutate().apply { colorFilter = PorterDuffColorFilter(colors.pillShadow, PorterDuff.Mode.MULTIPLY) }
    private val path = Path()
    private val rect = RectF()
    private val decelerate = DecelerateInterpolator()

    private val tiny = BlobDrawable(11, -1).apply { minRadius = dp(47f); maxRadius = dp(47f) + dp(15f) * BlobDrawable.FORM_SMALL_MAX; generateBlob() }
    private val big = BlobDrawable(12, -1).apply { minRadius = dp(50f); maxRadius = dp(50f) + dp(12f) * BlobDrawable.FORM_BIG_MAX; generateBlob() }
    private var dust: Stardust? = null
    private var dustFor = 0L
    private var amplitude = 0f
    private var drawn = 0L
    private var radius = 0f

    // The time rolls when a second is over.
    private var oldTime = ""
    private var rollFrom = ""
    private var rollAt = 0L

    private fun alpha(color: Int, by: Float) = ColorUtils.setAlphaComponent(color, (android.graphics.Color.alpha(color) * part(by)).toInt())
    fun middle(paint: Paint, y: Float) = y - (paint.ascent() + paint.descent()) / 2

    private fun grown(scale: Float) = when {
        scale <= .5f -> scale / .5f
        scale <= .75f -> 1 - (scale - .5f) / .25f * .1f
        else -> .9f + (scale - .75f) / .25f * .1f
    }

    fun recording(c: Canvas, w: Float, h: Float, voice: VoiceInput) {
        val m = voice.motion
        val now = m.frame
        val dt = (now - drawn).coerceIn(0, 50).toFloat()
        drawn = now
        val y = h / 2
        val restX = w - dp(28f)
        val exit = m.exit
        val wordsBy = m.words()
        val target = if (exit == null) voice.loudness else 0f
        // The circle follows the voice, softly.
        val step = (target - amplitude) / (100 + 500 * .55f) * dt * 3
        amplitude = part(if (kotlin.math.abs(step) > kotlin.math.abs(target - amplitude)) target else amplitude + step)

        if (m.started != 0L) {
            words(c, w, y, voice, wordsBy, now)
            if (exit == VoiceMotion.Exit.CANCEL) bin(c, dp(27f), y, m.out, alpha(0xFF8E959B.toInt(), part(m.out / 150) * (1 - part((m.out - 800) / 150))))
            else dot(c, dp(27f), y, now, wordsBy)
        } else if (exit == VoiceMotion.Exit.DELETE) bin(c, dp(26f), y, m.out, alpha(colors.delete, 1 - part((m.out - 650) / 150)))

        // The circle.
        if (m.started != 0L) {
            val slide = m.slideNow()
            var r = (dp(41f) + dp(30f) * amplitude) * grown(decelerate.getInterpolation(m.appear())) * (.7f + .3f * slide)
            var x = restX + m.shift()
            val cy = y - m.lift()
            var seen = 1f
            var waves = decelerate.getInterpolation(m.appear()) * (if (slide > .7f) 1f else slide / .7f)
            var color = colors.circle
            when (exit) {
                null -> radius = r
                VoiceMotion.Exit.SEND -> {
                    val p = part(m.out / 360)
                    r = (radius + dp(16f) * both.getInterpolation(part(p / .6f))) * (1 - both.getInterpolation(part((p - .6f) / .4f)))
                    waves *= 1 - part(p / .6f)
                }
                VoiceMotion.Exit.CANCEL -> { seen = 1 - part((m.out - 30) / 90); r = radius; waves *= seen }
                VoiceMotion.Exit.SHORT -> {
                    val p = both.getInterpolation(part(m.out / 150))
                    r = lerp(radius, dp(22f), p); x = lerp(x, restX, p); waves *= 1 - p
                    color = ColorUtils.blendARGB(color, colors.send, p)
                    seen = if (m.out < 150) 1f else 0f
                }
                VoiceMotion.Exit.STOP -> {
                    val p = part(m.out / (560 * .62f))
                    val eased = if (p < .5f) 4 * p * p * p else 1 - (-2 * p + 2).let { it * it * it } / 2
                    r = lerp(radius, dp(22f), eased); x = lerp(x, restX, eased); waves *= 1 - part(p * 2)
                    color = ColorUtils.blendARGB(color, colors.send, eased)
                    seen = if (m.out < 400) 1f else 0f
                }
                VoiceMotion.Exit.DELETE -> seen = 0f
            }
            if (exit == VoiceMotion.Exit.CANCEL) dust(c, x, cy, radius, dp(27f), y, m)
            if (seen > 0) {
                big.update(amplitude, 1.01f)
                tiny.update(amplitude, 1.02f)
                if (waves > 0) {
                    fill.color = alpha(colors.circle, .30f * waves)
                    val scale = grown(m.appear()) * (.7f + .3f * slide)
                    c.save(); (scale * (BlobDrawable.SCALE_BIG_MIN + 1.4f * amplitude)).let { c.scale(it, it, x, cy) }
                    big.draw(x, cy, c, fill); c.restore()
                    fill.color = alpha(colors.circle, .15f * waves)
                    c.save(); (scale * (BlobDrawable.SCALE_SMALL_MIN + 1.4f * amplitude)).let { c.scale(it, it, x, cy) }
                    tiny.draw(x, cy, c, fill); c.restore()
                }
                fill.color = alpha(color, seen)
                c.drawCircle(x, cy, r, fill)
                val sending = when { exit == VoiceMotion.Exit.SEND || exit == VoiceMotion.Exit.STOP -> 1f; m.locked == 0L -> 0f; else -> m.since(m.locked, 0, 150) }
                val fits = part(r / dp(22f))
                if (sending < 1) icon(c, microphone, x, cy, 24f * (1 - sending * .5f) * fits, -1, (1 - sending) * seen)
                if (sending > 0) icon(c, plane, x, cy, 24f * (.5f + .5f * sending) * fits * (1 + .1f * part((r - dp(22f)) / dp(22f))), -1, sending * seen)
            }
        }

        // The lock over it.
        if (m.started != 0L && exit != VoiceMotion.Exit.STOP) {
            val shown = part((m.slideNow() - .65f) / .1f).let { it * it * (3 - 2 * it) } * grown(m.appear()) * (if (exit == null) 1f else 1 - part(m.out / 150))
            val move = 1 - part(m.lift() / m.toLock)
            val by = m.lockedBy()
            val top = y - dp(110f) - m.lift() + dp(14f) * lerp(-move, move, by) + dp(72f) * (1 - shown)
            val size = lerp(36f + 28 * move, 36f, by)
            if (shown > .01f) pill(c, restX, top, size, shown, locked = by, move = move, resume = 0f, now = now, held = m.locked == 0L)
            if (m.locked == 0L && m.showLock) {
                val tip = m.since(m.started, 200 + 300, 150) * shown * part((move - .6f) / .2f)
                tip(c, "Slide up to lock recording", restX - dp(26f), top + dp(size) / 2, tip, side = true)
            }
            if (m.locked != 0L && m.showPause) {
                val tip = m.since(m.locked, 700, 150) * (1 - m.since(m.locked, 4000, 150)) * shown
                tip(c, "Pause to trim or replay", restX - dp(26f), top + dp(size) / 2, tip, side = true)
            }
        }
        if (m.hinted != 0L) tip(c, "Hold to record audio.", restX, y - dp(28f), m.since(m.hinted, 0, 150) * (1 - m.since(m.hinted, 2100, 150)), side = false)
    }

    private fun icon(c: Canvas, what: android.graphics.drawable.Drawable, x: Float, y: Float, size: Float, color: Int, by: Float) {
        val half = dp(size) / 2
        what.setTint(color)
        what.alpha = (255 * part(by)).toInt()
        what.setBounds((x - half).toInt(), (y - half).toInt(), (x + half).toInt(), (y + half).toInt())
        what.draw(c)
    }

    private fun dot(c: Canvas, x: Float, y: Float, now: Long, by: Float) {
        if (by <= 0) return
        val beat = (.5 + .5 * cos(now % 1300 / 1300.0 * 2 * PI)).toFloat()
        fill.color = alpha(colors.dot, .16f * beat * by)
        c.drawCircle(x, y, dp(5f) * lerp(1.35f, 1.75f, beat), fill)
        fill.color = alpha(colors.dot, lerp(.6f, 1f, beat) * by)
        c.drawCircle(x, y, dp(5f) * lerp(.85f, 1f, beat), fill)
    }

    private fun timeOf(ms: Long) = String.format(Locale.ROOT, "%d:%02d,%02d", ms / 60000, ms / 1000 % 60, ms % 1000 / 10)

    private fun words(c: Canvas, w: Float, y: Float, voice: VoiceInput, by: Float, now: Long) {
        val m = voice.motion
        val leaving = m.exit != null
        // The time, in from the right, and out further to the right once it is sent.
        val time = timeOf(voice.elapsed)
        if (oldTime.length == time.length && oldTime[time.length - 4] != time[time.length - 4]) { rollFrom = oldTime; rollAt = now }
        oldTime = time
        val roll = 1 - part((now - rollAt) / 116f)
        val left = dp(47f) + (if (leaving) dp(if (m.exit == VoiceMotion.Exit.SEND) 40f else 0f) * (1 - by) else dp(20f) * (1 - by))
        val base = middle(number, y)
        var x = left
        for (i in time.indices) {
            val rolls = roll > 0 && i < time.length - 2 && rollFrom.length == time.length && rollFrom[i] != time[i]
            val wide = number.measureText(time, i, i + 1)
            if (rolls) {
                number.color = alpha(colors.time, (1 - roll) * by)
                c.drawText(time, i, i + 1, x, base - dp(15f) * roll, number)
                number.color = alpha(colors.time, roll * by)
                c.drawText(rollFrom, i, i + 1, x, base + dp(15f) * (1 - roll), number)
            } else {
                number.color = alpha(colors.time, by)
                c.drawText(time, i, i + 1, x, base, number)
            }
            x += wide
        }
        // "Slide to cancel" turns into "Cancel".
        val slide = m.slideNow()
        val toCancel = if (m.locked == 0L) 0f else m.since(m.locked, 0, 200)
        val all = "Slide to cancel"
        val word = "Cancel"
        val offset = slideText.measureText("Slide to ")
        val slideX = (w - slideText.measureText(all)) / 2 + dp(5f)
        val cancelX = (w - cancelText.measureText(word)) / 2
        val turn = now % 2000 / 2000f
        val wave = if (turn < .5f) -1 + 4 * turn else 3 - 4 * turn
        val sway = if (slide > .8f) -dp(6f) * wave else 0f
        val textX = slideX + sway * (1 - toCancel) * slide - (slideX + offset - cancelX) * toCancel + dp(16f) * (1 - toCancel)
        c.save()
        c.clipRect(x + dp(4f), y - dp(24f), w, y + dp(24f))
        if (toCancel < 1) {
            val at = textX - w / 4 * (1 - slide) + m.shift() * .3f
            slideText.color = alpha(colors.gray, (1 - toCancel) * slide * by)
            c.drawText(all, at, middle(slideText, y), slideText)
            line.color = slideText.color
            line.strokeWidth = dp(1.6f)
            path.rewind()
            path.moveTo(at - dp(10f) + dp(4f), y - dp(5f)); path.lineTo(at - dp(10f), y); path.lineTo(at - dp(10f) + dp(4f), y + dp(5f))
            c.drawPath(path, line)
        }
        c.restore()
        if (toCancel > 0) {
            cancelText.color = alpha(colors.cancel, toCancel * by)
            c.drawText(word, textX + offset, middle(cancelText, y), cancelText)
        }
    }

    /** The lock, which becomes pause, which becomes a microphone to go on. */
    fun pill(c: Canvas, x: Float, top: Float, height: Float, shown: Float, locked: Float, move: Float, resume: Float, now: Long, held: Boolean) {
        val size = dp(height)
        c.save()
        c.scale(shown, shown, x, top + size / 2)
        rect.set(x - dp(18f), top, x + dp(18f), top + size)
        shadow.setBounds((rect.left - dp(3f)).toInt(), (rect.top - dp(3f)).toInt(), (rect.right + dp(3f)).toInt(), (rect.bottom + dp(3f)).toInt())
        shadow.draw(c)
        fill.color = colors.pill
        c.drawRoundRect(rect, dp(18f), dp(18f), fill)
        val turn = now % 2000 / 2000f
        val wave = if (turn < .5f) -1 + 4 * turn else 3 - 4 * turn
        val pause = both.getInterpolation(part(locked))
        val glyph = part(1 - resume * 2)
        if (held) {
            line.color = alpha(colors.lock, part((move - .4f) / .6f))
            line.strokeWidth = dp(1.6f)
            val tip = rect.bottom - dp(17f) - dp(2.5f) * wave
            path.rewind(); path.moveTo(x - dp(5f), tip + dp(4f)); path.lineTo(x, tip); path.lineTo(x + dp(5f), tip + dp(4f))
            c.drawPath(path, line)
        }
        if (glyph > 0) {
            // The body of the lock closes in and parts into the two bars of pause.
            val middle = top + lerp(size / 2 - dp(6f) - dp(8f) * move, dp(18f), pause)
            val half = dp(lerp(8f, 6f, pause))
            val bodyTop = if (pause >= 1) top + dp(12f) else middle - dp(lerp(2f, 6f, pause))
            val body = RectF(x - half, bodyTop, x + half, bodyTop + half * 2)
            c.save()
            c.rotate(9 * (1 - move) * (1 - pause), x, body.centerY())
            val shackle = 1 - part((pause - .15f) / .7f)
            if (shackle > 0) {
                val lift = if (held) dp(1.75f) * part(.5f + .5f * wave) else 0f
                val low = body.top + dp(.5f)
                val arch = body.top - dp(6f) - lerp(dp(2f), dp(1.5f), move) + dp(11f) * pause - lift
                line.color = alpha(colors.lock, shackle * glyph)
                line.strokeWidth = dp(1.7f)
                c.save()
                c.clipRect(x - dp(24f), arch - dp(4f), x + dp(24f), low)
                rect.set(x - dp(4f), arch, x + dp(4f), arch + dp(8f))
                c.drawArc(rect, 0f, -180f, false, line)
                c.drawLine(x + dp(4f), arch + dp(4f), x + dp(4f), low + dp(1f), line)
                c.drawLine(x - dp(4f), arch + dp(4f), x - dp(4f), arch + dp(4f) + dp(2f) * move, line)
                c.restore()
            }
            val gap = dp(1.66f) * CubicBezierInterpolator.EASE_OUT.getInterpolation(part((pause - .3f) / .7f))
            val round = dp(lerp(3f, 1.5f, pause))
            fill.color = alpha(colors.lock, glyph)
            if (gap <= 0) c.drawRoundRect(body, round, round, fill)
            else {
                c.drawRoundRect(body.left, body.top, x - gap, body.bottom, round, round, fill)
                c.drawRoundRect(x + gap, body.top, body.right, body.bottom, round, round, fill)
            }
            val hole = 1 - part(pause / .4f)
            if (hole > 0) { fill.color = colors.pill; c.drawCircle(x, body.centerY(), dp(2f) * hole, fill) }
            c.restore()
        }
        val mic = part(resume * 2 - 1)
        if (mic > 0) icon(c, microphone, x, top + size / 2, 22f, colors.lock, mic)
        c.restore()
    }

    private fun tip(c: Canvas, words: String, x: Float, y: Float, by: Float, side: Boolean) {
        if (by <= 0) return
        val wide = tipText.measureText(words) + dp(20f)
        val high = dp(32f)
        fill.color = alpha(0xE6282E33.toInt(), by)
        tipText.color = alpha(-1, by)
        path.rewind()
        if (side) {
            rect.set(x - dp(6f) - wide, y - high / 2, x - dp(6f), y + high / 2)
            path.moveTo(rect.right, y - dp(6f)); path.lineTo(x, y); path.lineTo(rect.right, y + dp(6f)); path.close()
        } else {
            rect.set(x + dp(22f) - wide, y - dp(6f) - high, x + dp(22f), y - dp(6f))
            path.moveTo(x - dp(6f), rect.bottom); path.lineTo(x, y); path.lineTo(x + dp(6f), rect.bottom); path.close()
        }
        path.addRoundRect(rect, dp(8f), dp(8f), Path.Direction.CW)
        c.drawPath(path, fill)
        c.drawText(words, rect.left + dp(10f), middle(tipText, rect.centerY()), tipText)
    }

    /** What is kept, over the preview. */
    fun range(c: Canvas, words: String, x: Float, bottom: Float) {
        val half = number.measureText(words) / 2 + dp(10f)
        fill.color = 0xE6282E33.toInt()
        c.drawRoundRect(x - half, bottom - dp(26f), x + half, bottom, dp(13f), dp(13f), fill)
        number.color = -1
        c.drawText(words, x - half + dp(10f), middle(number, bottom - dp(13f)), number)
    }

    /** The bin of Telegram's animation, 100 units to 28 dp. The lid opens for what falls in, and closes. */
    fun bin(c: Canvas, x: Float, y: Float, ms: Float, color: Int) {
        val at = ms * 60 / 1000
        val open = when { ms <= 0 -> 0f; at < 8 -> at / 8; at < 30 -> 1f; at < 44 -> 1 - (at - 30) / 14; else -> 0f }.let { both.getInterpolation(part(it)) }
        c.save()
        c.translate(x - dp(14f), y - dp(14f))
        c.scale(dp(28f) / 100, dp(28f) / 100)
        line.color = color
        line.strokeWidth = 6.6f
        path.rewind()
        path.moveTo(23f, 35f); path.lineTo(23f, 81f); path.cubicTo(23f, 85.4f, 27f, 89f, 32f, 89f)
        path.lineTo(68f, 89f); path.cubicTo(73f, 89f, 77f, 85.4f, 77f, 81f); path.lineTo(77f, 35f)
        c.drawPath(path, line)
        line.strokeWidth = 6f
        for (bar in 0..2) c.drawLine(38f + 12 * bar, 45f, 38f + 12 * bar, 71f, line)
        c.translate(0f, -3.5f * open)
        c.rotate(-12 * open, 18f, 27f)
        c.drawLine(18f, 27f, 82f, 27f, line)
        path.rewind()
        path.moveTo(38f, 27f); path.lineTo(38f, 23f); path.cubicTo(38f, 18.6f, 41.6f, 15f, 46f, 15f)
        path.lineTo(54f, 15f); path.cubicTo(58.4f, 15f, 62f, 18.6f, 62f, 23f); path.lineTo(62f, 27f)
        c.drawPath(path, line)
        c.restore()
    }

    /** The circle falls to dust, which the bin takes in. */
    private fun dust(c: Canvas, x: Float, y: Float, r: Float, binX: Float, binY: Float, m: VoiceMotion) {
        val grains = dust ?: Stardust(2400).also { dust = it }
        if (dustFor != m.left) {
            dustFor = m.left
            grains.clear()
            grains.setDark(false)
            val base = colors.circle or 0xFF000000.toInt()
            grains.setPalette(floatArrayOf(-.24f, -.17f, -.11f, -.06f, -.02f, .03f, .08f, .13f).map {
                ColorUtils.blendARGB(base, if (it < 0) 0xFF000000.toInt() else -1, kotlin.math.abs(it)) }.toIntArray())
            grains.keepSuckColour = true
            grains.suckSparkle = if (colors.dark) .12f else 0f
            repeat(2000) { index ->
                // Every third grain first puffs outward.
                val puffs = index % 3 == 0
                val far = r * sqrt(Random.nextFloat())
                val angle = Random.nextFloat() * 2 * PI.toFloat()
                val fromX = x + far * cos(angle)
                val fromY = y + far * sin(angle)
                val front = part((fromX - (x - r)) / (2 * r))
                val near = Random.nextFloat()
                grains.spawnSuck(fromX, fromY, fromX + (binX - fromX) * (.3f + .25f * near), min(fromY, binY) - dp(8f + 22 * Random.nextFloat()),
                    binX + (Random.nextFloat() - .5f) * dp(3f), binY + (Random.nextFloat() - .5f) * dp(2f),
                    (.5f + .16f * Random.nextFloat()) * (.92f + .16f * front), .03f + front * .08f + Random.nextFloat() * .03f, Random.nextInt(8))
                if (puffs) dp(6f + 14 * Random.nextFloat()).let { grains.setLastPuff(it * cos(angle), it * sin(angle)) }
            }
        }
        grains.draw(c, 1f)
    }
}
