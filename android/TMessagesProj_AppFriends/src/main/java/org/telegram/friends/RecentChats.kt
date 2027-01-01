package org.telegram.friends

import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject

// UI only. A short tail without actions (but for getting a file), paths of files (but for pictures and voice messages) or contact details paints
// while the real open_conversation subscription starts. Never persisted.
internal class RecentChats {
    private var account = ""
    private data class Tail(val data: JSONObject, val summary: Pair<String, String>)
    private val chats = LinkedHashMap<String, Tail>(8, .75f, true)
    private val revision = MutableStateFlow(0L)
    val revisions = revision.asStateFlow()

    @Synchronized fun update(ready: Boolean, list: JSONObject?) {
        val current = if (ready && list?.string("state") != "device_removed")
            list?.optJSONObject("footer")?.string("friends_id").orEmpty() else ""
        if (current.isBlank() || account != current) chats.clear()
        account = current
        if (chats.isNotEmpty()) {
            // Deletion, removal or a fresh last message changes the inbox row.
            // Discard a mismatched tail even if the chat ID was reused.
            val rows = eligibleRows(list).associateBy { it.string("conversation_id") }
            chats.entries.removeAll { (id, tail) -> rows[id]?.let(::summary) != tail.summary }
        }
    }

    private fun summary(row: JSONObject) = row.string("subtitle") to row.string("time_label")

    @Synchronized fun get(id: String, ready: Boolean, list: JSONObject?): JSONObject? {
        update(ready, list)
        return chats[id]?.data
    }

    @Synchronized fun keep(owner: String, data: JSONObject, ready: Boolean, list: JSONObject?) {
        update(ready, list)
        val id = data.string("conversation_id")
        val current = eligibleRows(list).firstOrNull { it.string("conversation_id") == id } ?: return
        if (account.isBlank() || account != owner ||
            !data.isNull("request") || data.string("highlight_item_id").isNotEmpty()) return
        val source = data.optJSONArray("items") ?: return
        val tail = JSONArray()
        var left = 48_000
        val rows = mutableListOf<JSONObject>()
        for (i in source.length() - 1 downTo maxOf(0, source.length() - 24)) {
            val item = source.optJSONObject(i) ?: continue
            val row = JSONObject()
            for (name in listOf("kind", "item_id", "direction", "text", "time_label", "label", "meta_label", "status_label",
                "sender", "media", "state", "caption")) {
                val value = item.string(name)
                left -= value.length
                if (value.isNotEmpty()) row.put(name, value)
            }
            // As it was read. One that is on its way would look like that until the chat has loaded.
            item.optJSONObject("translation")?.takeIf { it.string("state") == "ready" }?.let {
                left -= it.string("text").length
                row.put("translation", it)
            }
            item.optJSONArray("places")?.let { left -= it.toString().length; row.put("places", it) }
            // What a voice message says, once it was written down.
            item.optJSONObject("transcript")?.let { left -= it.string("text").length; row.put("transcript", it) }
            item.string("quote_translation").takeIf { it.isNotEmpty() }?.let { left -= it.length; row.put("quote_translation", it) }
            item.optJSONObject("thumbnail")?.let { row.put("thumbnail", it) }
            item.optJSONObject("file")?.let { row.put("file", JSONObject().put("name", it.string("name"))) }
            // Without a picture they would first be a line of text. A video would take too long to read here.
            if (item.optBoolean("sticker")) row.put("sticker", true)
            if (item.optBoolean("sticker") || item.isNull("thumbnail") && isPhotoOrVideo(item) && !isVideo(item))
                messagePicture(item)?.let { row.put("thumbnail", JSONObject().put("path", it.path).put("width", it.width).put("height", it.height)) }
            // Each is a line of its own, and coming later it would push the chat up.
            if (isVoice(item)) voiceFile(item)?.let { row.getJSONObject("file").put("path", it.path) }
            item.entries("actions").filter { it.string("action") == "fetch_from_device" || it.string("action") == "fetch_from_friend" }
                .takeIf { it.isNotEmpty() }?.let { row.put("transfer_id", item.string("transfer_id")).put("actions", JSONArray(it)) }
            if (left < 0) break
            rows += row
        }
        rows.asReversed().forEach { tail.put(it) }
        if (tail.length() == 0) {
            if (chats.remove(id) == null) return
        } else chats[id] = Tail(JSONObject().put("items", tail).put("group", data.optBoolean("group"))
            .put("member_count", data.optInt("member_count")).putOpt("translate", data.optJSONObject("translate"))
            // The field to write in would push the messages up if it came after them.
            .putOpt("composer", data.optJSONObject("composer")).putOpt("features", data.optJSONArray("features")), summary(current))
        if (chats.size > 6) chats.remove(chats.keys.first())
        // The preview can finish after the person taps the chat, while its inbox row stays the same.
        revision.value++
    }
}

internal val recentChats = RecentChats()

private fun eligibleRows(list: JSONObject?) = list?.entries("rows").orEmpty().filter {
    it.string("conversation_id").isNotBlank() && !it.optBoolean("blocked") && it.isNull("waiting") &&
        (it.string("drop_label").isNotBlank() || it.string("kind") == "you" || isLinkedRef(it.string("conversation_id")))
}

@Composable
internal fun WarmConversations(ready: Boolean) {
    val list by FriendsHost.list.collectAsState()
    val owner = list?.optJSONObject("footer")?.string("friends_id").orEmpty()
    val lifecycle = LocalLifecycleOwner.current
    DisposableEffect(Unit) { onDispose { recentChats.update(false, null) } }
    LaunchedEffect(ready, list) { recentChats.update(ready, list) }
    if (!ready || owner.isBlank() || "conversation.preview" !in FriendsHost.helperCapabilities()) return
    val ids = eligibleRows(list).take(3).map { it.string("conversation_id") }.distinct()
    for (id in ids) key(owner, id) {
        LaunchedEffect(owner, id, lifecycle) {
            lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) {
                try {
                    watchPreview(id) { recentChats.keep(owner, it, FriendsHost.ready.value, FriendsHost.list.value) }
                } catch (cancel: CancellationException) {
                    throw cancel
                } catch (_: Exception) {
                    // Optional optimization. A normal open remains authoritative.
                }
            }
        }
    }
}

/** A chat as the list knows it, without opening it. */
internal suspend fun watchPreview(id: String, seen: (JSONObject) -> Unit) {
    val fields = JSONObject().put("view", "conversation_preview")
        .put("params", JSONObject().put("conversation_id", id))
    val subscription = withContext(NonCancellable) {
        val routed = FriendsHost.request(FriendsHost.HOST, "subscribe", fields)
        val sub = routed.reply.optJSONObject("result")?.string("subscription")?.ifBlank { null }
            ?: return@withContext null
        fun snapshot(frame: JSONObject) {
            val data = frame.optJSONObject("data") ?: return
            if (data.string("conversation_id") == id) seen(data)
        }
        routed.snapshot?.let(::snapshot)
        FriendsHost.watch(sub, ::snapshot)
        sub
    } ?: return
    try {
        awaitCancellation()
    } finally {
        withContext(NonCancellable) {
            FriendsHost.unwatch(subscription)
            runCatching { FriendsHost.call("unsubscribe", JSONObject().put("subscription", subscription)) }
        }
    }
}
