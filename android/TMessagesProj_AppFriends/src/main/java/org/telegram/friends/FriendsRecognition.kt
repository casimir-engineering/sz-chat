package org.telegram.friends

import android.content.Context
import android.graphics.Bitmap
import android.graphics.ImageDecoder
import android.graphics.Rect
import android.net.Uri
import com.google.zxing.BinaryBitmap
import com.google.zxing.DecodeHintType
import com.google.zxing.PlanarYUVLuminanceSource
import com.google.zxing.ReaderException
import com.google.zxing.common.HybridBinarizer
import com.google.zxing.qrcode.QRCodeReader
import com.googlecode.tesseract.android.TessBaseAPI
import java.io.Closeable
import java.io.File
import java.nio.ByteBuffer
import java.security.MessageDigest

private const val MODEL = "7d4322bd2a7749724879683fc3912cb542f19906c83bcc1a52132556427170b2"
private const val MAX_SIDE = 2200

internal class ScanPixels(val bytes: ByteArray, val width: Int, val height: Int) {
    init {
        require(width in 1..MAX_SIDE && height in 1..MAX_SIDE && bytes.size == width * height)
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

internal fun qrPayload(pixels: ScanPixels, thorough: Boolean = false): String? {
    val hints = if (thorough) mapOf(DecodeHintType.TRY_HARDER to true) else null
    val source = PlanarYUVLuminanceSource(pixels.bytes, pixels.width, pixels.height, 0, 0,
        pixels.width, pixels.height, false)
    for (luma in listOf(source, source.invert())) {
        try {
            return QRCodeReader().decode(BinaryBitmap(HybridBinarizer(luma)), hints).text
        } catch (_: ReaderException) { /* Try inverted or printed text. */ }
    }
    return null
}

// The packaged language model is the sole persistent scanner file.
// TessBaseAPI needs an ordinary file path and cannot open a compressed asset.
private fun installLanguage(context: Context): String {
    val root = File(context.noBackupFilesDir, "ocr")
    val folder = File(root, "tessdata")
    val language = File(folder, "eng.traineddata")
    fun valid(file: File): Boolean {
        if (!file.isFile || file.length() !in 1..5_000_000L) return false
        val digest = MessageDigest.getInstance("SHA-256")
        file.inputStream().use { input ->
            val buffer = ByteArray(32768)
            while (true) {
                val n = input.read(buffer)
                if (n < 0) break
                digest.update(buffer, 0, n)
            }
        }
        return digest.digest().joinToString("") { "%02x".format(it) } == MODEL
    }
    if (!valid(language)) {
        check(folder.mkdirs() || folder.isDirectory)
        val temporary = File.createTempFile("eng", ".tmp", folder)
        try {
            context.assets.open("tessdata/eng.traineddata").use { input ->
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
    constructor(context: Context) : this({ installLanguage(context) })
    private var ocr: TessBaseAPI? = null
    private fun engine(): TessBaseAPI {
        ocr?.let { return it }
        val location = languagePath()
        val api = TessBaseAPI()
        try {
            check(api.init(location, "eng", TessBaseAPI.OEM_LSTM_ONLY))
            api.setDebug(false)
            api.setVariable("debug_file", "/dev/null")
            api.setVariable("user_defined_dpi", "160")
            ocr = api
            return api
        } finally { if (ocr == null) api.recycle() }
    }

    fun recognize(pixels: ScanPixels, live: Boolean = false): String? {
        // Do not reinterpret an invalid QR (e.g. a URL) as printed text.
        qrPayload(pixels, thorough = !live)?.let { return scannedQrId(it) }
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
            return api.getUTF8Text()?.let(::scannedFriendsId)
        } finally { api.clear() }
    }

    override fun close() {
        ocr?.recycle()
        ocr = null
    }
}
