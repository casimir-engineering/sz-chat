package org.telegram.friends

import android.content.Context
import android.graphics.Bitmap
import android.graphics.ImageDecoder
import android.net.Uri
import app.shenzhen.friends.notify.Request
import app.shenzhen.friends.plugin.FriendsHost
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.util.UUID

/** [words]: the notification says more than that a photo came, for example what was written under it. */
internal class NoticePhoto(val uri: Uri, val type: String, val words: Boolean)

/**
 * The photos in notifications, as in Telegram's NotificationsController: the system shows each in place of its message.
 * It gets a small copy, which is there for as long as the notification is.
 */
internal object NoticePhotos {
    private const val LONGEST = 1000
    private const val FOLDER = "notice-"

    private fun root(context: Context) = File(context.cacheDir, "szfriends-share")

    /** Which of these may be a photo. A friend's words come as a message, and those of linked chats too, whatever they are. */
    fun wanted(item: Request) = item.kind == "file" || item.kind == "group" || item.key.startsWith("message:") && isLinkedRef(item.thread)

    /** The photos of these messages of one chat, by the keys of their requests, and null for those without. Asking marks nothing as read. */
    suspend fun of(context: Context, tag: String, batch: List<Request>): Map<String, NoticePhoto?> {
        val asked = batch.filter(::wanted)
        if (asked.isEmpty()) return emptyMap()
        // Where the person wants no words in notifications, there is no photo either.
        if (snapshotOf("settings")?.optJSONObject("notifications")?.optJSONObject("preview")?.optBoolean("value") != true) return asked.associate { it.key to null }
        val chat = asked.last().thread
        val found = FriendsHost.call("conversation_media", JSONObject().put("conversation_id", chat).put("kind", "media").put("limit", 20))
            .entries("items")
        val group = chat.startsWith("group:")
        val items = if (!group) found else groupBubbles(JSONObject().put("state", "active").put("messages", JSONArray(found)))
            .asReversed().filter { it.string("kind") != "day" }
        return asked.associate { request ->
            val id = if (group) request.historyId.orEmpty() else request.key.substringAfter(':')
            val at = items.indexOfFirst { id.isNotEmpty() && it.string("item_id") == id }
            val item = items.getOrNull(at)?.takeIf { it.string("direction") != "out" && isPhotoOrVideo(it) && !isVideo(it) } ?: return@associate request.key to null
            val (file, type) = copy(context, tag, item) ?: return@associate request.key to null
            // One notification can stand for several files, and is named after the first.
            val several = request.kind == "file" && items.take(at).any { it.string("direction") != "out" }
            request.key to NoticePhoto(shared(context, file), type, several || item.string("caption").isNotBlank())
        }
    }

    private fun copy(context: Context, tag: String, item: JSONObject): Pair<File, String>? {
        val places = listOf(item.optJSONObject("file"), item.optJSONObject("thumbnail")).map { it?.string("path").orEmpty() }
        val picture = places.filter(String::isNotBlank).firstNotNullOfOrNull { runCatching { read(it) }.getOrNull() } ?: return null
        val clear = picture.hasAlpha()
        val file = File(File(root(context), FOLDER + tag).apply { mkdirs() }, UUID.randomUUID().toString() + if (clear) ".png" else ".jpg")
        return try {
            check(file.outputStream().use { picture.compress(if (clear) Bitmap.CompressFormat.PNG else Bitmap.CompressFormat.JPEG, 85, it) })
            file to if (clear) "image/png" else "image/jpeg"
        } catch (_: Exception) {
            file.delete()
            null
        } finally { picture.recycle() }
    }

    private fun read(path: String) = ImageDecoder.decodeBitmap(ImageDecoder.createSource(privateFile(path))) { decoder, info, _ ->
        val longest = maxOf(info.size.width, info.size.height)
        require(longest in 1..32768)
        if (longest > LONGEST) decoder.setTargetSize((info.size.width * LONGEST / longest).coerceAtLeast(1),
            (info.size.height * LONGEST / longest).coerceAtLeast(1))
        decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
    }

    /** The copies for all other notifications go: those were read, dismissed, or hidden when the app locked. */
    fun keepOnly(context: Context, tags: Set<String>) {
        root(context).listFiles()?.filter { it.name.startsWith(FOLDER) && it.name.removePrefix(FOLDER) !in tags }?.forEach { it.deleteRecursively() }
    }
}
