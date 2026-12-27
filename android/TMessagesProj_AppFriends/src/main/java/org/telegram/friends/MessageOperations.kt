package org.telegram.friends

import androidx.compose.runtime.*
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import org.json.JSONObject
import java.io.File

private const val MAX_QUOTE = 240

internal data class QuotedMessage(val quote: String, val body: String)

internal fun shortQuote(value: String): String {
    val normalized = value.replace("\r\n", "\n").replace('\r', '\n').trim()
    if (normalized.codePointCount(0, normalized.length) <= MAX_QUOTE) return normalized
    return normalized.substring(0, normalized.offsetByCodePoints(0, MAX_QUOTE - 1)) + "…"
}

// This is ordinary Friends text. A client without quote support still reads
// the complete reply. Count Unicode code points rather than splitting a pair.
internal fun replyText(quote: String?, body: String): String {
    val excerpt = shortQuote(quote.orEmpty())
    if (excerpt.isEmpty()) return body
    return excerpt.lines().joinToString("\n") { "> $it" } + "\n\n" + body
}

internal fun splitReply(text: String): QuotedMessage? {
    if (!text.startsWith("> ")) return null
    val boundary = text.indexOf("\n\n")
    if (boundary < 0 || boundary > 4 * MAX_QUOTE) return null
    val lines = text.substring(0, boundary).lines()
    if (lines.any { !it.startsWith("> ") }) return null
    val quote = lines.joinToString("\n") { it.substring(2) }
    if (quote.isBlank() || quote.codePointCount(0, quote.length) > MAX_QUOTE) return null
    return QuotedMessage(quote, text.substring(boundary + 2))
}

/** What stands under a photo or file that answers something. Without words of its own, nothing follows what it answers. */
internal fun splitCaption(text: String) = splitReply(text) ?: splitReply(text + "\n\n")

/** A message for one line of a list: the words, without what they answer. */
internal fun ownWords(text: String) = splitCaption(text)?.let { it.body.ifBlank { "Reply" } } ?: text

internal fun replyExcerpt(item: JSONObject): String {
    val text = item.string("text")
    return when (item.string("kind")) {
        "transfer" -> item.string("caption").ifBlank { mediaName(item) }.ifBlank { item.optJSONObject("file")?.string("name").orEmpty() }
        "message" -> splitReply(text)?.body?.takeIf { it.isNotBlank() } ?: text
        else -> ""
    }
}

/** What a message without words is called. Blank for a file, which has its own name. */
internal fun mediaName(item: JSONObject) = when (item.string("media")) {
    "photo" -> if (item.optBoolean("sticker")) "Sticker" else "Photo"
    "video" -> "Video"
    "voice" -> "Voice message"
    else -> if (isVoice(item)) "Voice message" else ""
}

/** A channel takes photos and no other files. */
internal fun takesFiles(chat: String, files: List<File>) = !isChannelRef(chat) || files.all(::isPicture)

// With the Android send.files capability drop_label is only offered for
// accepted friends without a pending key change. A request or a link-only
// contact must never appear as a forwarding target.
internal fun forwardRecipients(list: JSONObject?, query: String = "", file: Boolean = false) =
    dialogs(list, null).filter {
        it.string("title").isNotBlank() && found(query, it.string("title")) &&
            !it.optBoolean("blocked") && (it.string("drop_label").isNotBlank() || !file && it.optBoolean("can_send"))
    }

/** What a forwarded message takes along: its words, or its file. Photos sent together have the same [album]. */
internal data class Forwarded(val text: String = "", val file: File? = null, val name: String = "", val album: String = "")

/** What goes out for these messages, in their order. Photos of one album stay together; no text is longer than [bytes]. */
internal fun forwardDrafts(messages: List<Forwarded>, bytes: Int = Int.MAX_VALUE): List<Draft> {
    val together = mutableListOf<MutableList<Forwarded>>()
    for (message in messages) {
        val before = together.lastOrNull()
        if (before != null && message.album.isNotEmpty() && before.last().album == message.album) before += message
        else together += mutableListOf(message)
    }
    return together.flatMap { group ->
        val files = group.mapNotNull(Forwarded::file)
        val text = group.map(Forwarded::text).filter(String::isNotBlank).joinToString("\n")
        if (text.toByteArray().size <= bytes) listOf(Draft(text, files))
        else listOfNotNull(files.takeIf { it.isNotEmpty() }?.let { Draft("", it) }) + textParts(text, bytes).map { Draft(it) }
    }
}

/** Cuts a long text at the end of a line or word, where there is one not too far back. */
private fun textParts(text: String, bytes: Int): List<String> {
    val parts = mutableListOf<String>()
    var rest = text
    while (rest.toByteArray().size > bytes) {
        var end = 0
        var size = 0
        while (end < rest.length) {
            val point = rest.codePointAt(end)
            size += when { point < 0x80 -> 1; point < 0x800 -> 2; point < 0x10000 -> 3; else -> 4 }
            if (size > bytes) break
            end += Character.charCount(point)
        }
        val cut = listOf('\n', ' ').map { rest.lastIndexOf(it, end - 1) }.firstOrNull { it > end / 2 }?.plus(1) ?: end
        parts += rest.substring(0, cut).trimEnd()
        rest = rest.substring(cut)
    }
    return (parts + rest).filter(String::isNotBlank)
}

