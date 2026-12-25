package org.telegram.friends

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.RectF
import androidx.compose.ui.graphics.toArgb
import androidx.core.graphics.ColorUtils
import app.shenzhen.friends.notify.Request
import app.shenzhen.friends.plugin.FriendsHost
import coil3.ImageLoader
import coil3.request.ImageRequest
import coil3.request.SuccessResult
import coil3.request.allowHardware
import coil3.svg.SvgDecoder
import coil3.toBitmap
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull
import org.json.JSONObject
import java.io.File
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicReference

/**
 * The pictures of one notification: the chat's, and in a group those of the people who wrote. What wasn't found out in
 * time is missing, and gives the initials for now. [mark] says which picture of the chat they were read from.
 * [pictured]: the writers who have more than initials. [photos]: those that were sent, by the key of their request. Null for
 * a message without one, and a message that nobody could look at in time isn't there.
 */
internal class NoticeFaces(
    private val size: Int, val mark: String? = null,
    private val chat: Bitmap? = null, private val writers: Map<NoticeWriter, Bitmap> = emptyMap(),
    private val pictured: Set<NoticeWriter> = emptySet(), private val photos: Map<String, NoticePhoto?> = emptyMap(),
) {
    fun chat(title: String) = chat ?: NoticePictures.initials(size, null, title)
    fun of(writer: NoticeWriter) = writers[writer] ?: NoticePictures.initials(size, null, writer.name)
    fun covers(people: Set<NoticeWriter>, items: List<Request>) = chat != null && writers.keys.containsAll(people) &&
        items.all { it.key in photos || !NoticePhotos.wanted(it) }
    fun photo(item: Request) = photos[item.key]
    fun initialsOnly(people: Set<NoticeWriter>) = people - pictured
    operator fun plus(newer: NoticeFaces) = NoticeFaces(size, newer.mark ?: mark, newer.chat ?: chat, writers + newer.writers, pictured + newer.pictured,
        photos + newer.photos)
}

/** [id]: their own in the group of a linked app, where the library tells it. */
internal data class NoticeWriter(val name: String, val id: String?)

/** Who wrote in a group, as the notification names them. Null outside a group, and where only the group is named. */
internal fun noticeWriter(item: Request, group: Boolean) =
    if (group) item.body.substringBefore(": ", "").ifBlank { null }?.let { NoticeWriter(it, item.senderId?.ifBlank { null }) } else null

/**
 * Pictures for notifications: the photo or animal that the chat list shows, otherwise the initials. There is always one,
 * because some phones leave the place empty instead of drawing something of their own.
 */
internal object NoticePictures {
    /** The picture of a chat as the app knows it now. */
    fun known(thread: String): JSONObject? {
        if (thread.startsWith("group:")) return GroupPictures.of(thread.removePrefix("group:"))
        return FriendsHost.list.value?.entries("rows")
            ?.firstOrNull { it.string("conversation_id") == thread }?.optJSONObject("avatar")
    }

    /** Changes when another picture is to be drawn, also when the file of the same one has arrived. */
    fun mark(thread: String) = mark(known(thread))

    private fun mark(avatar: JSONObject?) = avatar?.let { "$it ${it.string("kind") == "image" && File(it.string("path")).isFile}" }.orEmpty()

    // A question to the library has no time limit of its own, and one that is under way can't be called off. So it goes on
    // here, by itself, and nobody waits longer than they want to.
    private val reading = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    fun size(context: Context) = (48 * context.resources.displayMetrics.density).toInt().coerceIn(48, 192)

    /** What is known after [wait] milliseconds at the latest. */
    suspend fun of(context: Context, latest: Request, writers: Set<NoticeWriter>, wait: Long, photos: suspend () -> Map<String, NoticePhoto?>): NoticeFaces {
        val size = size(context)
        val avatar = known(latest.thread)
        val mark = mark(avatar)
        val chat = AtomicReference<Bitmap>()
        val drawn = ConcurrentHashMap<NoticeWriter, Bitmap>()
        val pictured = ConcurrentHashMap.newKeySet<NoticeWriter>()
        val sent = AtomicReference<Map<String, NoticePhoto?>>(emptyMap())
        val work = reading.launch {
            launch { attempt { photos() }.orEmpty().let(sent::set) }
            launch { attempt { draw(context, size, avatar, latest.title) }?.let(chat::set) }
            if (writers.isNotEmpty()) attempt { people(latest.thread, writers) }?.let { known ->
                for (writer in writers) launch {
                    val has = hasPicture(known[writer])
                    attempt { draw(context, size, known[writer], writer.name) }?.let {
                        drawn[writer] = it
                        if (has) pictured += writer
                    }
                }
            }
        }
        withTimeoutOrNull(wait) { work.join() }
        work.cancel()
        return NoticeFaces(size, mark, chat.get(), drawn.toMap(), pictured.toSet(), sent.get())
    }

