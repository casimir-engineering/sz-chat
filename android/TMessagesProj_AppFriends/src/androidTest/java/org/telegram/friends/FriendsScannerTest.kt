package org.telegram.friends

import android.util.Base64
import android.graphics.*
import com.google.zxing.BarcodeFormat
import com.google.zxing.qrcode.QRCodeWriter

// No activity, permissions, camera, real QR, account, or network needed.
internal fun runFriendsScannerTest(languageRoot: String): String {
    val expected = "cottage-violet"
    val paper = requireNotNull(BitmapFactory.decodeFile("$languageRoot/test.png"))
    try {
        FriendsRecognition { languageRoot }.use { engine ->
            val pixels = ScanPixels.image(paper)
            check(scannedFriendsId(expected) == expected) { "Missing Friends ID dictionary" }
            check(qrPayload(pixels) == null)
            check(engine.recognize(pixels, live = true)?.text == expected) { "Camera OCR failed" }
            check(engine.recognize(pixels)?.text == expected) { "Image OCR failed" }
            val dark = ByteArray(pixels.bytes.size) { pixels.bytes[it].toInt().inv().toByte() }
            check(engine.recognize(ScanPixels(dark, 1080, 1080))?.text == expected) { "Dark image OCR failed" }
            // Simulate the Y plane from a sensor mounted sideways, with row padding.
            val stride = 1472
            val plane = java.nio.ByteBuffer.allocate(1080 * stride)
            for (y in 0 until 1080) for (x in 0 until 1080)
                plane.put((1079 - x) * stride + 180 + y, dark[y * 1080 + x])
            val frame = ScanPixels.camera(plane, 1440, 1080, stride, 90)
            check(engine.recognize(frame, live = true)?.text == expected) { "Rotated dark ID failed" }
            val png = Base64.decode(friendsIdQr(expected).substringAfter(','), Base64.DEFAULT)
            val generated = requireNotNull(BitmapFactory.decodeByteArray(png, 0, png.size))
            try {
                check(engine.recognize(ScanPixels.image(generated))?.text == expected) { "Profile QR round trip failed" }
            } finally { generated.recycle() }
            val examples = mapOf(expected to expected, "abacus-ability-zoology" to "abacus-ability-zoology",
                "@COTTAGE-VIOLET" to expected, "https://example.com/" to null,
                "arnber-fa1con" to null, "amber-falcon\ncottage-violet" to null)
            for ((value, valid) in examples) {
                val matrix = QRCodeWriter().encode(value, BarcodeFormat.QR_CODE, 1080, 1080)
                val data = ByteArray(1080 * 1080) { if (matrix[it % 1080, it / 1080]) 0 else -1 }
                val qr = ScanPixels(data, 1080, 1080)
                check(qrPayload(qr) == value)
                check(engine.recognize(qr)?.text == valid) { "QR validation failed" }
            }
        }
        return "PASS OCR camera crop and rotated frame, OCR light and dark images, QR 2 and 3 words, URL rejected"
    } finally { paper.recycle() }
}
