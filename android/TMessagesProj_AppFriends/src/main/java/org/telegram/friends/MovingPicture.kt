package org.telegram.friends

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.PorterDuff
import android.graphics.PorterDuffXfermode
import android.graphics.Rect
import android.os.Build
import java.io.ByteArrayOutputStream
import java.util.zip.CRC32

// Android shows moving pictures, but it neither gives their single pictures nor writes any. A GIF, WebP or PNG holds each of its
// pictures as a whole one with another beginning, so here they are taken apart and put together again.

/** The most pictures that are read of one file. A longer one ends there. */
private const val PARTS = 5_000
/** The most that one may have, in dots, to be put together here: that takes several bitmaps of its size. */
private const val DOTS = 16_000_000L

/** One picture of a moving one, at [x] and [y] of the whole. [file] makes a picture file of its own, only when it is needed. */
private class Part(val x: Int, val y: Int, val width: Int, val height: Int, val ms: Int,
                   /** Whether it covers what was there before, also where it is clear. */
                   val covers: Boolean, val after: After, val file: () -> ByteArray) {
    /** Null for one that is broken, and for one that holds another size than it says. */
    fun picture(): Bitmap? {
        if (width !in 1..8192 || height !in 1..8192 || width.toLong() * height > DOTS) return null
        val data = file()
        val about = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(data, 0, data.size, about)
        if (about.outWidth != width || about.outHeight != height) return null
        return BitmapFactory.decodeByteArray(data, 0, data.size, BitmapFactory.Options().apply { inScaled = false })
    }
}
private enum class After { STAYS, CLEARED, AS_BEFORE }

/** A picture that moves, read up to where its parts are. */
internal class MovingPicture private constructor(val width: Int, val height: Int, val form: String, private val parts: List<Part>) {
    val length = parts.sumOf { it.ms.toLong() }
    /** How long one of its pictures is seen. */
    val usual = (length / parts.size.coerceAtLeast(1)).toInt()

    /** Each picture as it is seen, with how long. The same bitmap every time. [next] says whether to go on. */
    fun each(next: (Bitmap, Int) -> Boolean) {
        check(width.toLong() * height <= DOTS) { "Too large" }
        var before: Bitmap? = null
        val whole = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
        try {
            val canvas = Canvas(whole)
            val clear = Paint().apply { xfermode = PorterDuffXfermode(PorterDuff.Mode.CLEAR) }
            for (part in parts) {
                val place = Rect(part.x, part.y, part.x + part.width, part.y + part.height)
                if (part.after == After.AS_BEFORE) before = whole.copy(Bitmap.Config.ARGB_8888, false)
                if (part.covers) canvas.drawRect(place, clear)
                // One that is broken leaves what was there.
                part.picture()?.let { picture ->
                    canvas.drawBitmap(picture, null, place, null)
                    picture.recycle()
                }
                if (!next(whole, part.ms)) break
                when (part.after) {
                    After.STAYS -> Unit
                    After.CLEARED -> canvas.drawRect(place, clear)
                    After.AS_BEFORE -> before?.let {
                        whole.eraseColor(0)
                        canvas.drawBitmap(it, 0f, 0f, null)
                        it.recycle()
                        before = null
                    }
                }
            }
        } finally {
            before?.recycle()
            whole.recycle()
        }
    }

