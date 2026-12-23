package org.telegram.friends

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import app.shenzhen.friends.plugin.FriendsHost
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

internal class PluginStore(private val dispatch: suspend (String, JSONObject) -> JSONObject = { kind, args ->
    FriendsHost.call(kind, args)
}) {
    var apps by mutableStateOf<List<PluginApp>>(emptyList())
        private set
    var loading by mutableStateOf(false)
        private set
    var failure by mutableStateOf<String?>(null)
        private set
    var revision by mutableStateOf(0)
        private set
    private var drafts by mutableStateOf<Map<String, String>>(emptyMap())

    fun draft(appId: String, threadId: String): String = drafts[draftKey(appId, threadId)].orEmpty()
    fun saveDraft(appId: String, threadId: String, text: String) {
        val key = draftKey(appId, threadId)
        drafts = if (text.isEmpty()) drafts - key else drafts + (key to text)
    }

    private fun draftKey(appId: String, threadId: String) = "$appId\u0000$threadId"

    suspend fun load() {
        loading = true
        try {
            val result = dispatch("plugin_apps", JSONObject())
            apps = result.array("apps").map(PluginApp::decode)
            val active = apps.filter { it.linked }.mapTo(hashSetOf()) { it.id }
            drafts = drafts.filterKeys { key -> key.substringBefore('\u0000') in active }
            failure = null
            revision++
        } catch (e: Exception) {
            failure = e.message ?: "Couldn’t load app folders."
        } finally { loading = false }
    }

    suspend fun link(app: PluginApp, linked: Boolean) {
        try {
            val result = dispatch("plugin_link", JSONObject().put("app_id", app.id).put("linked", linked))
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
        dispatch("plugin_threads", JSONObject().put("app_id", appId).put("query", query)
            .put("offset", offset.coerceAtLeast(0)))

    suspend fun history(appId: String, threadId: String, before: Long = 0, query: String = ""): PluginHistory = run {
        val args = JSONObject().put("app_id", appId).put("thread_id", threadId).put("before", before.coerceAtLeast(0))
        if (query.isNotBlank()) args.put("query", query)
        PluginHistory.decode(dispatch("plugin_history", args))
    }

    suspend fun read(appId: String, threadId: String, seq: Long) {
        if (seq > 0) dispatch("plugin_read", JSONObject().put("app_id", appId)
            .put("thread_id", threadId).put("seq", seq))
        load()
    }

    suspend fun reply(appId: String, threadId: String, eventId: String, text: String): String {
        val result = dispatch("plugin_reply", JSONObject().put("app_id", appId).put("thread_id", threadId)
            .put("event_id", eventId).put("text", text).put("client_token", UUID.randomUUID().toString().replace("-", "")))
        return result.optString("status")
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