internal fun forwarded(item: JSONObject): Forwarded? = when (item.string("kind")) {
    "message" -> item.string("text").takeIf { it.isNotBlank() && !unfinished(item) }?.let { Forwarded(it) }
    "transfer" -> item.optJSONObject("file")?.let { file ->
        file.string("path").takeIf { it.isNotBlank() && FriendsHost.wasOffered(it) }
            ?.let { Forwarded(item.string("caption"), File(it), mediaName(item).ifBlank { file.string("name") }, item.optJSONObject("album")?.string("id").orEmpty()) }
    }
    else -> null
}

/** A message still on its way is cancelled instead. */
internal fun canDeleteHere(item: JSONObject) = item.string("kind") in setOf("message", "transfer") &&
    item.entries("actions").none { it.string("action") in setOf("cancel_message", "cancel_transfer", "decline_offer") &&
        item.optJSONObject("status")?.string("state") != "failed" && item.string("state") != "failed" }

/** The words of a message, as they can be copied. */
internal fun copyText(item: JSONObject): String = when (item.string("kind")) {
    "message" -> coming(item)?.string("caption") ?: splitReply(item.string("text"))?.body ?: item.string("text")
    "transfer" -> item.string("caption").ifEmpty { voiceWords(item) }
    else -> ""
}

/** The text of a voice message, once it was asked for. */
internal fun voiceWords(item: JSONObject) = item.optJSONObject("transcript")?.string("text").orEmpty()

/** What gets a file that isn’t here, from whoever has it. */
internal val downloads = setOf("accept_offer", "fetch_from_friend", "fetch_from_device")

private val inline = setOf("accept_offer", "fetch_from_friend", "fetch_from_device", "retry_item", "open", "open_file", "load_item")
private val destructive = setOf("decline_offer", "cancel_transfer", "cancel_message", "recall_message")

// Taking a message back brings its own question, which ActionConfirmation shows.
private fun simpleAction(action: JSONObject) =
    (action.isNull("confirm") || action.string("action") == "recall_message") && action.isNull("arm") && action.string("label").isNotBlank()

fun canRunInline(action: JSONObject) = simpleAction(action) && action.string("action") in inline

internal fun needsConfirmation(action: JSONObject) =
    action.string("action") in destructive || action.string("action") == "accept_offer"

/** What a button of a message says. */
internal fun actionLabel(item: JSONObject, action: JSONObject): String = when {
    action.string("action") == "cancel_message" -> "Cancel sending"
    action.string("action") == "cancel_transfer" -> "Cancel transfer"
    action.string("action") == "retry_item" && item.string("direction") == "out" -> "Send again"
    else -> action.string("label").asKnownLabel()
}

/** Sends what didn't go out, or gets what didn't arrive, with one tap. A second tap before it is under way does nothing. */
@Composable
internal fun rememberRetry(failed: (String?) -> Unit): (JSONObject, MessageCommand) -> Unit {
    val scope = rememberCoroutineScope()
    val under = remember { mutableSetOf<String>() }
    val say by rememberUpdatedState(failed)
    return { item, command ->
        if (under.add(command.value)) scope.launch {
            say(null)
            try { FriendsHost.call(command.name, command.arguments()) }
            catch (cancel: CancellationException) { throw cancel }
            // "stale": it is under way already.
            catch (failure: Exception) { if ((failure as? app.shenzhen.friends.plugin.FriendsException)?.code != "stale") say(if (item.string("direction") == "out") "Couldn’t send this. Try again." else "Couldn’t download this. Try again.") }
            finally { under.remove(command.value) }
        }
    }
}

internal data class MessageCommand(val name: String, val field: String, val value: String) {
    fun arguments() = JSONObject().put(field, value)
}

internal fun messageCommand(item: JSONObject, action: JSONObject): MessageCommand? {
    if (!simpleAction(action) || action !in item.entries("actions")) return null
    val name = action.string("action")
    val transfer = item.string("kind") == "transfer"
    val message = item.string("kind") == "message"
    if (!transfer && !message) return null
    val command = when (name) {
        "accept_offer", "decline_offer", "cancel_transfer", "fetch_from_friend", "fetch_from_device" ->
            if (transfer) MessageCommand(name, "transfer_id", item.string("transfer_id")) else null
        "cancel_message" -> if (message) MessageCommand(name, "message_id", item.string("item_id")) else null
        "recall_message", "edit_message" -> MessageCommand(name, "item_id", item.string("item_id"))
        "retry_item" -> MessageCommand(name, "item_id", item.string("item_id"))
        else -> null
    }
    return command?.takeIf { it.value.isNotBlank() }
}

internal fun supportedActions(item: JSONObject) = item.entries("actions").filter {
    canRunInline(it) || messageCommand(item, it) != null
}

// Re-read the live item after any confirmation. If the file finished while
// the dialog was up, a stale action cannot act on it or on an adjacent row.
internal data class PendingAction(val itemId: String, val command: MessageCommand, val question: JSONObject? = null) {
    fun stillOffered(snapshot: JSONObject?): Boolean {
        val item = snapshot?.entries("items")?.singleOrNull { it.string("item_id") == itemId } ?: return false
        return item.entries("actions").any { messageCommand(item, it) == command }
    }
}
