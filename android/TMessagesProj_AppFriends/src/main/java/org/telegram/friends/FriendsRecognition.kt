package org.telegram.friends

import android.content.Context
import android.graphics.Bitmap
import android.graphics.ImageDecoder
import android.graphics.PointF
import android.graphics.Rect
import android.net.Uri
import com.google.zxing.BinaryBitmap
import com.google.zxing.DecodeHintType
import com.google.zxing.PlanarYUVLuminanceSource
import com.google.zxing.ReaderException
import com.google.zxing.common.HybridBinarizer
import com.google.zxing.qrcode.QRCodeReader
import com.google.zxing.qrcode.detector.FinderPattern
import kotlin.math.ceil
import kotlin.math.floor
import kotlin.math.hypot
import com.google.zxing.multi.qrcode.QRCodeMultiReader
import com.googlecode.tesseract.android.TessBaseAPI
import java.io.Closeable
import java.io.File
import java.nio.ByteBuffer
import java.security.MessageDigest

private const val MAX_SIDE = 2200
/** Of 100: from here on a word counts as read. */
private const val SURE = 50f

internal class ScanPixels(val bytes: ByteArray, val width: Int, val height: Int) {
    init {
        require(width in 1..MAX_SIDE && height in 1..MAX_SIDE && bytes.size == width * height)
    }

    /** Turned by [quarters] to the right. */
    fun turned(quarters: Int): ScanPixels = when (quarters) {
        0 -> this
        2 -> ScanPixels(bytes.reversedArray(), width, height)
        else -> {
            val out = ByteArray(bytes.size)
            for (y in 0 until width) for (x in 0 until height)
                out[y * height + x] = if (quarters == 1) bytes[(height - 1 - x) * width + y] else bytes[x * width + width - 1 - y]
            ScanPixels(out, height, width)
        }
    }

    companion object {
        // Camera2's luminance plane has one byte per pixel, plus optional row
        // padding. Rotate the square to match the viewfinder, without RGB copies.
        fun camera(input: ByteBuffer, width: Int, height: Int, stride: Int, angle: Int): ScanPixels {
            val side = minOf(width, height)
            require(side in 1..MAX_SIDE && stride >= width && validRotation(angle))
            val bytes = ByteArray(side * side)
            val left = (width - side) / 2
            val top = (height - side) / 2
            for (row in 0 until side) {
                val offset = (row + top) * stride + left
                if (angle == 0) {
                    input.position(offset)
                    input.get(bytes, row * side, side)
                    continue
                }
                val start = when (angle) {
                    90 -> side - 1 - row
                    180 -> bytes.lastIndex - row * side
                    else -> (side - 1) * side + row
                }
                val step = when (angle) { 90 -> side; 180 -> -1; else -> -side }
                for (x in 0 until side) bytes[start + x * step] = input.get(offset + x)
            }
            return ScanPixels(bytes, side, side)
        }

        fun image(bitmap: Bitmap): ScanPixels {
            val w = bitmap.width
            val h = bitmap.height
            require(w in 1..MAX_SIDE && h in 1..MAX_SIDE)
            val bytes = ByteArray(w * h)
            val row = IntArray(w)
            repeat(h) { y ->
                bitmap.getPixels(row, 0, w, 0, y, w, 1)
                row.forEachIndexed { x, color ->
                    val luma = (77 * (color shr 16 and 255) + 150 * (color shr 8 and 255) + 29 * (color and 255)) shr 8
                    bytes[y * w + x] = (255 - (255 - luma) * (color ushr 24) / 255).toByte()
                }
            }
            return ScanPixels(bytes, w, h)
        }

        fun photo(jpeg: ByteArray): Bitmap {
            val source = ImageDecoder.createSource(ByteBuffer.wrap(jpeg))
            return ImageDecoder.decodeBitmap(source) { decoder, info, _ ->
                val size = info.size
                val side = minOf(size.width, size.height)
                val target = minOf(side, MAX_SIDE)
                val width = size.width * target / side
                val height = size.height * target / side
                val x = (width - target) / 2
                val y = (height - target) / 2
                decoder.setTargetSize(width, height)
                decoder.crop = Rect(x, y, x + target, y + target)
                decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
            }
        }

        fun picked(context: Context, uri: Uri): ScanPixels {
            require(uri.scheme == "content")
            val source = ImageDecoder.createSource(context.contentResolver, uri)
            val bitmap = ImageDecoder.decodeBitmap(source) { decoder, info, _ ->
                val w = info.size.width
                val h = info.size.height
                require(w in 1..32768 && h in 1..32768 && w.toLong() * h <= 150_000_000)
                val longest = maxOf(w, h)
                if (longest > MAX_SIDE) {
                    decoder.setTargetSize(maxOf(1, w * MAX_SIDE / longest), maxOf(1, h * MAX_SIDE / longest))
                }
                decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
            }
            return try { image(bitmap) } finally { bitmap.recycle() }
        }
    }
}

