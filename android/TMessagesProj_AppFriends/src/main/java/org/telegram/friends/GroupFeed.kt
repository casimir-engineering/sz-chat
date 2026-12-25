package org.telegram.friends

import androidx.compose.runtime.*
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import app.shenzhen.friends.embed.SZFriends
import app.shenzhen.friends.plugin.FriendsException
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.*
import org.json.JSONArray
import org.json.JSONObject

internal interface GroupSession {
    val data: JSONObject?
    val failure: Boolean
    var revision: Int
    suspend fun answer(join: Boolean)
    suspend fun send(draft: Draft)
    val searchable: Boolean get() = false
    fun seek(historyId: String?) { revision++ }
    suspend fun search(fields: JSONObject): JSONObject = error("Group search unavailable")
    suspend fun markRead(through: String) {}
    suspend fun earlier()
    suspend fun members(offset: Int): JSONObject
    /** React to a message, edit it or take it back. */
    suspend fun change(kind: String, item: String, fields: JSONObject = JSONObject()): Unit = error("Unavailable")
    /** What of the group itself can be changed here: its name ("rename"), its picture ("picture"). */
    val changeable: Set<String> get() = emptySet()
    suspend fun changeGroup(fields: JSONObject): Unit = error("Unavailable")
    /** What this person can do about who is in the group: "add", "remove", "leave". */
    val membership: Set<String> get() = emptySet()
    suspend fun changeMembers(add: List<String> = emptyList(), remove: List<String> = emptyList()): Unit = error("Unavailable")
    suspend fun leave(): Unit = error("Unavailable")
}

internal class GroupFeed(val account: String, val id: String? = null, private var anchor: String? = null) : GroupSession {
    override var data by mutableStateOf<JSONObject?>(null)
        private set
    override var failure by mutableStateOf(false)
        private set
    override var revision by mutableIntStateOf(0)
    @Volatile private var subscription: String? = null
    var depth: ChatDepth? = null
    private var shown = 0

    private fun current() = account.isNotBlank() && FriendsHost.ready.value && SZFriends.role() == "standalone" &&
        FriendsHost.list.value?.optJSONObject("footer")?.string("friends_id") == account &&
        "groups" in FriendsHost.helperCapabilities()

    val supportsOwner get() = "groups.owner" in FriendsHost.helperCapabilities()

    override val searchable get() = "groups.search" in FriendsHost.helperCapabilities()

    override suspend fun search(fields: JSONObject): JSONObject {
        check(current() && searchable && id != null && fields.string("group_id") == id)
        val result = FriendsHost.call("search_messages", fields)
        check(current())
        return result
    }

    override fun seek(historyId: String?) {
        anchor = historyId
        revision++
    }

    suspend fun create(title: String, ids: List<String>, token: String, direct: Boolean): String {
        check(id == null && current() && (direct || supportsOwner))
        val created = withContext(Dispatchers.Default) {
            val fields = groupCreation(title, ids, FriendsHost.list.value, token, direct)
            check(current() && (direct || supportsOwner))
            FriendsHost.call("create_group", fields).string("group_id")
        }
        check(current() && validGroupId(created))
        return created
    }

    override suspend fun members(offset: Int): JSONObject {
        check(id != null && current() && supportsOwner && offset >= 0 &&
            distributed(data) && (data?.optBoolean("is_creator") == true || groupMentions(data)))
        val page = FriendsHost.call("group_members", JSONObject().put("group_id", id).put("offset", offset))
        check(current() && (page.isNull("group_id") || page.string("group_id") == id))
        return page
    }

    override suspend fun change(kind: String, item: String, fields: JSONObject) {
        check(id != null && current())
        FriendsHost.call(kind, fields.put("conversation_id", "group:$id").put("item_id", item))
    }

    override val changeable get() = if ("groups.change" !in FriendsHost.helperCapabilities()) emptySet()
        else data?.takeIf { it.has("features") }?.strings("features").orEmpty().toSet().intersect(setOf("rename", "picture"))

    override suspend fun changeGroup(fields: JSONObject) {
        check(id != null && current())
        FriendsHost.call("change_group", fields.put("group_id", id))
    }

    override val membership get() = if ("groups.members" !in FriendsHost.helperCapabilities()) emptySet()
        else data?.takeIf { it.has("features") }?.strings("features").orEmpty().toSet().intersect(setOf("add", "remove", "leave"))

    override suspend fun changeMembers(add: List<String>, remove: List<String>) {
        check(id != null && current())
        FriendsHost.call("change_members", JSONObject().put("group_id", id).apply {
            if (add.isNotEmpty()) put("add", JSONArray(add))
            if (remove.isNotEmpty()) put("remove", JSONArray(remove))
        })
    }

    override suspend fun leave() {
        check(id != null && current())
        FriendsHost.call("leave_group", JSONObject().put("group_id", id))
    }

    override suspend fun answer(join: Boolean) {
        check(id != null && current() && data?.string("state") == "invited")
        FriendsHost.call(if (join) "accept_group" else "decline_group", JSONObject().put("group_id", id))
    }

