package org.telegram.friends

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.ImageDecoder
import android.media.MediaMetadataRetriever
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.withContext
import java.io.File

private const val PREVIEW_SIDE = 512
private const val PREVIEW_BYTES = 512 * 1024L

/** Runs [send] with a small JPEG for each photo and video among [files]. The library has read them once [send] returns. */
internal suspend fun withPreviews(files: List<File>, send: suspend (Map<File, File>) -> Unit) {
    val photos = files.filter { it.extension.lowercase() in pictureForms + videoForms }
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

internal val videoForms = setOf("mp4", "m4v", "mov", "webm", "mkv", "3gp")

// Its first picture, turned the way the video plays.
internal fun frame(video: File, side: Int = PREVIEW_SIDE): Bitmap = MediaMetadataRetriever().run {
    try {
        setDataSource(video.path)
        checkNotNull(getScaledFrameAtTime(0, MediaMetadataRetriever.OPTION_CLOSEST_SYNC, side, side))
    } finally { release() }
}

// One that can't be read is sent all the same, without a picture.
private fun preview(photo: File, target: File): File? = runCatching {
    jpeg(photo, target, PREVIEW_SIDE)
    target.takeIf { it.length() <= PREVIEW_BYTES }
}.getOrNull()

/** [photo] as a JPEG of at most [limit] bytes, as large as that allows. */
internal fun photoWithin(photo: File, target: File, limit: Long): File {
    for (side in listOf(2560, 1920, 1280, 800)) {
        jpeg(photo, target, side)
        if (target.length() <= limit) return target
    }
    error("This photo is too large.")
}

internal fun jpeg(photo: File, target: File, side: Int) {
    val picture = if (photo.extension.lowercase() in videoForms) frame(photo) else ImageDecoder.decodeBitmap(ImageDecoder.createSource(photo)) { decoder, info, _ ->
        fit(decoder, info, side)
    }
    asJpeg(picture, target)
}

/** Has a picture read at most [side] wide and high. */
internal fun fit(decoder: ImageDecoder, info: ImageDecoder.ImageInfo, side: Int) {
    val longest = maxOf(info.size.width, info.size.height)
    require(longest in 1..32768)
    if (longest > side) decoder.setTargetSize((info.size.width * side / longest).coerceAtLeast(1),
        (info.size.height * side / longest).coerceAtLeast(1))
    decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
}

/** Writes a picture without any notes, in the colors that every screen shows alike. */
internal fun asJpeg(picture: Bitmap, target: File) {
    // JPEG has no transparency, which would turn black.
    val flat = Bitmap.createBitmap(picture.width, picture.height, Bitmap.Config.ARGB_8888)
    Canvas(flat).apply { drawColor(Color.WHITE); drawBitmap(picture, 0f, 0f, null) }
    target.outputStream().use { check(flat.compress(Bitmap.CompressFormat.JPEG, 82, it)) }
}