private val qrId = Regex("@?[A-Za-z]{3,16}(?:[-\u2010\u2011][A-Za-z]{3,16}){1,2}")

internal fun scannedQrId(payload: String): String? {
    // Unlike printed text, a decoded QR is exact. No OCR repairs, alternate
    // words, labels, URLs, multiple codes or invitation wrappers.
    if (!qrId.matches(payload)) return null
    val id = payload.removePrefix("@").lowercase().replace('‐', '-').replace('‑', '-')
    return id.takeIf { scannedFriendsId(it) == it }
}

/** What the scanner read. [raw]: a QR code's own bytes, before they became text. [camera]: the camera saw it just now, it isn't a saved picture. */
internal class Scanned(val text: String, val raw: ByteArray? = null, val camera: Boolean = false) {
    fun seen() = Scanned(text, raw, true)
}

internal fun qrPayload(pixels: ScanPixels, thorough: Boolean = false): String? = qrCode(pixels, thorough)?.text

private fun qrCode(pixels: ScanPixels, thorough: Boolean): com.google.zxing.Result? {
    val hints = if (thorough) mapOf(DecodeHintType.TRY_HARDER to true) else null
    val source = PlanarYUVLuminanceSource(pixels.bytes, pixels.width, pixels.height, 0, 0,
        pixels.width, pixels.height, false)
    for (luma in listOf(source, source.invert())) {
        try {
            return QRCodeReader().decode(BinaryBitmap(HybridBinarizer(luma)), hints)
        } catch (_: ReaderException) { /* Try inverted or printed text. */ }
    }
    return null
}

// The three finder centres are ordered bottom-left, top-left, top-right.
// Expand along the code axes to cover their outer modules without blanking
// text in the corners of a rotated code's axis-aligned bounding rectangle.
private fun ScanPixels.maskCode(result: com.google.zxing.Result, inverted: Boolean) {
    val points = result.resultPoints ?: return
    if (points.size < 3) return
    val (bottom, origin, right) = points
    val unit = (origin as? FinderPattern)?.estimatedModuleSize ?: return
    val ux = right.x - origin.x
    val uy = right.y - origin.y
    val vx = bottom.x - origin.x
    val vy = bottom.y - origin.y
    val det = ux * vy - uy * vx
    if (kotlin.math.abs(det) < 1f) return
    // Inverted codes also have a dark quiet zone around the symbol.
    val border = unit * (if (inverted) 8f else 4f) + 1f
    val padU = border / hypot(ux, uy)
    val padV = border / hypot(vx, vy)
    val x0 = floor(origin.x + minOf(0f, ux) + minOf(0f, vx) - 2 * border).toInt().coerceAtLeast(0)
    val x1 = ceil(origin.x + maxOf(0f, ux) + maxOf(0f, vx) + 2 * border).toInt().coerceAtMost(width)
    val y0 = floor(origin.y + minOf(0f, uy) + minOf(0f, vy) - 2 * border).toInt().coerceAtLeast(0)
    val y1 = ceil(origin.y + maxOf(0f, uy) + maxOf(0f, vy) + 2 * border).toInt().coerceAtMost(height)
    for (y in y0 until y1) {
        val dy = y + .5f - origin.y
        for (x in x0 until x1) {
            val dx = x + .5f - origin.x
            val u = (dx * vy - dy * vx) / det
            val v = (dy * ux - dx * uy) / det
            if (u >= -padU && u <= 1 + padU && v >= -padV && v <= 1 + padV) bytes[y * width + x] = -1
        }
    }
}

/** A QR code in a photo. [corners]: around it, from its own top left on, in the pixels it was looked for in. */
internal class FoundCode(val text: String, val corners: List<PointF>)

