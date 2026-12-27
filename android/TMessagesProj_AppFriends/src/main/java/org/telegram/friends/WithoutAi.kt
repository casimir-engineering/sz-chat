package org.telegram.friends

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import app.shenzhen.friends.plugin.FriendsHost
import org.json.JSONObject

// Some linked apps want none of their chats translated, turned from voice into text or read by the Assistant. There,
// whatever would do that is left out, and nothing says why. Voice messages of linked apps have no text line here in any case, see [MessageBubble].

/** Whether [app], as a row, a chat or the list of apps shows it, allows none of it. */
internal fun withoutAi(app: JSONObject?) = app?.opt("ai") == false

/**
 * What a chat says about its translation, as everything here takes it. Where its app allows none there is only what the
 * app itself has translated, which is [own], can be turned off and on, and is nobody's work here.
 */
internal fun chatTranslate(data: JSONObject?): JSONObject? {
    val said = data?.optJSONObject("translate")
    if (!withoutAi(data?.optJSONObject("app"))) return said
    return JSONObject().put("closed", true).apply {
        if (said != null) put("own", true).put("given", said.optBoolean("given")).put("hidden", said.optBoolean("hidden"))
        // A bar that can be hidden says whether it is.
        if (said?.has("hidden") == true) put("hides", true)
    }
}

/** Nobody here may translate in this chat. */
internal fun closed(translate: JSONObject?) = translate?.optBoolean("closed") == true

/** Its app has translated some of it. */
internal fun own(translate: JSONObject?) = closed(translate) && translate?.optBoolean("own") == true

/** The linked apps, by tab, whose chats aren't there for the Assistant. */
internal object ShutApps {
    var tabs by mutableStateOf(emptySet<String>())
    /** From the chats and from the list of apps: either can be the first to know. */
    fun find(rows: Collection<JSONObject>, apps: List<PluginApp>): Set<String> =
        rows.mapNotNull(::chatApp).filter(::withoutAi).mapTo(sortedSetOf()) { appTab(it.string("id")) } + apps.filterNot { it.ai }.map { appTab(it.id) }
    /** The same for work that goes on while no page of the app is there to notice it. */
    suspend fun look() {
        val apps = if ("chat.plugins" in FriendsHost.helperCapabilities()) FriendsHost.call("plugin_apps", JSONObject()).entries("apps").map(PluginApp::decode) else emptyList()
        tabs = find(FriendsHost.list.value?.entries("rows").orEmpty(), apps)
    }
}

/** Whether this chat is one of those, also where only its ID is known. */
internal fun shut(ref: String, tabs: Set<String> = ShutApps.tabs) = tabs.any { ref.startsWith("$it:") }

/** What the Assistant asks of the library, or does there. Said with it, so that the library gives it nothing of such chats. */
internal suspend fun assistantCall(kind: String, fields: JSONObject = JSONObject()): JSONObject = FriendsHost.call(kind, fields.put("assistant", true))

/** Lets go of the chats that the Assistant may no longer have, wherever it already had them. */
internal fun AssistantSession.leaveShut() {
    if (ShutApps.tabs.isEmpty()) return
    fun Access.without() = if (chats.any { shut(it) }) copy(chats = chats.filterNotTo(mutableSetOf()) { shut(it) }) else this
    once = once.without()
    using = using.without()
    if (initial.any { shut(it) }) initial = initial.filterNotTo(mutableSetOf()) { shut(it) }
    (pause as? Pause.Reading)?.takeIf { it.chat?.let { chat -> shut(chat) } == true }?.answer?.complete(Pause.Reading.Reply(Pause.Reading.Reach.NO))
    if (!refs.leave { shut(it) }) return
    // Any answer so far can hold something of them.
    left++
    for (index in turns.indices) if (!turns[index].user) turns[index] = turns[index].copy(stays = true)
}
