package org.telegram.friends

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.ImageDecoder
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.withContext
import java.io.File

private const val PREVIEW_SIDE = 512
private const val PREVIEW_BYTES = 512 * 1024L

/** Runs [send] with a small JPEG for each photo among [files]. The library has read them once [send] returns. */
internal suspend fun withPreviews(files: List<File>, send: suspend (Map<File, File>) -> Unit) {
    val photos = files.filter { it.extension.lowercase() in pictureForms }
    if (photos.isEmpty()) return send(emptyMap())
    val folder = withContext(Dispatchers.IO) { FriendsHost.newOutgoingFolder() }
    try {
        val previews = withContext(Dispatchers.IO) {
            photos.withIndex().mapNotNull { (index, photo) -> preview(photo, File(folder, "$index.jpg"))?.let { photo to it } }.toMap()
        }
        send(previews)
    } finally {
        withContext(NonCancellable + Dispatchers.IO) { folder.deleteRecursively() }
    }
}

// A photo that can't be read is sent all the same, without one.
private fun preview(photo: File, target: File): File? = runCatching {
    val picture = ImageDecoder.decodeBitmap(ImageDecoder.createSource(photo)) { decoder, info, _ ->
        val longest = maxOf(info.size.width, info.size.height)
        require(longest in 1..32768)
        if (longest > PREVIEW_SIDE) decoder.setTargetSize((info.size.width * PREVIEW_SIDE / longest).coerceAtLeast(1),
            (info.size.height * PREVIEW_SIDE / longest).coerceAtLeast(1))
        decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
    }
    // JPEG has no transparency, which would turn black.
    val flat = Bitmap.createBitmap(picture.width, picture.height, Bitmap.Config.ARGB_8888)
    Canvas(flat).apply { drawColor(Color.WHITE); drawBitmap(picture, 0f, 0f, null) }
    target.outputStream().use { check(flat.compress(Bitmap.CompressFormat.JPEG, 82, it)) }
    target.takeIf { it.length() <= PREVIEW_BYTES }
}.getOrNull()