    companion object {
        /** Null for a picture that stands still, and for what isn't a picture. */
        fun of(bytes: ByteArray): MovingPicture? = runCatching {
            when {
                bytes.has(0, "GIF8") -> gif(bytes)
                bytes.has(0, "RIFF") && bytes.has(8, "WEBP") -> webp(bytes)
                bytes.has(1, "PNG") -> png(bytes)
                else -> null
            }
        }.getOrNull()?.takeIf { it.parts.size > 1 && it.width in 1..8192 && it.height in 1..8192 && it.width.toLong() * it.height <= 40_000_000 }

        /**
         * A WebP without what a camera or a program wrote into it besides the picture, such as the place where it was taken.
         * Null if there is nothing of that.
         */
        fun withoutNotes(from: ByteArray): ByteArray? {
            if (!from.has(0, "RIFF") || !from.has(8, "WEBP") || pieces(from, 12, from.size).none { it.first in notes }) return null
            return webpFile {
                for ((name, start, long) in pieces(from, 12, from.size)) if (name !in notes) piece(name) {
                    // Its first byte says what there is.
                    if (name == "VP8X" && long > 0) { write(from.byte(start) and 0x0c.inv()); write(from, start + 1, long - 1) } else write(from, start, long)
                }
            }
        }
        private val notes = setOf("EXIF", "XMP ")

        private fun gif(from: ByteArray): MovingPicture {
            val width = from.two(6)
            val height = from.two(8)
            val shared = from.byte(10)
            var at = 13
            fun colors(flags: Int) = if (flags and 0x80 == 0) 0 else 3 shl (flags and 7) + 1
            val palette = at until at + colors(shared)
            at = palette.last + 1
            val parts = mutableListOf<Part>()
            var control: ByteArray? = null
            fun skip() { while (from.byte(at) != 0) at += from.byte(at) + 1; at++ }
            // Of a file that breaks off, what is there.
            try { while (at < from.size && parts.size < PARTS) when (from.byte(at)) {
                0x21 -> {
                    if (from.byte(at + 1) == 0xf9) control = from.copyOfRange(at, at + 8)
                    at += 2
                    skip()
                }
                0x2c -> {
                    val flags = from.byte(at + 9)
                    val own = at + 10 until at + 10 + colors(flags)
                    val (x, y) = from.two(at + 1) to from.two(at + 3)
                    val (wide, high) = from.two(at + 5) to from.two(at + 7)
                    at = own.last + 1
                    val data = at
                    at++
                    skip()
                    val used = if (own.isEmpty()) palette else own
                    val size = if (own.isEmpty()) shared and 7 else flags and 7
                    val end = at
                    val how = control
                    val hundredths = how?.two(4) ?: 0
                    // As every browser does: hardly any time given means the usual pace.
                    parts += Part(x, y, wide, high, if (hundredths <= 1) 100 else hundredths * 10, false,
                        when (((how?.byte(3) ?: 0) shr 2) and 7) { 2 -> After.CLEARED; 3 -> After.AS_BEFORE; else -> After.STAYS }) {
                        ByteArrayOutputStream().apply {
                            write("GIF89a".toByteArray())
                            low(wide, 2); low(high, 2)
                            write(if (used.isEmpty()) 0 else 0x80 or 0x70 or size); write(0); write(0)
                            write(from, used.first, used.count())
                            how?.let { write(it) }
                            write(0x2c); low(0, 4); low(wide, 2); low(high, 2); write(flags and 0x40)
                            write(from, data, end - data)
                            write(0x3b)
                        }.toByteArray()
                    }
                    control = null
                }
                else -> at = from.size
            } } catch (_: IndexOutOfBoundsException) { }
            return MovingPicture(if (width > 0) width else parts.maxOf { it.x + it.width }, if (height > 0) height else parts.maxOf { it.y + it.height }, "gif", parts)
        }

        /** The pieces of a WebP between [start] and [end]: name, where its content begins, how long it is. */
        private fun pieces(from: ByteArray, start: Int, end: Int) = sequence {
            var at = start
            while (at + 8 <= end) {
                val size = from.four(at + 4)
                if (size < 0 || size > end - at - 8) break
                yield(Triple(String(from, at, 4, Charsets.ISO_8859_1), at + 8, size))
                at += 8 + size + (size and 1)
            }
        }

        private fun webp(from: ByteArray): MovingPicture? {
            var head = -1
            val parts = mutableListOf<Part>()
            for ((name, at, size) in pieces(from, 12, from.size)) {
                if (parts.size == PARTS) break
                if (name == "VP8X" && head < 0) head = at
                if (name != "ANMF") continue
                val wide = from.three(at + 6) + 1
                val high = from.three(at + 9) + 1
                val flags = from.byte(at + 15)
                parts += Part(from.three(at) * 2, from.three(at + 3) * 2, wide, high, from.three(at + 12).let { if (it <= 10) 100 else it },
                    flags and 2 != 0, if (flags and 1 != 0) After.CLEARED else After.STAYS) {
                    val clear = pieces(from, at + 16, at + size).firstOrNull { it.first == "ALPH" }
                    val seen = pieces(from, at + 16, at + size).firstOrNull { it.first == "VP8 " || it.first == "VP8L" }
                    webpFile {
                        if (clear != null) piece("VP8X") { write(0x10); low(0, 3); low(wide - 1, 3); low(high - 1, 3) }
                        for ((name, start, long) in listOfNotNull(clear, seen)) piece(name) { write(from, start, long) }
                    }
                }
            }
            if (head < 0) return null
            return MovingPicture(from.three(head + 4) + 1, from.three(head + 7) + 1, "webp", parts)
        }

        private class Control(from: ByteArray, at: Int) {
            val width = from.high(at + 4); val height = from.high(at + 8); val x = from.high(at + 12); val y = from.high(at + 16)
            val ms = from.highTwo(at + 20) * 1000 / from.highTwo(at + 22).let { if (it == 0) 100 else it }
            val after = when (from.byte(at + 24)) { 1 -> After.CLEARED; 2 -> After.AS_BEFORE; else -> After.STAYS }
            val covers = from.byte(at + 25) == 0
            /** Where its content is: from, how long. */
            val data = mutableListOf<Pair<Int, Int>>()
        }

        private fun png(from: ByteArray): MovingPicture {
            // What every picture needs before its content.
            val shared = mutableMapOf<String, ByteArray>()
            val controls = mutableListOf<Control>()
            var head = ByteArray(0)
            var at = 8
            var pieces = 0
            while (at + 12 <= from.size && pieces < 200_000) {
                val size = from.high(at)
                if (size < 0 || size > from.size - at - 12) break
                val start = at + 8
                when (val name = String(from, at + 4, 4, Charsets.ISO_8859_1)) {
                    "IHDR" -> if (head.isEmpty() && size == 13) head = from.copyOfRange(start, start + size)
                    "PLTE", "tRNS", "gAMA", "cHRM", "sRGB", "iCCP", "sBIT" -> if (name !in shared && size <= 100_000) shared[name] = from.copyOfRange(start, start + size)
                    "fcTL" -> { if (controls.size == PARTS) break; controls += Control(from, start) }
                    // Before the first control it is the picture for those that show none of the moving ones.
                    "IDAT" -> controls.lastOrNull()?.data?.add(start to size)
                    "fdAT" -> if (size > 4) controls.last().data += start + 4 to size - 4
                }
                at += 12 + size
                pieces++
            }
            val parts = controls.map { one ->
                Part(one.x, one.y, one.width, one.height, if (one.ms <= 10) 100 else one.ms, one.covers, one.after) {
                    val content = ByteArrayOutputStream().apply { for ((start, long) in one.data) write(from, start, long) }.toByteArray()
                    ByteArrayOutputStream().apply {
                        write(from, 0, 8)
                        val own = head.copyOf().also { for (i in 0..3) { it[i] = (one.width shr (24 - i * 8)).toByte(); it[4 + i] = (one.height shr (24 - i * 8)).toByte() } }
                        for ((name, inside) in listOf("IHDR" to own) + shared.toList() + ("IDAT" to content) + ("IEND" to ByteArray(0))) {
                            val named = name.toByteArray() + inside
                            high(inside.size); write(named); high(CRC32().apply { update(named) }.value.toInt())
                        }
                    }.toByteArray()
                }
            }
            return MovingPicture(head.high(0), head.high(4), "png", parts)
        }
    }
}

