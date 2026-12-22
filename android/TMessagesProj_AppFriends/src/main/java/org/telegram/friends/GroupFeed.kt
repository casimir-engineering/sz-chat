package org.telegram.friends

import androidx.compose.runtime.*
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import app.shenzhen.friends.embed.SZFriends
import app.shenzhen.friends.plugin.FriendsException
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.*
import org.json.JSONObject

internal interface GroupSession {
    val data: JSONObject?
    val failure: Boolean
    var revision: Int
    suspend fun answer(join: Boolean)
    suspend fun send(draft: Draft)
    suspend fun earlier()
    suspend fun members(offset: Int): JSONObject
}

internal class GroupFeed(val account: String, val id: String? = null) : GroupSession {
    override var data by mutableStateOf<JSONObject?>(null)
        private set
    override var failure by mutableStateOf(false)
        private set
    override var revision by mutableIntStateOf(0)
    @Volatile private var subscription: String? = null

    private fun current() = account.isNotBlank() && FriendsHost.ready.value && SZFriends.role() == "standalone" &&
        FriendsHost.list.value?.optJSONObject("footer")?.string("friends_id") == account &&
        "groups" in FriendsHost.helperCapabilities()

    val supportsOwner get() = "groups.owner" in FriendsHost.helperCapabilities()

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
            distributed(data) && data?.optBoolean("is_creator") == true)
        val page = FriendsHost.call("group_members", JSONObject().put("group_id", id).put("offset", offset))
        check(current() && (page.isNull("group_id") || page.string("group_id") == id))
        return page
    }

    override suspend fun answer(join: Boolean) {
        check(id != null && current() && data?.string("state") == "invited")
        FriendsHost.call(if (join) "accept_group" else "decline_group", JSONObject().put("group_id", id))
    }

    override suspend fun send(draft: Draft) {
        check(id != null && current() && canSendGroup(data))
        FriendsHost.call("send_group_message", groupMessage(id, draft))
        if (data?.optBoolean("has_later") == true) revision++
    }

    override suspend fun earlier() {
        val sub = subscription ?: return
        check(id != null && current() && data?.optBoolean("has_earlier") == true)
        FriendsHost.call("load_earlier", JSONObject().put("subscription", sub))
    }

    suspend fun observe() {
        failure = false
        try {
            check(current())
            val fields = JSONObject().put("view", if (id == null) "groups" else "group_conversation")
            if (id != null) fields.put("params", JSONObject().put("group_id", id))
            withContext(NonCancellable) {
                val routed = FriendsHost.request(FriendsHost.HOST, "subscribe", fields)
                val sub = routed.reply.optJSONObject("result")?.string("subscription")
                check(!sub.isNullOrBlank())
                subscription = sub
                fun update(frame: JSONObject) {
                    val next = frame.optJSONObject("data") ?: return
                    if (subscription == sub && current() && (id == null || next.string("group_id") == id)) data = next
                }
                routed.snapshot?.let(::update)
                FriendsHost.watch(sub, ::update)
            }
            awaitCancellation()
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            data = null
            failure = true
        } finally {
            val sub = subscription
            subscription = null
            if (sub != null) withContext(NonCancellable) {
                FriendsHost.unwatch(sub)
                runCatching { FriendsHost.call("unsubscribe", JSONObject().put("subscription", sub)) }
            }
        }
    }
}

@Composable
internal fun groups(ready: Boolean, account: String, id: String? = null): GroupFeed? {
    if (!ready || account.isBlank() || SZFriends.role() != "standalone" ||
        "groups" !in FriendsHost.helperCapabilities() || (id != null && !validGroupId(id))) return null
    val feed = remember(account, id) { GroupFeed(account, id) }
    val owner = LocalLifecycleOwner.current
    LaunchedEffect(feed, owner, feed.revision) {
        owner.repeatOnLifecycle(Lifecycle.State.STARTED) { feed.observe() }
    }
    return feed
}

internal fun groupFailure(error: Exception, direct: Boolean = false) = when ((error as? FriendsException)?.code) {
    "group_single_device" -> GROUP_DEVICE_NOTICE
    "not_allowed" -> if (direct) "Everyone in a direct group must be friends with each other."
        else "The group can’t be updated. Check your friendship with the creator and try again."
    "stale", "not_found" -> "This group changed. Reopen the chat and try again."
    else -> "Couldn’t update the group. Please try again."
}