/** The three finder centres are 3.5 modules inside the code. The frame leaves one module free around it. */
private fun corners(result: com.google.zxing.Result): List<PointF>? {
    val points = result.resultPoints ?: return null
    if (points.size < 3) return null
    val (bottom, origin, right) = points
    val out = 4.5f * ((origin as? FinderPattern)?.estimatedModuleSize ?: return null)
    val wide = hypot(right.x - origin.x, right.y - origin.y)
    val high = hypot(bottom.x - origin.x, bottom.y - origin.y)
    if (wide < 1f || high < 1f) return null
    val (ux, uy) = (right.x - origin.x) / wide * out to (right.y - origin.y) / wide * out
    val (vx, vy) = (bottom.x - origin.x) / high * out to (bottom.y - origin.y) / high * out
    return listOf(PointF(origin.x - ux - vx, origin.y - uy - vy), PointF(right.x + ux - vx, right.y + uy - vy),
        PointF(right.x + bottom.x - origin.x + ux + vx, right.y + bottom.y - origin.y + uy + vy), PointF(bottom.x - ux + vx, bottom.y - uy + vy))
}

// Mutates only the viewer's private grayscale scratch buffer, once both passes have decoded, so that no code is read
// as text. The displayed image and the codes' content stay intact.
internal fun qrCodes(pixels: ScanPixels): List<FoundCode> {
    val source = PlanarYUVLuminanceSource(pixels.bytes, pixels.width, pixels.height, 0, 0,
        pixels.width, pixels.height, false)
    val hints = mapOf(DecodeHintType.TRY_HARDER to true)
    val codes = mutableListOf<Pair<com.google.zxing.Result, Boolean>>()
    for (luma in listOf(source, source.invert())) {
        try {
            QRCodeMultiReader().decodeMultiple(BinaryBitmap(HybridBinarizer(luma)), hints).forEach { codes += it to (luma !== source) }
        } catch (_: ReaderException) { /* Try inverted; single-code pages also work here. */ }
    }
    codes.forEach { (code, inverted) -> pixels.maskCode(code, inverted) }
    val found = mutableListOf<FoundCode>()
    for ((code, _) in codes) {
        val corners = corners(code) ?: continue
        val side = hypot(corners[1].x - corners[0].x, corners[1].y - corners[0].y)
        // Both passes can find the same one.
        if (found.none { it.text == code.text && hypot(it.corners[0].x - corners[0].x, it.corners[0].y - corners[0].y) < side / 2 }) found += FoundCode(code.text, corners)
    }
    return found
}

/** A word in a photo. [box]: in the pixels it was looked for in. [row]: words of one row stand beside each other. */
internal class FoundWord(val text: String, val box: Rect, val row: Int)

/** The [lines] as one reads them: from the top down, and what is at the same height from left to right. */
private fun inRows(lines: List<List<Pair<String, Rect>>>): List<FoundWord> {
    class Line(val words: List<Pair<String, Rect>>) {
        val top = words.minOf { it.second.top }
        val high = words.maxOf { it.second.bottom } - top
        val middle = top + high / 2
    }
    var row = 0
    val rows = lines.filter { it.isNotEmpty() }.map(::Line).sortedBy { it.middle }.let { sorted ->
        sorted.mapIndexed { at, line ->
            if (at > 0 && line.middle - sorted[at - 1].middle > maxOf(line.high, sorted[at - 1].high) / 2) row++
            row to line
        }
    }
    return rows.groupBy({ it.first }, { it.second }).toSortedMap().flatMap { (row, beside) ->
        beside.sortedBy { line -> line.words.minOf { it.second.left } }.flatMap { line -> line.words.map { (text, box) -> FoundWord(text, box, row) } }
    }
}

/** A language that printed text is read in. [sum]: SHA-256 of assets/tessdata/[name].traineddata. */
private class Printed(val name: String, val sum: String)

/** All of them are read at once, the most common one first. For one more, its file goes into assets/tessdata. */
private val languages = listOf(Printed("eng", "7d4322bd2a7749724879683fc3912cb542f19906c83bcc1a52132556427170b2"))
private const val LARGEST = 5_000_000L

// The packaged language models are the sole persistent scanner files.
// TessBaseAPI needs an ordinary file path and cannot open a compressed asset.
private fun installLanguages(context: Context): String {
    val root = File(context.noBackupFilesDir, "ocr")
    val folder = File(root, "tessdata")
    for (one in languages) {
        val language = File(folder, "${one.name}.traineddata")
        fun valid(file: File): Boolean {
            if (!file.isFile || file.length() !in 1..LARGEST) return false
            val digest = MessageDigest.getInstance("SHA-256")
            file.inputStream().use { input ->
                val buffer = ByteArray(32768)
                while (true) {
                    val n = input.read(buffer)
                    if (n < 0) break
                    digest.update(buffer, 0, n)
                }
            }
            return digest.digest().joinToString("") { "%02x".format(it) } == one.sum
        }
        if (valid(language)) continue
        check(folder.mkdirs() || folder.isDirectory)
        val temporary = File.createTempFile(one.name, ".tmp", folder)
        try {
            context.assets.open("tessdata/${one.name}.traineddata").use { input ->
                temporary.outputStream().use { input.copyTo(it) }
            }
            check(valid(temporary) && temporary.renameTo(language))
        } finally { temporary.delete() }
    }
    return root.absolutePath
}

