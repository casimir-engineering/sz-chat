package org.telegram.friends

import app.shenzhen.friends.embed.SZFriends
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.util.UUID

fun JSONObject.string(key: String) = opt(key) as? String ?: ""

fun JSONObject.entries(key: String): List<JSONObject> {
    val rows = optJSONArray(key) ?: return emptyList()
    return (0 until rows.length()).mapNotNull { rows.optJSONObject(it) }
}

fun dialogs(snapshot: JSONObject?, search: String?): List<JSONObject> =
    snapshot?.entries("rows").orEmpty().filter {
        it.string("conversation_id").isNotEmpty() && (search.isNullOrBlank() ||
            it.string("title").contains(search, true) || it.string("subtitle").contains(search, true))
    }.distinctBy { it.string("conversation_id") }

// Retry the same send with the original idempotency token, including after losing its reply.
class Draft(
    val text: String = "",
    val files: List<File> = emptyList(),
    val token: String = UUID.randomUUID().toString(),
    // Immutable local submissions, oldest first. Never sent as part of
    // another message. They survive navigation until the helper confirms.
    internal val pending: List<Draft> = emptyList(),
    // The exact message that [reply] answers, where the library asks for it.
    internal val quoted: String? = null,
    // Whom the person chose after an @, where in the body.
    internal val mentions: List<Mention> = emptyList(),
    // The words of a sent message: nothing in them is taken for a quote.
    private val plain: Boolean = false,
    // What the person wrote themselves, while the body is its translation.
    internal val own: OwnText? = null,
    // Its photos go out as they are, also where they would be made smaller.
    internal val original: Boolean = false,
) {
    // Persist the exact wire text including the quote, so a restored retry never
    // changes either its payload or its idempotency token.
    internal val reply = if (plain) null else splitReply(text)
    val body get() = reply?.body ?: text
    val empty get() = body.isBlank() && files.isEmpty()

    internal val blank get() = text.isEmpty() && files.isEmpty()
    fun withBody(value: String) = if (value == body) this else Draft(replyText(reply?.quote, value), files, pending = pending, quoted = quoted,
        mentions = moved(mentions, body, value), plain = plain, own = own.takeIf { value.isNotBlank() })
    fun replyingTo(value: String?, item: String? = null) = Draft(replyText(value, body), files, pending = pending, quoted = item, mentions = mentions, own = own)
    internal fun mentioning(who: Mention) = Draft(text, files, pending = pending, quoted = quoted, mentions = mentions.filter { it.at != who.at } + who, plain = plain, own = own)
    internal fun withFiles(next: List<File>) = Draft(text, next, pending = pending, quoted = quoted, mentions = mentions, own = own)

    /** With the body in the language [to]. Whom the person named is found again by the name. */
    internal fun translated(value: String, to: String, uncertain: Boolean): Draft {
        val before = own ?: OwnText(body, mentions, to, uncertain)
        var from = 0
        val named = before.mentions.sortedBy { it.at }.mapNotNull { who ->
            value.indexOf("@${who.name}", from).takeIf { it >= 0 }?.let { at -> who.copy(at = at).also { from = it.end } }
        }
        return Draft(replyText(reply?.quote, value), files, pending = pending, quoted = quoted, mentions = named,
            own = OwnText(before.text, before.mentions, to, uncertain))
    }

    /** With the person's own words again. */
    internal fun untranslated(): Draft = if (own == null) this else
        Draft(replyText(reply?.quote, own.text), files, pending = pending, quoted = quoted, mentions = own.mentions)

    internal fun submit(original: Boolean = this.original): Draft {
        if (empty) return this
        val message = if (pending.isEmpty() && original == this.original) this else
            Draft(text, files, token, quoted = quoted, mentions = mentions, own = own, original = original)
        return Draft(pending = pending + message)
    }

    internal fun accepted(message: Draft): Draft =
        if (pending.firstOrNull() !== message) this else Draft(text, files, token, pending.drop(1), quoted, mentions, own = own)

    internal fun recover(): Draft = if (blank && pending.size == 1) pending.single() else this

    /** Whom the person chose and still names, with their ID as [key]. Null if nobody. */
    internal fun chosen(key: String): JSONArray? = mentions.filter { it.id.isNotBlank() && it.stands(body) }.sortedBy { it.at }
        .takeIf { it.isNotEmpty() }?.let { all -> JSONArray(all.map { JSONObject().put(key, it.id).put("name", it.name) }) }

    /** [previews]: small pictures of the photos among the files, for the other side to see before a photo arrives. */
    fun fields(id: String, previews: Map<File, File> = emptyMap(), files: List<File> = this.files): JSONObject {
        require(id.isNotBlank() && !empty)
        // A channel takes the quote from the message it answers, and only what was written as text.
        val words = if (isChannelRef(id) && quoted != null) body else text
        return JSONObject().put("conversation_id", id).put("client_token", token).apply {
            if (words.isNotBlank()) put("text", words)
            if (reply != null && quoted != null) put("quote_item_id", quoted)
            if (isAppRef(id)) putOpt("mentions", chosen("id"))
            else if (id.startsWith("group:")) putOpt("mentions", chosen("conversation_id"))
            if (files.isNotEmpty()) put(if (text.isBlank()) "files" else "attachments", JSONArray().apply {
                files.forEach { put(JSONObject().put("path", it.absolutePath).put("display_name", it.name)
                    .putOpt("preview", previews[it]?.absolutePath)) }
            })
        }
    }

    suspend fun send(id: String) {
        check(SZFriends.role() == "standalone") { "Sending requires the local Friends account." }
        val kind = if (text.isBlank()) "send_files" else "send_message"
        if (isChannelRef(id)) withChannelPhotos(files) { FriendsHost.call(kind, fields(id, files = it)) }
        else if (files.isEmpty()) FriendsHost.call(kind, fields(id))
        else {
            val given = if (!isAppRef(id) || original) files else withContext(Dispatchers.IO) { files.map(SmallPhotos::of) }
            val folders = withContext(Dispatchers.IO) { OwnCopies.sending(files) }
            withPreviews(given) { previews -> FriendsHost.call(kind, fields(id, previews, given)) }
            // The message is out. Nothing here may look as if it weren't.
            withContext(NonCancellable + Dispatchers.IO) { runCatching { OwnCopies.sent(folders, given) } }
        }
    }
}

