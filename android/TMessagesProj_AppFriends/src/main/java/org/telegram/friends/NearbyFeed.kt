package org.telegram.friends

import androidx.compose.runtime.*
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import app.shenzhen.friends.nearby.BleEffort
import app.shenzhen.friends.embed.SZFriends
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.*
import org.json.JSONObject

internal interface NearbySession {
    val data: JSONObject?
    val failure: Boolean
    fun retry()
    suspend fun act(person: NearbyPerson?, command: String, target: String)
    suspend fun requestCard(person: NearbyPerson, update: (JSONObject) -> Unit)
    /** The view of a request that came through a linked app. */
    suspend fun appRequest(id: String, update: (JSONObject) -> Unit) {}
}

private class NearbyFeed(private val account: String) : NearbySession {
    override var data by mutableStateOf<JSONObject?>(null)
        private set
    override var failure by mutableStateOf(false)
        private set
    var revision by mutableIntStateOf(0)
        private set
    override fun retry() { revision++ }

    private fun current() = account.isNotBlank() && FriendsHost.ready.value && SZFriends.role() == "standalone" &&
        FriendsHost.list.value?.optJSONObject("footer")?.string("friends_id") == account

    override suspend fun act(person: NearbyPerson?, command: String, target: String) {
        check(current())
        if (person != null) {
            val live = nearbyPeople(FriendsHost.list.value, data).firstOrNull { it.key == person.key }
            check(live != null && live.state == person.state && live.name == person.name &&
                live.unconfirmed == person.unconfirmed && live.subtitle == person.subtitle)
            FriendsHost.call(command, live.fields(command))
        } else {
            check(nearbyAction(data, command, target))
            if (command == "open_settings") {
                val resolved = CompletableDeferred<Boolean>()
                val page = if (target.endsWith("_privacy")) "app" else target
                SZFriends.command("openUrl", JSONObject().put("url", "szfriends-settings:$page")) { answer, _ ->
                    resolved.complete(runCatching { answer != null && JSONObject(answer).optBoolean("done") }.getOrDefault(false))
                }
                check(withTimeout(5000) { resolved.await() })
            } else FriendsHost.call(command)
        }
    }

    override suspend fun requestCard(person: NearbyPerson, update: (JSONObject) -> Unit) {
        check(current() && person.request && "conversation.preview" in FriendsHost.helperCapabilities())
        val fields = JSONObject().put("view", "conversation_preview")
            .put("params", JSONObject().put("conversation_id", person.id))
        subscribe(fields) { snapshot ->
            val card = snapshot.optJSONObject("request")
            if (snapshot.string("conversation_id") == person.id && card != null &&
                card.string("direction") == (if (person.state == NearbyState.Pending) "outgoing" else "incoming")) update(card)
        }
    }

    override suspend fun appRequest(id: String, update: (JSONObject) -> Unit) {
        check(current() && isAppRequest(id))
        watchChat(id, null) { _, view -> if (current()) update(view) }
    }

    suspend fun observe() {
        failure = false
        // Its own: opened again, the next one may begin before this one has ended.
        val hold = "nearby ${java.util.UUID.randomUUID()}"
        BleEffort.hold(hold, true)
        try {
            check(current())
            // Entering this tab starts discovery. Only a visibility button can advertise.
            FriendsHost.call("activate")
            subscribe(JSONObject().put("view", "nearby")) { snapshot ->
                if (snapshot.optJSONObject("footer")?.string("friends_id") == account) data = snapshot
            }
        } catch (_: TimeoutCancellationException) { failure = true }
        catch (cancel: CancellationException) { throw cancel }
        catch (_: Exception) { failure = true }
        finally {
            BleEffort.hold(hold, false)
            data = null
        }
    }

    private suspend fun subscribe(fields: JSONObject, update: (JSONObject) -> Unit) {
        val sub = withContext(NonCancellable) {
            check(current())
            val routed = FriendsHost.request(FriendsHost.HOST, "subscribe", fields)
            val id = routed.reply.optJSONObject("result")?.string("subscription")
            check(!id.isNullOrBlank())
            fun snapshot(frame: JSONObject) {
                if (current()) frame.optJSONObject("data")?.let(update)
            }
            routed.snapshot?.let(::snapshot)
            FriendsHost.watch(id, ::snapshot)
            id
        }
        try { awaitCancellation() }
        finally {
            withContext(NonCancellable) {
                FriendsHost.unwatch(sub)
                runCatching { FriendsHost.call("unsubscribe", JSONObject().put("subscription", sub)) }
            }
        }
    }
}

@Composable
internal fun Nearby(inbox: JSONObject?, top: @Composable () -> Unit, open: (String) -> Unit) {
    val account = inbox?.optJSONObject("footer")?.string("friends_id").orEmpty()
    if (account.isBlank() || inbox?.string("state") == "device_removed") {
        top()
        return
    }
    val lifecycle = LocalLifecycleOwner.current
    key(account) {
        val feed = remember { NearbyFeed(account) }
        LaunchedEffect(lifecycle, feed.revision) {
            lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) { feed.observe() }
        }
        NearbyContent(requireNotNull(inbox), feed, open, top) { id ->
            if (FriendsHost.ready.value && FriendsHost.list.value?.optJSONObject("footer")?.string("friends_id") == account &&
                dialogs(FriendsHost.list.value, null).any { it.string("conversation_id") == id &&
                    !it.optBoolean("blocked") && it.string("drop_label").isNotBlank() }) open(id)
        }
    }
}