/** How small a moving picture is made: its longest [side], the [quality] of each picture, and how long each is seen at [least], in milliseconds. */
private class SizeStep(val side: Int, val quality: Int, val least: Int) {
    /** About how large it makes [from], against the others. */
    fun weight(from: MovingPicture) = minOf(side, maxOf(from.width, from.height)).toDouble().let { it * it } * (quality + 20) / maxOf(least, from.usual)
}
private val steps = listOf(SizeStep(512, 80, 33), SizeStep(512, 65, 50), SizeStep(448, 60, 50), SizeStep(400, 55, 66), SizeStep(352, 50, 66),
    SizeStep(320, 45, 80), SizeStep(272, 45, 100), SizeStep(224, 40, 100), SizeStep(176, 40, 125), SizeStep(144, 35, 160))

/**
 * [from] as a moving WebP of at most [most] bytes: smaller, and with fewer pictures a second, as far as it has to be. A very long one
 * ends earlier. [going] throws when nobody waits for it any more.
 */
internal fun smallerMoving(from: MovingPicture, most: Int, going: () -> Unit): ByteArray {
    var at = 0
    while (true) {
        val step = steps[at]
        val last = at == steps.lastIndex
        val made = MovingWebp(from, step, if (last) most else Int.MAX_VALUE)
        var seen = 0L
        val file = try {
            from.each { picture, ms ->
                going()
                made.add(picture, ms)
                seen += ms
                // As soon as it is clear that it doesn't fit.
                made.size <= most && !made.full
            }
            made.done()
        } finally { made.close() }
        if (file.size <= most) return file
        // How large it would be as a whole, and the first step at which that fits. One further at least.
        val whole = file.size.toDouble() * from.length / seen.coerceAtLeast(1)
        at = (at + 1..steps.lastIndex).firstOrNull { whole * steps[it].weight(from) / step.weight(from) <= most * .95 } ?: steps.lastIndex
        check(!last) { "Too large" }
    }
}

