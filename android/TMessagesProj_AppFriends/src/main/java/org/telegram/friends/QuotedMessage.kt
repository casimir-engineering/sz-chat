package org.telegram.friends

import androidx.compose.runtime.Composable
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.rememberCoroutineScope
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import org.json.JSONObject

private const val YOU = "You"
/** So many messages before an answer, and not longer ago than a day: there a photo that it only calls "Photo" is looked for. */
private const val NEAR = 25
private const val DAY = 86_400_000L
/** Words found more often than this say too little. */
private const val MOST_HITS = 200
/** Words of this length are hardly the same by accident. */
private const val LONG = 12

/** What an answer calls a message without words. Linked apps write it in their own language. */
private enum class Wordless(vararg val names: String) {
    PHOTO("photo", "picture", "image", "图片", "圖片", "照片", "相片"),
    VIDEO("video", "视频", "視頻", "影片"),
    VOICE("voice", "voice message", "语音", "語音", "语音消息"),
    STICKER("sticker", "动画表情", "動畫表情", "表情", "貼圖"),
}

/**
 * Finds the message somebody answered where the answer doesn't name it: other apps give only its words and who wrote it.
 * [rows]: the messages loaded, newest first; [more]: there are earlier ones. [title]: the other person in a chat of two.
 */
internal class QuotedMessages(
    private val scope: HistoryScope, private val rows: List<JSONObject>, private val more: Boolean, private val title: String,
    private val extended: Boolean, private val linkedGroup: Boolean = false, private val quoteOriginal: Boolean = false,
    private val search: suspend (JSONObject) -> JSONObject,
) {
    /** Null unless exactly one message clearly fits. */
    suspend fun find(answer: JSONObject): String? {
        val quote = answer.optJSONObject("quote")
        val words = quote?.string("text").orEmpty().ifBlank { splitCaption(answer.string("text"))?.quote.orEmpty() }
        val at = rows.indexOfFirst { it.string("item_id") == answer.string("item_id") }
        if (words.isBlank() || at < 0) return null
        val author = Author(quote?.string("sender").orEmpty())
        if (author.ambiguous) return null
        // Without the sign or bracket before it: "📷 Photo", "[Photo]".
        val name = words.dropWhile { !it.isLetterOrDigit() }.trimEnd(' ', '\n', ']', '】').lowercase()
        val wordless = Wordless.entries.firstOrNull { name in it.names }
        return try {
            when {
                wordless != null -> near(wordless, line(words), author, at)
                !more && scope.direct?.let(::isAppRef) == true -> originalHere(words, author, at)
                else -> said(words, author, at)
            }
        }
            catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { null }
    }

    /** With all earlier rows loaded, compare original text before the answer. Search excerpts can be translated. */
    private fun originalHere(words: String, author: Author, at: Int): String? {
        val wanted = line(words)
        return rows.asSequence().drop(at + 1).filter { row ->
            val kind = row.string("kind")
            (kind == "message" || kind == "transfer") && author.wrote(row) &&
                same(line(sharedCard(row)?.string("title") ?: replyExcerpt(row)), wanted)
        }.take(2).toList().singleOrNull()?.string("item_id")?.takeIf { it.isNotBlank() }
    }

    /** By its words, among all messages of the chat that are on this phone. */
    private suspend fun said(words: String, author: Author, at: Int): String? {
        if (!author.canSearch) return null
        val wanted = line(words)
        val query = wanted.removeSuffix("…").take(200).dropLastWhile { it.isHighSurrogate() }.trim()
        if (query.isEmpty()) return null
        // The answer itself, and what was written after it.
        val after = rows.take(at + 1).map { it.string("item_id") }.toSet()
        val sent = rows[at].optLong("sent_ms")
        var page = HistoryPage()
        while (true) {
            val request = scope.request(query, page.offset, extended)
            if (quoteOriginal) request.put("quote_original", true)
            val reply = search(request)
            // Older helpers filter displayed hits after filling the raw linked page.
            if (quoteOriginal && reply.optBoolean("more") && !reply.has("next_offset")) {
                reply.put("next_offset", page.offset + request.getInt("limit"))
            }
            page = page.append(scope, reply, extended)
            val fits = page.hits.filter { hit ->
                hit.string("message_id") !in after && (sent <= 0 || hit.optLong("timestamp_ms") <= sent) &&
                    (author.wroteHit(hit) || !linkedGroup && !author.known && wanted.length >= LONG) &&
                    same(line(hit.entries("excerpt").joinToString("") { it.string("text") }), wanted)
            }
            if (fits.size > 1) return null
            if (!page.more) return fits.singleOrNull()?.string("message_id")?.takeIf { extended || page.hits.size < 50 }
            if (page.offset >= MOST_HITS) return null
        }
    }

    /** The only one of its kind shortly before. Somebody can also have written the word itself. */
    private fun near(kind: Wordless, word: String, author: Author, at: Int): String? {
        val sent = rows[at].optLong("sent_ms")
        val before = rows.drop(at + 1).filter { it.string("kind") in setOf("message", "transfer") }
        val recent = before.take(NEAR).takeWhile { sent <= 0 || it.optLong("sent_ms") <= 0 || sent - it.optLong("sent_ms") <= DAY }
        // There may be another one that isn't loaded.
        if (more && recent.size == before.size && recent.size < NEAR) return null
        return recent.filter { author.wrote(it) && (kindOf(it) == kind || line(copyText(it)) == word) }
            .singleOrNull()?.string("item_id")
    }

    private fun kindOf(item: JSONObject): Wordless? {
        val coming = coming(item)?.string("kind")
        return when {
            isSticker(item) -> Wordless.STICKER
            isVoice(item) -> Wordless.VOICE
            item.string("kind") == "transfer" && isVideo(item) || coming == "video" -> Wordless.VIDEO
            item.string("kind") == "transfer" && isPhotoOrVideo(item) || coming == "photo" -> Wordless.PHOTO
            else -> null
        }
    }

    private fun writer(item: JSONObject) = if (item.string("direction") == "out") YOU else item.string("sender").ifBlank { title }

    /** Who wrote the message, as far as this chat can tell. Another app has its own name for the person. */
    private inner class Author(private val name: String) {
        private val other = name.isNotBlank() && name != YOU && (name == title || rows.any { it.string("sender") == name })
        private val own = name == YOU || rows.any { row ->
            val quote = row.optJSONObject("quote")?.takeIf { name.isNotBlank() && it.string("sender") == name && it.string("item_id").isNotEmpty() }
            quote != null && rows.any { it.string("item_id") == quote.string("item_id") && it.string("direction") == "out" }
        }
        /** False for a name that nobody has in what is loaded: somebody whose messages are further back or gone, or the person. */
        val known = own != other

        /** Whether [writer] may be the one. Without any name it may be everybody. */
        private fun duplicateMember() = rows.asSequence()
            .filter { it.string("direction") != "out" && it.string("sender") == name }
            .map { it.string("sender_id") }.filter { it.isNotBlank() }.distinct().take(2).count() > 1

        // Search only supplies a display name, so an older outgoing result cannot be proved.
        val canSearch get() = !linkedGroup || !own

        val ambiguous get() = linkedGroup && name.isNotBlank() &&
            (name == YOU || own && other || duplicateMember())

        fun wrote(row: JSONObject): Boolean {
            if (!linkedGroup) return wroteLabel(writer(row))
            if (name.isBlank()) return true
            val outgoing = row.string("direction") == "out"
            return if (own) outgoing else !outgoing && row.string("sender") == name
        }

        fun wroteHit(hit: JSONObject): Boolean {
            val label = hit.string("sender_label")
            if (!linkedGroup) return wroteLabel(label)
            if (name.isBlank()) return true
            val id = hit.string("message_id")
            val loaded = rows.firstOrNull { it.string("item_id") == id }
            // A search label identifies neither ownership nor the member ID.
            return if (loaded != null) wrote(loaded) else label == name
        }

        private fun wroteLabel(writer: String) = when {
            name.isBlank() -> true
            known -> writer == if (own) YOU else name
            else -> writer == YOU || writer == name
        }
    }

    private fun line(words: String) = plainWords(words).split(Regex("\\s+")).filter { it.isNotEmpty() }.joinToString(" ")

    /** Either can be cut off at its end. */
    private fun same(found: String, wanted: String): Boolean {
        val a = found.removeSuffix("…").trimEnd()
        val b = wanted.removeSuffix("…").trimEnd()
        if (a.isEmpty() || b.isEmpty()) return false
        return a == b || found.endsWith("…") && b.startsWith(a) || wanted.endsWith("…") && a.startsWith(b)
    }
}

/** A tap on the quoted words of [item] goes to the source, or calls [unavailable] if it cannot find one. */
@Composable
internal fun quoteTap(item: JSONObject, show: (String) -> Unit, find: (suspend (JSONObject) -> String?)?, unavailable: () -> Unit): () -> Unit {
    val scope = rememberCoroutineScope()
    val named = item.optJSONObject("quote")?.string("item_id").orEmpty()
    return { if (named.isNotEmpty()) show(named) else scope.launch { find?.invoke(item)?.let(show) ?: unavailable() } }
}

/** Which photo of an album shows its menu, asked for from outside the photo. */
internal val LocalAlbumMenu = compositionLocalOf<MutableState<String?>?> { null }

/** The place in the words under them that was held for that menu. */
internal val LocalAlbumPlace = compositionLocalOf<MutableState<MessagePlace?>?> { null }
