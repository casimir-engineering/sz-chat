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