/** Writes a moving WebP. Of each picture only the part that changed. */
private class MovingWebp(from: MovingPicture, private val step: SizeStep, private val most: Int) {
    private val scale = minOf(1f, step.side.toFloat() / maxOf(from.width, from.height))
    private val width = (from.width * scale).toInt().coerceAtLeast(1)
    private val height = (from.height * scale).toInt().coerceAtLeast(1)
    private val body = ByteArrayOutputStream()
    private var shown: IntArray? = null
    private var waiting: Pair<Bitmap, Rect>? = null
    private var time = 0
    var full = false
        private set
    val size get() = body.size()

    fun add(picture: Bitmap, ms: Int) {
        if (full) return
        // One that comes before the last was seen long enough is left out.
        if (waiting != null && time < step.least) { time += ms; return }
        val small = smaller(picture, width, height)
        val now = IntArray(width * height).also { small.getPixels(it, 0, width, 0, 0, width, height) }
        val last = shown
        val changed = if (last == null) Rect(0, 0, width, height) else changed(last, now)
        if (changed == null) { small.recycle(); time += ms; return }
        write()
        shown = now
        waiting = small to changed
        time = ms
    }

    private fun changed(a: IntArray, b: IntArray): Rect? {
        val rows = 0 until height
        val top = rows.firstOrNull { y -> (0 until width).any { a[y * width + it] != b[y * width + it] } } ?: return null
        val bottom = rows.last { y -> (0 until width).any { a[y * width + it] != b[y * width + it] } }
        val left = (0 until width).first { x -> (top..bottom).any { a[it * width + x] != b[it * width + x] } }
        val right = (0 until width).last { x -> (top..bottom).any { a[it * width + x] != b[it * width + x] } }
        // A part can only begin at an even place.
        return Rect(left and 1.inv(), top and 1.inv(), right + 1, bottom + 1)
    }

