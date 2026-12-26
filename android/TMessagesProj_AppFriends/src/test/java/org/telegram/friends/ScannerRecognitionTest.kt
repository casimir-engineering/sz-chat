package org.telegram.friends

import com.google.zxing.BarcodeFormat
import com.google.zxing.qrcode.QRCodeWriter
import org.junit.Assert.*
import org.junit.Test
import java.nio.ByteBuffer

class ScannerRecognitionTest {
    @Test fun strictQrNeverRepairsOpticalErrorsOrHandlesLinks() {
        for (value in listOf("cottage-violet", "@COTTAGE-VIOLET", "cottage‑violet", "@Cottage‐Violet")) {
            assertEquals("cottage-violet", scannedQrId(value))
        }
        assertEquals("abacus-ability-zoology", scannedQrId("abacus-ability-zoology"))
        for (value in listOf("arnber-fa1con", "arnber-falcon", "friends id: amber-falcon",
                "amber-falcon\ncottage-violet", "https://example.com/cottage-violet", "amber falcon",
                "cottage-violet/cottage-violet", "cottage-violet\n", "cottage\u200B-violet", "cottage-unknownword")) {
            assertNull(value, scannedQrId(value))
        }
    }

    @Test fun readsQrBothLightAndDarkOnDeviceWithoutStartingOcr() {
        for ((source, expected) in mapOf("cottage-violet" to "cottage-violet",
                "@ABACUS-ABILITY-ZOOLOGY" to "abacus-ability-zoology", "https://example.com/" to null,
                "amber-falcon\ncottage-violet" to null)) {
            val matrix = QRCodeWriter().encode(source, BarcodeFormat.QR_CODE, 320, 320)
            for (reverse in listOf(false, true)) {
                val pixels = ScanPixels(ByteArray(320 * 320) { if (matrix[it % 320, it / 320] xor reverse) 0 else -1 }, 320, 320)
                FriendsRecognition { error("Never initialize OCR for a recognized QR") }.use { scanner ->
                    assertEquals(expected, scanner.recognize(pixels))
                }
            }
        }
    }

    @Test fun imageViewerFindsMultipleNormalAndInvertedQrCodes() {
        val left = QRCodeWriter().encode("https://example.com/a?x=1&y=2", BarcodeFormat.QR_CODE, 320, 320)
        val right = QRCodeWriter().encode("Line one\r\nLine two", BarcodeFormat.QR_CODE, 320, 320)
        val pixels = ByteArray(640 * 320)
        for (y in 0 until 320) for (x in 0 until 640) {
            val black = if (x < 320) left[x, y] else !right[x - 320, y]
            pixels[y * 640 + x] = if (black) 0 else -1
        }
        assertEquals(setOf("https://example.com/a?x=1&y=2", "Line one\r\nLine two"),
            qrCodes(ScanPixels(pixels, 640, 320)).map { it.text }.toSet())
    }

    @Test fun masksSymbolsWithoutErasingAdjacentText() {
        val symbol = QRCodeWriter().encode("two words", BarcodeFormat.QR_CODE, 290, 290)
        for (inverted in listOf(false, true)) {
            val raster = ByteArray(290 * 370) { -1 }
            raster[40] = 0 // A mark outside the QR area.
            for (y in 0 until 290) for (x in 0 until 290) {
                raster[(y + 80) * 290 + x] = if (symbol[x, y] xor inverted) 0 else -1
            }
            val page = ScanPixels(raster, 290, 370)
            assertEquals(listOf("two words"), qrCodes(page).map { it.text })
            assertEquals(0, raster[40].toInt())
            assertEquals(1, raster.count { it.toInt() != -1 })
        }
    }

    @Test fun squareCameraCropHandlesPaddingAndAllDeviceRotations() {
        // 5x3 source with a three-byte row pad.
        val source = byteArrayOf(0,1,2,3,0,0,0,0, 0,4,5,6,0,0,0,0, 0,7,8,9,0)
        fun pixels(angle: Int) = ScanPixels.camera(ByteBuffer.wrap(source), 5, 3, 8, angle).bytes
        assertArrayEquals(byteArrayOf(1,2,3,4,5,6,7,8,9), pixels(0))
        assertArrayEquals(byteArrayOf(7,4,1,8,5,2,9,6,3), pixels(90))
        assertArrayEquals(byteArrayOf(9,8,7,6,5,4,3,2,1), pixels(180))
        assertArrayEquals(byteArrayOf(3,6,9,2,5,8,1,4,7), pixels(270))
        assertThrows(IllegalArgumentException::class.java) { pixels(15) }
    }
}
