package org.telegram.friends

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.TimeoutCancellationException
import org.json.JSONArray
import org.json.JSONObject
import java.util.UUID

internal data class PluginApp(
    val id: String,
    val peerId: String,
    val source: String,
    val name: String,
    val linked: Boolean,
    val unread: Int,
    val threadCount: Int,
) {
    companion object {
        fun decode(row: JSONObject) = PluginApp(
            row.getString("app_id"), row.getString("peer_id"), row.getString("source"),
            row.getString("name"), row.optBoolean("linked"), row.optInt("unread").coerceAtLeast(0),
            row.optInt("thread_count").coerceAtLeast(0),
        )
    }
}

internal data class PluginThread(
    val id: String,
    val title: String,
    val sender: String,
    val text: String,
    val timestamp: Long,
    val unread: Int,
    val canReply: Boolean,
    val eventId: String,
    val matchId: String,
) {
    companion object {
        fun decode(row: JSONObject) = PluginThread(
            row.getString("thread_id"), row.optString("title"), row.optString("sender"),
            row.optString("text"), row.optLong("timestamp_ms"), row.optInt("unread").coerceAtLeast(0),
            row.optBoolean("can_reply"), row.optString("event_id"), row.optString("match_id"),
        )
    }
}

internal data class PluginMessage(
    val seq: Long,
    val eventId: String,
    val sender: String,
    val text: String,
    val timestamp: Long,
    val outgoing: Boolean,
    val status: String,
) {
    companion object {
        fun decode(row: JSONObject) = PluginMessage(
            row.getLong("seq"), row.optString("event_id"), row.optString("sender"), row.optString("text"),
            row.optLong("timestamp_ms"), row.optBoolean("outgoing"), row.optString("status"),
        )
    }
}

internal data class PluginHistory(
    val messages: List<PluginMessage>,
    val more: Boolean,
    val canReply: Boolean,
    val eventId: String,
    val title: String,
) {
    companion object {
        fun decode(row: JSONObject) = PluginHistory(
            row.array("messages").map(PluginMessage::decode), row.optBoolean("more"), row.optBoolean("can_reply"),
            row.optString("event_id"), row.optString("title"),
        )
    }
}

// A refresh brings only the newest page. Keep earlier pages the person opened,
// unless so much arrived that the pages no longer meet.
internal fun PluginHistory.refreshed(newest: PluginHistory): PluginHistory {
    val first = newest.messages.firstOrNull()?.seq ?: return newest
    if (!newest.more || messages.none { it.seq >= first }) return newest
    val earlier = messages.filter { it.seq < first }
    return if (earlier.isEmpty()) newest else newest.copy(messages = earlier + newest.messages, more = more)
}

internal class PluginStore(private val dispatch: suspend (String, JSONObject) -> JSONObject = { kind, args ->
    FriendsHost.call(kind, args)
}) {
    var apps by mutableStateOf<List<PluginApp>>(emptyList())
        private set
    var loading by mutableStateOf(false)
        private set
    // The first answer arrived, even if it was a failure.
    var loaded by mutableStateOf(false)
        private set
    var failure by mutableStateOf<String?>(null)
        private set
    var revision by mutableStateOf(0)
        private set
    private var carriers = emptyList<String>()
    private data class Attempt(val eventId: String, val text: String, val token: String)
    private val attempts = mutableMapOf<String, Attempt>()
    private var drafts by mutableStateOf<Map<String, String>>(emptyMap())

    fun draft(appId: String, threadId: String): String = drafts[draftKey(appId, threadId)].orEmpty()
    fun saveDraft(appId: String, threadId: String, text: String) {
        val key = draftKey(appId, threadId)
        drafts = if (text.isEmpty()) drafts - key else drafts + (key to text)
    }

    private fun draftKey(appId: String, threadId: String) = "$appId\u0000$threadId"

    // A timeout is an ordinary failure. Uncaught, it would silently cancel the screen's work.
    private suspend fun request(kind: String, args: JSONObject, late: String? = null): JSONObject =
        try { dispatch(kind, args) } catch (_: TimeoutCancellationException) { throw IllegalStateException(late) }

    // The inbox also changes for other chats. Only the apps' own rows matter here.
    suspend fun load(inbox: List<JSONObject>? = null, force: Boolean = false) {
        loading = true
        try {
            val result = request("plugin_apps", JSONObject())
            val next = result.array("apps").map(PluginApp::decode)
            val peers = next.mapTo(hashSetOf()) { it.peerId }
            val rows = inbox?.filter { it.string("conversation_id") in peers }?.map { it.toString() } ?: carriers
            val changed = force || !loaded || failure != null || next != apps || rows != carriers
            apps = next
            carriers = rows
            val active = apps.filter { it.linked }.mapTo(hashSetOf()) { it.id }
            drafts = drafts.filterKeys { key -> key.substringBefore('\u0000') in active }
            failure = null
            loaded = true
            if (changed) revision++
        } catch (cancel: CancellationException) { throw cancel }
        catch (e: Exception) {
            failure = e.message ?: "Couldn’t load app folders."
            loaded = true
        } finally { loading = false }
    }

    suspend fun link(app: PluginApp, linked: Boolean) {
        try {
            val result = request("plugin_link", JSONObject().put("app_id", app.id).put("linked", linked))
            apps = result.array("apps").map(PluginApp::decode)
            if (!linked) drafts = drafts.filterKeys { key -> key.substringBefore('\u0000') != app.id }
            failure = null
            revision++
        } catch (e: Exception) {
            failure = e.message ?: "Couldn’t update this app folder."
            throw e
        }
    }

    suspend fun threads(appId: String, query: String = "", offset: Int = 0): JSONObject =
        request("plugin_threads", JSONObject().put("app_id", appId).put("query", query)
            .put("offset", offset.coerceAtLeast(0)))

    suspend fun history(appId: String, threadId: String, before: Long = 0, query: String = ""): PluginHistory = run {
        val args = JSONObject().put("app_id", appId).put("thread_id", threadId).put("before", before.coerceAtLeast(0))
        if (query.isNotBlank()) args.put("query", query)
        PluginHistory.decode(request("plugin_history", args))
    }

    suspend fun read(appId: String, threadId: String, seq: Long) {
        if (seq > 0) request("plugin_read", JSONObject().put("app_id", appId)
            .put("thread_id", threadId).put("seq", seq))
        // A message that arrived meanwhile can leave the unread count as it was.
        load(force = true)
    }

    suspend fun reply(appId: String, threadId: String, eventId: String, text: String): String {
        // Sending the same draft again must not deliver it twice if only the confirmation was lost.
        val key = draftKey(appId, threadId)
        val attempt = attempts[key]?.takeIf { it.eventId == eventId && it.text == text }
            ?: Attempt(eventId, text, UUID.randomUUID().toString().replace("-", "")).also { attempts[key] = it }
        val result = request("plugin_reply", JSONObject().put("app_id", appId).put("thread_id", threadId)
            .put("event_id", eventId).put("text", text).put("client_token", attempt.token),
            "Couldn’t confirm that your reply was sent. Tap Send to try again.")
        val status = result.optString("status")
        if (status == "queued") attempts.remove(key)
        return status
    }
}

internal fun String.takeCodePoints(maximum: Int): String {
    val count = codePointCount(0, length)
    return if (count <= maximum) this else substring(0, offsetByCodePoints(0, maximum))
}

private fun JSONObject.array(key: String): List<JSONObject> {
    val value = optJSONArray(key) ?: JSONArray()
    return List(value.length()) { value.getJSONObject(it) }
}
