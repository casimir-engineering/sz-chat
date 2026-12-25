package org.telegram.friends

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Rect
import android.graphics.RectF
import kotlin.math.abs
import kotlin.math.cos
import kotlin.math.hypot
import kotlin.math.roundToInt
import kotlin.math.sin

/** Where the subject is in a picture, as parts of its width and height. */
internal class Subject(val left: Float, val top: Float, val right: Float, val bottom: Float)

private const val SIDE = 512
/** How far apart two colours are, 0 to 255. */
private fun apart(a: Int, b: Int) = maxOf(abs(Color.red(a) - Color.red(b)), abs(Color.green(a) - Color.green(b)), abs(Color.blue(a) - Color.blue(b)))
private fun contrast(a: Int, b: Int): Float {
    val (x, y) = Color.luminance(a) to Color.luminance(b)
    return (maxOf(x, y) + .05f) / (minOf(x, y) + .05f)
}

/**
 * Makes a round picture of the one [subject] in [image], done here and exactly: cropped to it, and where the background is plain,
 * on the colour [ground] (null: the colour it has). A plain [symbol] in one colour is drawn like the app's own icons, in white.
 */
internal fun finishPicture(image: Bitmap, subject: Subject, ground: Int?, symbol: Boolean): Bitmap {
    val width = image.width
    val height = image.height
    val points = IntArray(width * height).also { image.getPixels(it, 0, width, 0, 0, width, height) }
    val box = Rect((subject.left * width).toInt().coerceIn(0, width - 1), (subject.top * height).toInt().coerceIn(0, height - 1),
        (subject.right * width).roundToInt().coerceIn(1, width), (subject.bottom * height).roundToInt().coerceIn(1, height))
    if (box.width() < width / 10 || box.height() < height / 10) box.set(0, 0, width, height)

    val clear = points.count { Color.alpha(it) < 128 } > points.size / 50
    val plain = if (clear) null else edgeColor(points, width, height, if (ground != null || symbol) .5f else .9f)
    if (!clear && plain == null) return photo(image, box)

    // How much of each point belongs to the subject.
    val cover = if (plain == null) FloatArray(points.size) { Color.alpha(points[it]) / 255f } else outside(points, width, height, plain, symbol)
    fun empty(x: Int, y: Int) = cover[y * width + x] < .1f
    // The box of a model is only about right. It grows until it cuts nothing, and then shrinks to what is there.
    fun column(x: Int) = (box.top until box.bottom).all { empty(x, it) }
    fun row(y: Int) = (box.left until box.right).all { empty(it, y) }
    do {
        val before = Rect(box)
        while (box.left > 0 && !column(box.left)) box.left--
        while (box.right < width && !column(box.right - 1)) box.right++
        while (box.top > 0 && !row(box.top)) box.top--
        while (box.bottom < height && !row(box.bottom - 1)) box.bottom++
    } while (before != box)
    while (box.width() > 1 && column(box.left)) box.left++
    while (box.width() > 1 && column(box.right - 1)) box.right--
    while (box.height() > 1 && row(box.top)) box.top++
    while (box.height() > 1 && row(box.bottom - 1)) box.bottom--
    if (box.width() < 8 && box.height() < 8) return photo(image, Rect(0, 0, width, height))

    val strong = ArrayList<Int>()
    var reach = 0f
    for (y in box.top until box.bottom) for (x in box.left until box.right) if (!empty(x, y)) {
        reach = maxOf(reach, hypot(x + .5f - box.exactCenterX(), y + .5f - box.exactCenterY()))
        if (cover[y * width + x] > .95f) strong += points[y * width + x]
    }
    val middle = average(strong)
    val one = middle != null && strong.count { apart(it, middle) < 30 } > strong.size * .92f
    val white = symbol && one && (ground == null || contrast(ground, Color.WHITE) > 2.5f)
    var under = ground ?: plain ?: if (middle != null && contrast(middle, Color.WHITE) < 1.6f) NIGHT else Color.WHITE
    if (white && ground == null) under = NIGHT
    if (!white && middle != null && one && contrast(under, middle) < 1.6f) under = if (contrast(middle, Color.WHITE) > contrast(middle, NIGHT)) Color.WHITE else NIGHT

    val cut = IntArray(box.width() * box.height())
    for (y in 0 until box.height()) for (x in 0 until box.width()) {
        val at = (y + box.top) * width + x + box.left
        val part = cover[at]
        val alpha = (part * 255).roundToInt()
        cut[y * box.width() + x] = when {
            alpha == 0 -> 0
            white -> Color.argb(alpha, 255, 255, 255)
            plain == null || part > .99f -> points[at] and 0xFFFFFF or (alpha shl 24)
            // Takes the old background out of the soft edge.
            else -> {
                fun pure(shift: Int) = (((points[at] shr shift and 255) - (1 - part) * (plain shr shift and 255)) / part).roundToInt().coerceIn(0, 255)
                Color.argb(alpha, pure(16), pure(8), pure(0))
            }
        }
    }
    val drawing = Bitmap.createBitmap(cut, box.width(), box.height(), Bitmap.Config.ARGB_8888)
    // A symbol as large as the app's own icons, what is round itself fills the circle, anything else is as large as the circle allows.
    val short = minOf(box.width(), box.height())
    val round = short > .94f * maxOf(box.width(), box.height()) && (0 until 72).all { step ->
        val turn = step * Math.PI / 36
        !empty((box.exactCenterX() + .46 * short * cos(turn)).toInt(), (box.exactCenterY() + .46 * short * sin(turn)).toInt())
    }
    val scale = if (white) SIDE * ICON_SHARE * 1.1f / maxOf(box.width(), box.height()) else if (round) SIDE / (short * .97f) else SIDE / (2 * reach * 1.14f)
    return Bitmap.createBitmap(SIDE, SIDE, Bitmap.Config.ARGB_8888).also { square ->
        val canvas = Canvas(square)
        canvas.drawColor(under)
        val (wide, high) = box.width() * scale / 2 to box.height() * scale / 2
        canvas.drawBitmap(drawing, null, RectF(SIDE / 2f - wide, SIDE / 2f - high, SIDE / 2f + wide, SIDE / 2f + high), Paint(Paint.FILTER_BITMAP_FLAG or Paint.ANTI_ALIAS_FLAG))
        drawing.recycle()
    }
}
private const val NIGHT = 0xFF26313C.toInt()

