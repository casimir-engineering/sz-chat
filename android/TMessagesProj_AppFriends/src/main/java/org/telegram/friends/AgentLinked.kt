package org.telegram.friends

import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.TimeoutCancellationException
import org.json.JSONObject

// The chats of linked apps, for the Assistant in the app. The library keeps an agent's access for the person's own chats
// only, and refuses the others, so that agents from outside never get them. What the Assistant here may read of them is
// kept on this phone.

/** Whether "All chats", or a folder, also means the chats of linked apps. Before version 66 it didn't. */
internal enum class LinkedReach { UNASKED, YES, NO }

/** What the agent may read until that is changed, with the chats of linked apps that were chosen one by one. */
internal fun Allowed.whole(grant: Access): Access =
    if (linkedChats.isEmpty()) grant else grant.copy(chats = grant.chats + linkedChats, titles = true, excerpts = true)

/**
 * [access] without the chats of linked apps that were deleted or that the Assistant can't have, only to count it for the
 * person. They stay chosen: a deleted one counts again once somebody writes in it.
 */
internal fun counted(access: Access): Access {
    if (access.chats.none(::isAppRef)) return access
    // Older ones may be missing in the list.
    val list = FriendsHost.list.value?.takeUnless { it.optBoolean("more_linked") } ?: return access.copy(chats = access.chats.filterNotTo(mutableSetOf()) { shut(it) })
    val there = list.entries("rows").map { it.string("conversation_id") }.filterNotTo(hashSetOf()) { shut(it) }
    return access.copy(chats = access.chats.filterTo(mutableSetOf()) { !isAppRef(it) || it in there })
}

/** Of the chats chosen one by one in linked apps, how many are there. */
internal fun Allowed.linkedCount() = counted(Access(chats = linkedChats)).chats.size

/** [grant] in words, for the person. */
internal fun Allowed.summary(grant: Access) =
    if (grant.all && linked != LinkedReach.YES && hasLinkedChats()) allBut(linkedCount()) else counted(grant).summary()

/** All chats, but of linked apps only those [chosen] one by one. */
internal fun allBut(chosen: Int) = if (chosen == 0) "all chats except your linked apps" else "all chats, but only $chosen from your linked apps"

/** Saves what the agent may read from now on. A new choice of all chats or of a folder is [wider]: it includes linked apps. */
internal suspend fun AssistantSession.allow(agent: Agent, rights: Allowed, next: Access, wider: Boolean): Boolean {
    val linked = next.chats.filterTo(mutableSetOf(), ::isAppRef)
    // What is taken away is gone even if the rest can't be saved.
    rights.linkedChats = rights.linkedChats intersect linked
    val own = next.copy(chats = next.chats - linked)
    if (!save(agent, agent.name, agent.model, if (own.coversChats) own else Access())) return false
    rights.linkedChats = linked
    if (wider) rights.linked = LinkedReach.YES
    rights.reads = true
    return true
}

internal fun hasLinkedChats() = FriendsHost.list.value?.entries("rows").orEmpty().map { it.string("conversation_id") }.any { isAppRef(it) && !shut(it) }

/** The name of the tab that a linked chat is in. */
internal fun tabOf(row: JSONObject) = chatApp(row)?.string("name").orEmpty()

/**
 * The older chats of linked apps, which the list leaves out. They are on this phone already: nothing is fetched for them,
 * and none of their messages is loaded.
 */
internal suspend fun olderLinked(known: Set<String>): Map<String, JSONObject> {
    val apps = FriendsHost.call("plugin_apps", JSONObject()).entries("apps").map(PluginApp::decode).filter { it.linked && it.ai }
    val found = LinkedHashMap<String, JSONObject>()
    for (app in apps) {
        var read = 0
        do {
            val page = assistantCall("plugin_threads", JSONObject().put("app_id", app.id).put("offset", read))
            val rows = page.entries("threads")
            read += rows.size
            for (row in rows) {
                val ref = row.string("ref")
                if (!isAppRef(ref) || ref in known) continue
                val title = row.string("title")
                found[ref] = JSONObject().put("conversation_id", ref).put("title", title).put("avatar", initialsAvatar(title))
                    .put("subtitle", row.string("text")).put("timestamp_ms", row.optLong("timestamp_ms")).put("unread_count", row.optInt("unread"))
                    .put("unread", row.optInt("unread") > 0).put("group", row.optBoolean("group")).put("can_send", row.optBoolean("can_reply"))
                    .put("app", JSONObject().put("id", app.id).put("name", app.name).put("icon", app.icon))
            }
        } while (page.optBoolean("more") && rows.isNotEmpty() && read < 5000)
    }
    return found
}

/** Gets [AssistantSession.older] ready, once for each state of the linked apps. */
internal suspend fun AssistantSession.loadOlder() {
    val list = FriendsHost.list.value ?: return
    if (!list.optBoolean("more_linked")) { older = emptyMap(); olderAt = null; return }
    val now = list.optLong("plugins_revision")
    if (olderAt == now) return
    try {
        older = olderLinked(list.entries("rows").mapTo(hashSetOf()) { it.string("conversation_id") })
        olderAt = now
    } catch (_: TimeoutCancellationException) { } catch (cancel: CancellationException) { throw cancel }
    catch (_: Exception) { /* Those in the list are there. */ }
}