    override suspend fun send(draft: Draft) {
        check(id != null && current() && canSendGroup(data))
        sendToGroup(id, draft)
        if (anchor != null || data?.optBoolean("has_later") == true) seek(null)
    }

    override suspend fun markRead(through: String) {
        check(!id.isNullOrBlank() && current() && through.isNotBlank())
        markGroupRead(id, through)
    }

    suspend fun markFromInbox(group: String, through: String): Boolean {
        check(id == null && current() && data?.entries("groups")?.any {
            it.string("group_id") == group && it.optInt("unread_count") > 0
        } == true)
        markGroupRead(group, through)
        return current() && data?.entries("groups")?.any {
            it.string("group_id") == group && it.string("latest_history_id") == through
        } == true
    }

    override suspend fun earlier() {
        val sub = subscription ?: return
        check(id != null && current() && data?.optBoolean("has_earlier") == true)
        val load: suspend () -> Unit = { FriendsHost.call("load_earlier", JSONObject().put("subscription", sub)) }
        depth?.page(load) ?: load()
    }

    suspend fun observe(version: Int) = coroutineScope {
        var owned: String? = null
        failure = false
        if (shown != version) { shown = version; depth?.reset() }
        depth?.begin()
        var last: JSONObject? = null
        try {
            check(current())
            val fields = JSONObject().put("view", if (id == null) "groups" else "group_conversation")
            if (id != null) fields.put("params", JSONObject().put("group_id", id).apply {
                if (searchable && !anchor.isNullOrBlank()) put("message_id", anchor)
            })
            withContext(NonCancellable) {
                val routed = FriendsHost.request(FriendsHost.HOST, "subscribe", fields)
                val sub = routed.reply.optJSONObject("result")?.string("subscription")
                check(!sub.isNullOrBlank())
                owned = sub
                if (version != revision) return@withContext
                subscription = sub
                fun update(frame: JSONObject) {
                    val next = frame.optJSONObject("data") ?: return
                    if (version == revision && subscription == sub && current() && (id == null || next.string("group_id") == id)) {
                        last = next
                        if (depth?.accept(next.optJSONArray("messages"), next.optBoolean("has_earlier")) != false) data = next
                    }
                }
                routed.snapshot?.let(::update)
                FriendsHost.watch(sub, ::update)
            }
            depth?.again({ FriendsHost.call("load_earlier", JSONObject().put("subscription", owned)) }) { last?.let { data = it } }
            awaitCancellation()
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            if (version == revision) {
                anchor = null // A deleted search target must not strand Retry on the same missing message.
                data = null
                failure = true
            }
        } finally {
            val sub = owned
            if (subscription == sub) subscription = null
            if (sub != null) withContext(NonCancellable) {
                FriendsHost.unwatch(sub)
                runCatching { FriendsHost.call("unsubscribe", JSONObject().put("subscription", sub)) }
            }
        }
    }
}

@Composable
internal fun groups(ready: Boolean, account: String, id: String? = null, highlight: String? = null): GroupFeed? {
    if (!ready || account.isBlank() || SZFriends.role() != "standalone" ||
        "groups" !in FriendsHost.helperCapabilities() || (id != null && !validGroupId(id))) return null
    val depth = if (id == null) null else rememberChatDepth(id)
    val feed = remember(account, id, highlight) { GroupFeed(account, id, highlight).also { it.depth = depth } }
    val owner = LocalLifecycleOwner.current
    val version = feed.revision
    LaunchedEffect(feed, owner, version) {
        owner.repeatOnLifecycle(Lifecycle.State.STARTED) { feed.observe(version) }
    }
    return feed
}

internal fun groupFailure(error: Exception, direct: Boolean = false, sending: Boolean = false) = when ((error as? FriendsException)?.code) {
    "group_single_device" -> GROUP_DEVICE_NOTICE
    "group_needs_update" -> if (sending) GROUP_UPDATE_NOTICE else "Someone in this group needs to update SZ Chat first."
    "not_allowed" -> if (direct) "Everyone in a direct group must be friends with each other."
        else if (sending) "Couldn’t send. Check that you’re still friends with the group’s creator."
        else "The group can’t be updated. Check your friendship with the creator and try again."
    "stale", "not_found" -> "This group changed. Reopen the chat and try again."
    else -> if (sending) "Couldn’t send. Please try again." else "Couldn’t update the group. Please try again."
}

internal suspend fun markGroupRead(group: String, through: String) {
    check(validGroupId(group) && "mesh.relay" in FriendsHost.helperCapabilities())
    val fields = JSONObject().put("group_id", group)
    check(through.isNotBlank())
    fields.put("through_history_id", through)
    FriendsHost.call("mark_group_read", fields)
}

/** Whether the library keeps a group on one device of each member. */
internal fun groupsOnOneDevice() = "groups.change" !in FriendsHost.helperCapabilities()