/** [open]: of a channel only what isn't done. */
suspend fun watchChat(id: String, highlight: String?, open: Boolean = false, update: (String, JSONObject) -> Unit) {
    val fields = JSONObject().put("conversation_id", id)
    // Acquisition and release must both finish even if Back races the open reply.
    val sub = withContext(NonCancellable) {
        if (!highlight.isNullOrBlank()) fields.put("message_id", highlight)
        if (open) fields.put("open", true)
        val result = FriendsHost.request(FriendsHost.HOST, "open_conversation", fields)
        val subscription = result.reply.optJSONObject("result")?.string("subscription")
        check(!subscription.isNullOrBlank()) { "This conversation isn’t available." }
        fun snapshot(frame: JSONObject) {
            frame.optJSONObject("data")?.takeIf { it.string("conversation_id") == id }?.let { update(subscription, it) }
        }
        result.snapshot?.let(::snapshot)
        FriendsHost.watch(subscription, ::snapshot)
        subscription
    }
    try {
        awaitCancellation()
    } finally {
        withContext(NonCancellable) {
            FriendsHost.unwatch(sub)
            runCatching { FriendsHost.call("unsubscribe", JSONObject().put("subscription", sub)) }
        }
    }
}

fun stagedFiles(folder: File, response: String?): List<File> {
    if (response.isNullOrBlank()) return emptyList()
    val array = runCatching { JSONArray(response) }.getOrNull() ?: JSONObject(response).optJSONArray("files")
        ?: return emptyList()
    return (0 until array.length()).mapNotNull { index ->
        val file = File(array.optJSONObject(index)?.string("path") ?: return@mapNotNull null).canonicalFile
        file.takeIf { it.parentFile?.parentFile == folder.canonicalFile && it.isFile }
    }.distinct()
}