/** A picture that fills its frame: a square around the subject, with a little room. */
private fun photo(image: Bitmap, box: Rect): Bitmap {
    val side = (maxOf(box.width(), box.height()) * 1.2f).roundToInt().coerceIn(1, minOf(image.width, image.height))
    val left = (box.centerX() - side / 2).coerceIn(0, image.width - side)
    val top = (box.centerY() - side / 2).coerceIn(0, image.height - side)
    return Bitmap.createBitmap(SIDE, SIDE, Bitmap.Config.ARGB_8888).also {
        Canvas(it).drawBitmap(image, Rect(left, top, left + side, top + side), Rect(0, 0, SIDE, SIDE), Paint(Paint.FILTER_BITMAP_FLAG))
    }
}

/** The colour of the background, if at least the [part] of the edge has the same. The subject may touch the edge. */
private fun edgeColor(points: IntArray, width: Int, height: Int, part: Float): Int? {
    val edge = ArrayList<Int>()
    for (x in 0 until width) { edge += points[x]; edge += points[(height - 1) * width + x] }
    for (y in 0 until height) { edge += points[y * width]; edge += points[y * width + width - 1] }
    fun middle(shift: Int) = edge.map { it shr shift and 255 }.sorted()[edge.size / 2]
    val color = Color.rgb(middle(16), middle(8), middle(0))
    return color.takeIf { edge.count { point -> apart(point, color) < 20 } > edge.size * part }
}

/** 0 for the background that reaches the edge, 1 for the subject, and in between where they meet. */
private fun outside(points: IntArray, width: Int, height: Int, ground: Int, holes: Boolean): FloatArray {
    val cover = FloatArray(points.size) { 1f }
    val far = IntArray(points.size) { apart(points[it], ground) }
    val queue = IntArray(points.size)
    var end = 0
    fun visit(at: Int) { if (cover[at] == 1f && far[at] < 24) { cover[at] = 0f; queue[end++] = at } }
    for (x in 0 until width) { visit(x); visit((height - 1) * width + x) }
    for (y in 0 until height) { visit(y * width); visit(y * width + width - 1) }
    var next = 0
    while (next < end) {
        val at = queue[next++]
        val x = at % width
        if (x > 0) visit(at - 1)
        if (x < width - 1) visit(at + 1)
        if (at >= width) visit(at - width)
        if (at < points.size - width) visit(at + width)
    }
    // In a symbol, the inside of a ring is background too.
    if (holes) for (at in points.indices) if (far[at] < 24) cover[at] = 0f
    // The soft edge is one or two points wide.
    val soft = cover.copyOf()
    for (y in 0 until height) for (x in 0 until width) {
        val at = y * width + x
        if (cover[at] == 0f || far[at] >= 200) continue
        var beside = false
        var most = far[at]
        for (dy in -2..2) for (dx in -2..2) {
            val nx = x + dx
            val ny = y + dy
            if (nx !in 0 until width || ny !in 0 until height) continue
            if (cover[ny * width + nx] == 0f && abs(dx) < 2 && abs(dy) < 2) beside = true
            most = maxOf(most, far[ny * width + nx])
        }
        if (beside && most > 0) soft[at] = (far[at].toFloat() / most).coerceIn(.02f, 1f)
    }
    return soft
}

private fun average(colors: List<Int>): Int? = if (colors.isEmpty()) null else Color.rgb(
    colors.sumOf { Color.red(it) } / colors.size, colors.sumOf { Color.green(it) } / colors.size, colors.sumOf { Color.blue(it) } / colors.size)
