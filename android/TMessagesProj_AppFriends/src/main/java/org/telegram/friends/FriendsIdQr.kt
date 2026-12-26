package org.telegram.friends

import android.graphics.Bitmap
import android.graphics.Color
import android.util.Base64
import com.google.zxing.BarcodeFormat
import com.google.zxing.EncodeHintType
import com.google.zxing.qrcode.QRCodeWriter
import com.google.zxing.qrcode.decoder.ErrorCorrectionLevel
import java.io.ByteArrayOutputStream

/** Encode only the public Friends ID. No keys, URLs or one-time codes. */
internal fun friendsIdBitmap(value: String): Bitmap {
    require(value.length in 3..128 && value.matches(Regex("[a-z]+(-[a-z]+){1,2}")))
    return qrBitmap(value)
}

internal fun qrBitmap(value: String): Bitmap {
    val hints = mutableMapOf<EncodeHintType, Any>(EncodeHintType.MARGIN to 4, EncodeHintType.ERROR_CORRECTION to ErrorCorrectionLevel.M)
    // Otherwise it would write "?" for everything outside Latin.
    if (value.any { it.code > 126 }) hints[EncodeHintType.CHARACTER_SET] = "UTF-8"
    val bits = QRCodeWriter().encode(value, BarcodeFormat.QR_CODE, 512, 512, hints)
    val pixels = IntArray(bits.width * bits.height) { i ->
        if (bits[i % bits.width, i / bits.width]) Color.BLACK else Color.WHITE
    }
    return Bitmap.createBitmap(pixels, bits.width, bits.height, Bitmap.Config.ARGB_8888)
}

internal fun friendsIdQr(value: String): String {
    val bitmap = friendsIdBitmap(value)
    val output = ByteArrayOutputStream()
    try {
        check(bitmap.compress(Bitmap.CompressFormat.PNG, 100, output))
    } finally {
        bitmap.recycle()
    }
    return "data:image/png;base64," + Base64.encodeToString(output.toByteArray(), Base64.NO_WRAP)
}
