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
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.job
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.lang.ref.WeakReference

// UI only. A short tail without actions (but for getting a file), paths of files (but for pictures and voice messages) or contact details paints
// while the real open_conversation subscription starts. Never persisted.
internal class RecentChats {
    private var account = ""
    private var checkedList: WeakReference<JSONObject>? = null
    private data class Tail(val data: JSONObject, val summary: Pair<String, String>)
    private val chats = LinkedHashMap<String, Tail>(8, .75f, true)
    private val projecting = mutableMapOf<Pair<String, String>, Job>()
    private val revision = MutableStateFlow(0L)
    val revisions = revision.asStateFlow()

    @Synchronized fun update(ready: Boolean, list: JSONObject?) {
        if (!ready) {
            val pending = projecting.values.toList()
            projecting.clear()
            pending.forEach { it.cancel() }
        }
        reconcile(ready, list, null)
    }

    // Validate the six retained tails and find the incoming preview in one pass.
    private fun reconcile(ready: Boolean, list: JSONObject?, incoming: String?): JSONObject? {
        val current = if (ready && list?.string("state") != "device_removed")
            list?.optJSONObject("footer")?.string("friends_id").orEmpty() else ""
        if (current.isBlank() || account != current) {
            chats.clear()
            checkedList = null
        }
        account = current
        if (account.isBlank() || (chats.isEmpty() && incoming == null)) return null
        // The helper publishes a new object for each snapshot. A retained tail was already
        // checked against this one, and keep() validates any tail it adds before insertion.
        if (incoming == null && checkedList?.get() === list) return null
        val retained = HashMap<String, JSONObject>(8)
        var match: JSONObject? = null
        var duplicate = false
        val rows = list?.optJSONArray("rows")
        if (rows != null) for (i in 0 until rows.length()) {
            val row = rows.optJSONObject(i) ?: continue
            val id = row.string("conversation_id")
            if (id != incoming && !chats.containsKey(id)) continue
            if (!eligible(row)) continue
            if (id == incoming) {
                if (match == null) match = row else duplicate = true
            }
            if (chats.containsKey(id)) retained[id] = row
        }
        chats.entries.removeAll { (id, tail) -> retained[id]?.let(::summary) != tail.summary }
        if (duplicate) checkedList = null
        else if (list != null && checkedList?.get() !== list) checkedList = WeakReference(list)
        return match
    }

    private fun summary(row: JSONObject) = row.string("subtitle") to row.string("time_label")

    @Synchronized fun get(id: String, ready: Boolean, list: JSONObject?): JSONObject? {
        update(ready, list)
        return chats[id]?.data
    }

    @Synchronized fun keep(scope: CoroutineScope, owner: String, data: JSONObject) {
        if (!scope.isActive) return
        val list = FriendsHost.list.value ?: return
        val id = data.string("conversation_id")
        val profile = FriendsHost.listProfile.value?.takeIf { it.account == owner } ?: return
        if (list.string("state") == "device_removed" || list.optJSONObject("footer")?.string("friends_id") != owner ||
            id.isBlank() || !data.isNull("request") || data.string("highlight_item_id").isNotEmpty()) return
        val source = data.optJSONArray("items") ?: return
        val key = owner to id
        val task = scope.launch(Dispatchers.IO, start = CoroutineStart.LAZY) {
            val rows = list.optJSONArray("rows") ?: return@launch
            val expected = (0 until rows.length()).firstNotNullOfOrNull { index ->
                rows.optJSONObject(index)?.takeIf { it.string("conversation_id") == id && eligible(it) }?.let(::summary)
            } ?: return@launch
            val tail = project(data, source)
            synchronized(this@RecentChats) {
                if (!isActive || projecting[key] !== coroutineContext.job || FriendsHost.listProfile.value != profile ||
                    !FriendsHost.ready.value) return@launch
                val current = reconcile(true, FriendsHost.list.value, id)
                if (account != owner || current?.let(::summary) != expected) return@launch
                if (tail == null) {
                    if (chats.remove(id) == null) return@launch
                } else chats[id] = Tail(tail, expected)
                if (chats.size > 6) chats.remove(chats.keys.first())
                // The preview can finish after the person taps the chat.
                revision.value++
            }
        }
        if (!scope.isActive) { task.cancel(); return }
        projecting.put(key, task)?.cancel()
        task.invokeOnCompletion { synchronized(this) { if (projecting[key] === task) projecting.remove(key) } }
        task.start()
    }

    // Picture bounds, EXIF and file checks must never run under the cache monitor or on Main.
    private fun project(data: JSONObject, source: JSONArray): JSONObject? {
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
        if (tail.length() == 0) return null
        return JSONObject().put("items", tail).put("group", data.optBoolean("group"))
            .put("member_count", data.optInt("member_count")).putOpt("translate", data.optJSONObject("translate"))
            // The field to write in would push the messages up if it came after them.
            .putOpt("composer", data.optJSONObject("composer")).putOpt("features", data.optJSONArray("features"))
    }
}

internal val recentChats = RecentChats()

private fun eligible(row: JSONObject) = with(row) {
    string("conversation_id").isNotBlank() && !optBoolean("blocked") && isNull("waiting") &&
        (string("drop_label").isNotBlank() || string("kind") == "you" || isLinkedRef(string("conversation_id")))
}

private fun eligibleRows(list: JSONObject?) = sequence {
    val rows = list?.optJSONArray("rows") ?: return@sequence
    for (i in 0 until rows.length()) rows.optJSONObject(i)?.takeIf(::eligible)?.let { yield(it) }
}

@Composable
internal fun WarmConversations(ready: Boolean) {
    val list by FriendsHost.list.collectAsState()
    val owner = list?.optJSONObject("footer")?.string("friends_id").orEmpty()
    val lifecycle = LocalLifecycleOwner.current
    DisposableEffect(Unit) { onDispose { recentChats.update(false, null) } }
    LaunchedEffect(ready, list) { recentChats.update(ready, list) }
    if (!ready || owner.isBlank() || "conversation.preview" !in FriendsHost.helperCapabilities()) return
    val ids = eligibleRows(list).take(3).map { it.string("conversation_id") }.distinct().toList()
    for (id in ids) key(owner, id) {
        LaunchedEffect(owner, id, lifecycle) {
            lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) {
                try {
                    watchPreview(id) { recentChats.keep(this, owner, it) }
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
