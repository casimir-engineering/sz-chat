package org.telegram.friends

import android.graphics.Bitmap
import android.graphics.ImageDecoder
import app.shenzhen.friends.plugin.FriendsHost
import java.io.File

private const val SIDE = 2560
private const val SCREENSHOT = 1024 * 1024L
private val still = setOf("jpg", "jpeg", "png", "webp", "heic")
private const val AS_FILE = "file-"

/** The folder for one that was chosen as a file, among those of a message. It goes out as it is. */
internal fun placeOfFile(folder: File, index: Int) = File(folder, "$AS_FILE$index")

/** Whether it may go out smaller where that is done: a photo, but none that was chosen as a file. */
internal fun mayShrink(file: File) = file.extension.lowercase() in still && file.parentFile?.name?.startsWith(AS_FILE) != true

/** Photos for the chats of linked apps, small enough to be there soon. Other chats get them as they are. */
internal object SmallPhotos {
    private val known = mutableMapOf<File, File>()

    /** The smaller copy of [photo], or [photo] itself where it stays as it is. Always the same one, also after a restart, so that trying again sends nothing else. */
    @Synchronized fun of(photo: File): File {
        if (!mayShrink(photo)) return photo
        known[photo]?.let { if (it.isFile) return it }
        return (runCatching { copy(photo) }.getOrNull() ?: photo).also { known[photo] = it }
    }

    private fun copy(photo: File): File? {
        val size = photo.length()
        val png = photo.extension.lowercase() == "png"
        if (png && size <= SCREENSHOT) return null
        // Beside the photo, where that is a copy made for sending.
        val place = photo.parentFile?.takeIf { it.parentFile?.parentFile?.name == "Outgoing" }?.let { File(it.parentFile, "${it.name}-small") }
        val name = "${photo.nameWithoutExtension}.jpg"
        place?.let { File(it, name) }?.takeIf { it.isFile }?.let { return it }
        var moving = false
        val picture = ImageDecoder.decodeBitmap(ImageDecoder.createSource(photo)) { decoder, info, _ ->
            moving = info.isAnimated
            fit(decoder, info, SIDE)
        }
        if (moving || seeThrough(picture)) return null
        val folder = (place ?: File(FriendsHost.newOutgoingFolder(), "0")).apply { mkdirs() }
        val part = File(folder, "$name.part")
        val made = File(folder, name)
        try {
            asJpeg(picture, part)
            if (part.length() <= size / 3 * 2 && part.renameTo(made)) return made
        } finally { part.delete() }
        folder.delete()
        if (place == null) folder.parentFile?.delete()
        return null
    }

    // JPEG would fill it with white.
    private fun seeThrough(picture: Bitmap): Boolean {
        if (!picture.hasAlpha()) return false
        val row = IntArray(picture.width)
        return (0 until picture.height).any { y -> picture.getPixels(row, 0, row.size, 0, y, row.size, 1); row.any { it ushr 24 < 250 } }
    }
}