// Confined to one scanner worker. No image URI, pixel data or recognized
// strings are persisted or sent to the Friends helper, system scanner or logs.
internal class FriendsRecognition(private val languagePath: () -> String) : Closeable {
    constructor(context: Context) : this({ installLanguages(context) })
    private var ocr: TessBaseAPI? = null
    private fun engine(): TessBaseAPI {
        ocr?.let { return it }
        val location = languagePath()
        val api = TessBaseAPI()
        try {
            check(api.init(location, languages.joinToString("+") { it.name }, TessBaseAPI.OEM_LSTM_ONLY))
            api.setDebug(false)
            api.setVariable("debug_file", "/dev/null")
            api.setVariable("user_defined_dpi", "160")
            ocr = api
            return api
        } finally { if (ocr == null) api.recycle() }
    }

    // Returns a Friends ID, printed or in a QR code. With anyCode, any QR code's content as it is.
    fun recognize(pixels: ScanPixels, live: Boolean = false, anyCode: Boolean = false): Scanned? {
        // Do not reinterpret an invalid QR (e.g. a URL) as printed text.
        qrCode(pixels, thorough = !live)?.let { code ->
            return (if (anyCode) code.text else scannedQrId(code.text))?.let { Scanned(it, code.rawBytes) }
        }
        val api = engine()
        val w = pixels.width
        val h = pixels.height
        try {
            if (live) {
                // The camera guide centers one printed ID. Restrict the OCR
                // pass to it, even when there is unrelated text around it.
                val range = minOf(h, maxOf(1, w / 4))
                val start = (h - range) / 2 * w
                api.pageSegMode = TessBaseAPI.PageSegMode.PSM_SINGLE_LINE
                api.setImage(pixels.bytes.copyOfRange(start, start + w * range), w, range, 1, w)
            } else {
                api.pageSegMode = if (w > h * 2) TessBaseAPI.PageSegMode.PSM_SINGLE_LINE
                    else TessBaseAPI.PageSegMode.PSM_SPARSE_TEXT
                api.setImage(pixels.bytes, w, h, 1, w)
            }
            return api.getUTF8Text()?.let(::scannedFriendsId)?.let { Scanned(it) }
        } finally { api.clear() }
    }

    // General image-viewer recognition deliberately returns the printed words
    // unchanged. It is local to the device and never uses the Friends ID
    // normalizer, which is only appropriate for the dedicated ID scanner.
    fun words(pixels: ScanPixels): List<FoundWord> {
        val api = engine()
        try {
            api.pageSegMode = TessBaseAPI.PageSegMode.PSM_SPARSE_TEXT
            api.setImage(pixels.bytes, pixels.width, pixels.height, 1, pixels.width)
            // This reads the picture. The iterator then says where each word is.
            if (api.getUTF8Text().isNullOrBlank()) return emptyList()
            val found = api.resultIterator ?: return emptyList()
            val lines = mutableListOf<MutableList<Pair<String, Rect>>>()
            try {
                found.begin()
                do {
                    if (lines.isEmpty() || found.isAtBeginningOf(TessBaseAPI.PageIteratorLevel.RIL_TEXTLINE)) lines += mutableListOf<Pair<String, Rect>>()
                    val text = found.getUTF8Text(TessBaseAPI.PageIteratorLevel.RIL_WORD)?.trim().orEmpty()
                    val box = found.getBoundingRect(TessBaseAPI.PageIteratorLevel.RIL_WORD)
                    // Patterns and other writing come out as words that it is hardly sure of.
                    if (text.isNotEmpty() && box != null && !box.isEmpty && found.confidence(TessBaseAPI.PageIteratorLevel.RIL_WORD) >= SURE) lines.last() += text to box
                } while (found.next(TessBaseAPI.PageIteratorLevel.RIL_WORD))
            } finally { found.delete() }
            return inRows(lines)
        } finally { api.clear() }
    }

    override fun close() {
        ocr?.recycle()
        ocr = null
    }
}