    /** Whether a picture of one of these people has arrived. */
    suspend fun arrived(thread: String, writers: Set<NoticeWriter>): Boolean {
        val look = reading.async { attempt { people(thread, writers) }?.values?.any(::hasPicture) == true }
        return withTimeoutOrNull(5_000) { look.await() } == true
    }

    private fun hasPicture(avatar: JSONObject?) = avatar != null &&
        (avatar.string("kind") == "image" && File(avatar.string("path")).isFile || AnimalPictures.of(avatar) != null)

    private suspend fun <T> attempt(work: suspend () -> T): T? = try { work() }
        catch (cancel: CancellationException) { throw cancel }
        catch (_: Exception) { null }

    /** Pictures of the people in a group. Where only their name is known, one that two people have gets none: it could be the wrong one. */
    private suspend fun people(thread: String, writers: Set<NoticeWriter>): Map<NoticeWriter, JSONObject> {
        val found = mutableListOf<Triple<String, String, JSONObject?>>()
        var everybody = true
        if (thread.startsWith("group:")) {
            val friends = FriendsHost.list.value?.entries("rows").orEmpty().associateBy { it.string("conversation_id") }
            val group = snapshotOf("group_conversation", JSONObject().put("group_id", thread.removePrefix("group:")))
            for (row in group?.entries("messages").orEmpty()) {
                val id = row.string("sender_conversation_id")
                if (!row.optBoolean("outgoing")) found += Triple(row.string("sender"), id, friends[id]?.optJSONObject("avatar"))
            }
        } else if (isAppRef(thread)) {
            var offset = 0
            for (page in 1..5) {
                val answer = FriendsHost.call("conversation_members", JSONObject().put("conversation_id", thread).put("offset", offset))
                val members = answer.entries("members")
                members.filterNot { it.optBoolean("self") }
                    .mapTo(found) { Triple(it.string("name"), it.string("id"), it.optJSONObject("avatar")) }
                offset += members.size
                everybody = !answer.optBoolean("more") && offset >= answer.optInt("member_count")
                if (members.isEmpty() || !answer.optBoolean("more") || writers.all { it.id != null && found.any { person -> person.second == it.id } }) break
            }
        }
        return writers.mapNotNull { writer ->
            // Somebody of the same name may be among those not listed yet.
            val same = found.filter { if (writer.id != null) it.second == writer.id else everybody && it.first == writer.name }
            same.lastOrNull()?.third?.takeIf { same.distinctBy { it.second }.size == 1 }?.let { writer to it }
        }.toMap()
    }

    private suspend fun draw(context: Context, size: Int, avatar: JSONObject?, name: String): Bitmap {
        if (avatar?.string("kind") == "image") roundPicture(avatar.string("path"), size)?.let { return it }
        AnimalPictures.of(avatar)?.let { animal(context, it, size) }?.let { return it }
        return initials(size, avatar, name)
    }

    /** The same letters and color as in the list, where it has some. */
    fun initials(size: Int, avatar: JSONObject?, name: String): Bitmap {
        val own = avatar?.takeIf { it.string("initials").isNotBlank() } ?: initialsAvatar(name)
        val color = runCatching { Color.parseColor(own.string("color")) }.getOrDefault(0xff4f6097.toInt())
        return disc(size, color) { paint ->
            paint.textSize = size * 0.39f
            paint.textAlign = Paint.Align.CENTER
            paint.color = Color.WHITE
            drawText(own.string("initials").legible(), size / 2f, size / 2f - (paint.ascent() + paint.descent()) / 2, paint)
        }
    }

    private suspend fun animal(context: Context, animal: Animal, size: Int): Bitmap? {
        val side = (size * .8f).toInt()
        val loader = ImageLoader.Builder(context).memoryCache(null).diskCache(null).build()
        val image = try {
            val request = ImageRequest.Builder(context).data(animal.file).size(side, side).allowHardware(false)
                .decoderFactory(SvgDecoder.Factory()).build()
            (withTimeoutOrNull(1_000) { loader.execute(request) } as? SuccessResult)?.image?.toBitmap() ?: return null
        } finally { loader.shutdown() }
        val edge = (size - side) / 2f
        return disc(size, ColorUtils.blendARGB(Color.WHITE, animal.color.toArgb(), .25f)) {
            drawBitmap(image, null, RectF(edge, edge, size - edge, size - edge), it)
        }
    }

    private fun disc(size: Int, color: Int, content: Canvas.(Paint) -> Unit): Bitmap =
        Bitmap.createBitmap(size, size, Bitmap.Config.ARGB_8888).also { image ->
            val paint = Paint(Paint.ANTI_ALIAS_FLAG or Paint.FILTER_BITMAP_FLAG)
            paint.color = color
            Canvas(image).apply {
                drawCircle(size / 2f, size / 2f, size / 2f, paint)
                content(paint)
            }
        }
}
