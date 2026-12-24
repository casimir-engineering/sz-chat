package org.telegram.friends

import app.shenzhen.friends.plugin.FriendsHost
import org.json.JSONObject
import java.io.File

private const val MAX_QUOTE = 240

internal data class QuotedMessage(val quote: String, val body: String)

private fun shortQuote(value: String): String {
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
internal fun forwardRecipients(list: JSONObject?, sourceId: String, query: String = "", file: Boolean = false) =
    dialogs(list, null).filter {
        it.string("conversation_id") != sourceId && it.string("kind") != "you" &&
            it.string("title").isNotBlank() && found(query, it.string("title")) &&
            !it.optBoolean("blocked") && (it.string("drop_label").isNotBlank() || !file && it.optBoolean("can_send"))
    }

/** What a forwarded message takes along: its words, or its file. */
internal data class Forwarded(val text: String = "", val file: File? = null, val name: String = "") {
    fun draft() = Draft(text, listOfNotNull(file))
}

internal fun forwarded(item: JSONObject): Forwarded? = when (item.string("kind")) {
    "message" -> item.string("text").takeIf { it.isNotBlank() }?.let { Forwarded(it) }
    "transfer" -> item.optJSONObject("file")?.let { file ->
        file.string("path").takeIf { it.isNotBlank() && FriendsHost.wasOffered(it) }
            ?.let { Forwarded(item.string("caption"), File(it), mediaName(item).ifBlank { file.string("name") }) }
    }
    else -> null
}

/** A message still on its way is cancelled instead. */
internal fun canDeleteHere(item: JSONObject) = item.string("kind") in setOf("message", "transfer") &&
    item.entries("actions").none { it.string("action") in setOf("cancel_message", "cancel_transfer", "decline_offer") &&
        item.optJSONObject("status")?.string("state") != "failed" && item.string("state") != "failed" }

/** The words of a message, as they can be copied. */
internal fun copyText(item: JSONObject): String = when (item.string("kind")) {
    "message" -> splitReply(item.string("text"))?.body ?: item.string("text")
    "transfer" -> item.string("caption").ifEmpty { voiceWords(item) }
    else -> ""
}

/** The text of a voice message, once it was asked for. */
internal fun voiceWords(item: JSONObject) = item.optJSONObject("transcript")?.string("text").orEmpty()

private val inline = setOf("accept_offer", "retry_item", "open", "open_file")
private val destructive = setOf("decline_offer", "cancel_transfer", "cancel_message", "recall_message")

// Taking a message back brings its own question, which ActionConfirmation shows.
private fun simpleAction(action: JSONObject) =
    (action.isNull("confirm") || action.string("action") == "recall_message") && action.isNull("arm") && action.string("label").isNotBlank()

fun canRunInline(action: JSONObject) = simpleAction(action) && action.string("action") in inline

internal fun needsConfirmation(action: JSONObject) =
    action.string("action") in destructive || action.string("action") in setOf("accept_offer", "retry_item")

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
        "accept_offer", "decline_offer", "cancel_transfer" ->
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

internal fun privatePreview(item: JSONObject, action: JSONObject, preview: (String) -> Unit) {
    require(canRunInline(action) && action in item.entries("actions"))
    require(item.string("kind") == "transfer" && action.string("action") in setOf("open", "open_file"))
    val path = action.getString("path")
    check(FriendsHost.wasOffered(path)) { "Open the conversation again to access this file." }
    preview(path)
}