    private fun write() {
        // One after a picture that didn't fit would only hold what changed since that.
        if (full) return
        val (picture, part) = waiting ?: return
        waiting = null
        val cut = if (part.width() == width && part.height() == height) picture else Bitmap.createBitmap(picture, part.left, part.top, part.width(), part.height())
        val still = ByteArrayOutputStream().also { check(cut.compress(webpLossy, step.quality, it)) }.toByteArray()
        if (cut !== picture) cut.recycle()
        picture.recycle()
        val piece = ByteArrayOutputStream().apply {
            piece("ANMF") {
                low(part.left / 2, 3); low(part.top / 2, 3); low(part.width() - 1, 3); low(part.height() - 1, 3)
                low(time.coerceIn(20, 0xffffff), 3); write(2)
                var at = 12
                while (at + 8 <= still.size) {
                    val long = still.four(at + 4)
                    val name = String(still, at, 4, Charsets.ISO_8859_1)
                    if (name in setOf("ALPH", "VP8 ", "VP8L")) piece(name) { write(still, at + 8, long) }
                    at += 8 + long + (long and 1)
                }
            }
        }.toByteArray()
        if (body.size() + piece.size + 64 > most) full = true else body.write(piece)
    }

    fun close() { waiting?.first?.recycle(); waiting = null }

    fun done(): ByteArray {
        write()
        return webpFile {
            piece("VP8X") { write(0x12); low(0, 3); low(this@MovingWebp.width - 1, 3); low(this@MovingWebp.height - 1, 3) }
            piece("ANIM") { low(0, 4); low(0, 2) }
            write(body.toByteArray())
        }
    }
}

@Suppress("DEPRECATION")
internal val webpLossy = if (Build.VERSION.SDK_INT >= 30) Bitmap.CompressFormat.WEBP_LOSSY else Bitmap.CompressFormat.WEBP

/** [picture] in another size, by halves, so that nothing flickers. Always a new one. */
internal fun smaller(picture: Bitmap, width: Int, height: Int): Bitmap {
    var now = picture
    while (now.width >= width * 2 && now.height >= height * 2) {
        val next = Bitmap.createScaledBitmap(now, now.width / 2, now.height / 2, true)
        if (now !== picture) now.recycle()
        now = next
    }
    val out = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
    Canvas(out).drawBitmap(now, null, Rect(0, 0, width, height), Paint(Paint.FILTER_BITMAP_FLAG))
    if (now !== picture) now.recycle()
    return out
}

private fun ByteArray.byte(at: Int) = this[at].toInt() and 0xff
private fun ByteArray.two(at: Int) = byte(at) or (byte(at + 1) shl 8)
private fun ByteArray.three(at: Int) = two(at) or (byte(at + 2) shl 16)
private fun ByteArray.four(at: Int) = two(at) or (two(at + 2) shl 16)
private fun ByteArray.highTwo(at: Int) = (byte(at) shl 8) or byte(at + 1)
private fun ByteArray.high(at: Int) = (highTwo(at) shl 16) or highTwo(at + 2)
private fun ByteArray.has(at: Int, text: String) = size >= at + text.length && text.indices.all { this[at + it].toInt() == text[it].code }

private fun ByteArrayOutputStream.low(value: Int, bytes: Int) { for (i in 0 until bytes) write(value shr (i * 8)) }
private fun ByteArrayOutputStream.high(value: Int) { for (i in 3 downTo 0) write(value shr (i * 8)) }
private fun ByteArrayOutputStream.piece(name: String, content: ByteArrayOutputStream.() -> Unit) {
    val inside = ByteArrayOutputStream().apply(content)
    write(name.toByteArray(Charsets.ISO_8859_1)); low(inside.size(), 4); inside.writeTo(this)
    if (inside.size() % 2 != 0) write(0)
}
private fun webpFile(content: ByteArrayOutputStream.() -> Unit): ByteArray {
    val inside = ByteArrayOutputStream().apply { write("WEBP".toByteArray()); content() }
    return ByteArrayOutputStream().apply { write("RIFF".toByteArray()); low(inside.size(), 4); inside.writeTo(this) }.toByteArray()
}
