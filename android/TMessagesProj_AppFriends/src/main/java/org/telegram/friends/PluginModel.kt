package org.telegram.friends

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.TimeoutCancellationException
import org.json.JSONArray
import org.json.JSONObject

// Linked conversations in folders, connection codes and the calls behind them.
internal fun appsInFolders() = "chat.plugins2" in FriendsHost.helperCapabilities()

internal fun isAppRef(ref: String) = ref.startsWith("app:")

/** The app a chat comes from: its id, name, source and icon. Null for the person's own chats. */
internal fun chatApp(row: JSONObject): JSONObject? = row.optJSONObject("app").takeIf { isAppRef(row.string("conversation_id")) }

/** A linked app among the inbox's folder tabs. */
internal fun appTab(id: String) = "app:$id"

internal data class PluginApp(
    val id: String,
    val peerId: String,
    val source: String,
    val name: String,
    val linked: Boolean,
    val unread: Int,
    val threadCount: Int,
    val icon: String = "",
    // The person chose it.
    val ownIcon: Boolean = false,
    // What the person's own QR code in that app says: others scan it there to add them.
    val contactCode: String = "",
    // How somebody can be searched for and added in that app. Empty: not from here.
    val findBy: List<FindBy> = emptyList(),
    // Whether its chats may be translated.
    val ai: Boolean = true,
) {
    companion object {
        fun decode(row: JSONObject) = PluginApp(
            row.getString("app_id"), row.getString("peer_id"), row.getString("source"),
            row.getString("name"), row.optBoolean("linked"), row.optInt("unread").coerceAtLeast(0),
            row.optInt("thread_count").coerceAtLeast(0), row.string("icon"), row.optBoolean("own_icon"),
            row.string("contact_code"),
            row.optJSONObject("add_contact")?.array("by").orEmpty().map { FindBy(it.string("by"), it.string("label")) }.filter { it.by.isNotBlank() },
            !withoutAi(row),
        )
    }
}

internal data class PluginConnection(val source: String, val name: String, val status: String,
                                     val peerId: String = "", val appId: String = "") {
    val waiting get() = status == "requested" || status == "accepted"
    val failed get() = status == "expired" || status == "refused"
    companion object {
        fun decode(row: JSONObject) = PluginConnection(row.getString("source"),
            row.optString("name").ifBlank { row.getString("source") }, row.optString("status"),
            row.string("peer_id"), row.string("app_id"))
    }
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
    var connections by mutableStateOf<List<PluginConnection>>(emptyList())
        private set
    // The first answer arrived, even if it was a failure.
    var connectionsLoaded by mutableStateOf(false)
        private set
    // Seen waiting since the app started. An older failure is no news.
    private var recent by mutableStateOf(emptySet<String>())
    private var linkedBefore = emptySet<String>()
    // A timeout is an ordinary failure. Uncaught, it would silently cancel the screen's work.
    private suspend fun request(kind: String, args: JSONObject, late: String? = null): JSONObject =
        try { dispatch(kind, args) } catch (_: TimeoutCancellationException) { throw IllegalStateException(late) }

    /** The linked apps. Each has a tab. */
    val tabs get() = apps.filter { it.linked }.map { it.id }

    /** Contacts that only carry an app's messages. They are no chats of their own. */
    val carrierPeers get() = carriersOf(apps, connections)

    suspend fun load() {
        loading = true
        try {
            apps = request("plugin_apps", JSONObject()).array("apps").map(PluginApp::decode)
            failure = null
        } catch (cancel: CancellationException) { throw cancel }
        catch (e: Exception) { failure = e.message ?: "Couldn’t load apps." }
        finally {
            loading = false
            loaded = true
        }
    }

    suspend fun link(app: PluginApp, linked: Boolean) {
        try {
            val result = request("plugin_link", JSONObject().put("app_id", app.id).put("linked", linked))
            apps = result.array("apps").map(PluginApp::decode)
            failure = null
        } catch (e: Exception) {
            failure = e.message ?: "Couldn’t update this app folder."
            throw e
        }
    }

    /** For this person only. Null [picture]: the app's own again. */
    suspend fun setPicture(app: PluginApp, picture: JSONObject?) {
        request("set_folder_picture", JSONObject().put("app_id", app.id).put("picture", picture ?: JSONObject().put("kind", "none")))
        load()
    }

    /** False for a conversation whose app is unlinked. It stays in its folders, out of sight. */
    fun shows(ref: String) = !isAppRef(ref) || apps.any { it.linked && ref.startsWith("app:${it.id}:") }

    fun connection(source: String): PluginConnection? = connections.filter { it.source == source }
        .let { found -> found.firstOrNull { it.waiting } ?: found.lastOrNull() }

    /** What the person may still wait for, or has to scan again. */
    val pending get() = connections.filter { it.waiting || it.failed && it.source in recent }
        .distinctBy { it.source }

    fun connectedApp(source: String): PluginApp? {
        val link = connection(source)?.takeIf { it.status == "connected" } ?: return null
        if (link.appId.isNotBlank()) return apps.firstOrNull { it.id == link.appId && it.linked }
        val found = apps.filter { it.linked && it.source == source }
        return found.firstOrNull { it.id !in linkedBefore } ?: found.firstOrNull()
    }

    fun forget(source: String) { recent = recent - source }

    suspend fun connect(code: ConnectionCode) {
        val before = apps.filter { it.linked }.mapTo(hashSetOf()) { it.id }
        request("plugin_connect", JSONObject().put("friends_id", code.id).put("source", code.source)
            .put("name", code.name).put("code", code.code).put("key", code.key)
            .putOpt("endpoint", code.endpoint).putOpt("relay", code.relay)
            .putOpt("direct", code.direct?.let { JSONArray(it) }))
        linkedBefore = before
        recent = recent + code.source
        connections = connections.filterNot { it.source == code.source } +
            PluginConnection(code.source, code.name, "requested")
    }

    suspend fun loadConnections() {
        val before = connections
        try {
            val next = request("plugin_connections", JSONObject()).array("connections").map(PluginConnection::decode)
            // Asked before the newest connection began.
            if (connections !== before) return
            // Have the new folder at hand before saying that it is there.
            if (before.any { old -> old.waiting && next.none { it.source == old.source && (it.waiting || it.failed) } }) load()
            recent = recent + next.filter { it.waiting }.map { it.source }
            if (connections === before) connections = next
        } catch (cancel: CancellationException) { throw cancel }
        catch (_: Exception) { /* Asked again while something is waiting. */ }
        finally { connectionsLoaded = true }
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
