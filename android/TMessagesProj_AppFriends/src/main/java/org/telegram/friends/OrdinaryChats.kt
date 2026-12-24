package org.telegram.friends

import androidx.compose.runtime.*
import app.shenzhen.friends.plugin.FriendsHost
import org.json.JSONArray
import org.json.JSONObject

// Some contacts only carry an app's messages. They are no chats of their own, so every list of chats to choose
// from starts with shownChats and never with FriendsHost.list. Where only friends will do (calls, new groups,
// Assistant), it starts with ordinaryChats, which leaves out the chats of linked apps and channels too.

internal fun carriersOf(apps: List<PluginApp>, connections: List<PluginConnection>): Set<String> =
    apps.filter { it.linked }.mapTo(hashSetOf()) { it.peerId }.apply {
        connections.mapNotNullTo(this) { link -> link.peerId.ifBlank { null } }
    }

private fun JSONObject.withRows(keep: (String) -> Boolean): JSONObject {
    val rows = entries("rows")
    val kept = rows.filter { keep(it.string("conversation_id")) }
    if (kept.size == rows.size) return this
    return JSONObject(this, keys().asSequence().toList().toTypedArray()).put("rows", JSONArray(kept))
}

/** The list without [carriers]. Null while those aren't known. */
internal fun shownChats(list: JSONObject?, carriers: Set<String>?): JSONObject? =
    if (list == null || carriers == null) null else list.withRows { it !in carriers }

/** The person's own chats, without those of linked apps and channels. */
internal fun ordinaryChats(list: JSONObject?, carriers: Set<String>?): JSONObject? =
    shownChats(list, carriers)?.withRows { !isLinkedRef(it) }

/** Null until the linked apps are loaded. */
internal val LocalCarriers = compositionLocalOf<Set<String>?> { emptySet() }

@Composable
internal fun ordinaryChats(): JSONObject? {
    val list by FriendsHost.list.collectAsState()
    val carriers = LocalCarriers.current
    return remember(list, carriers) { ordinaryChats(list, carriers) }
}

/** The person's groups, to forward to. Null where there are none to offer. */
internal val LocalGroups = compositionLocalOf<JSONObject?> { null }

@Composable
internal fun shownChats(): JSONObject? {
    val list by FriendsHost.list.collectAsState()
    val carriers = LocalCarriers.current
    return remember(list, carriers) { shownChats(list, carriers) }
}

/** For work without a screen. Asks the library, and throws rather than let such a contact pass as a chat. */
internal suspend fun currentOrdinaryChats(): JSONObject? {
    // Taken first: a contact that comes later isn't in it.
    val list = FriendsHost.list.value
    val able = FriendsHost.helperCapabilities()
    check(FriendsHost.ready.value && able.isNotEmpty())
    if ("chat.plugins" !in able) return ordinaryChats(list, emptySet())
    suspend fun rows(kind: String, field: String): List<JSONObject> {
        val rows = FriendsHost.call(kind).getJSONArray(field)
        return List(rows.length()) { rows.getJSONObject(it) }
    }
    val connections = if ("chat.plugins2" in able)
        rows("plugin_connections", "connections").map(PluginConnection::decode) else emptyList()
    return ordinaryChats(list, carriersOf(rows("plugin_apps", "apps").map(PluginApp::decode), connections))
}
