package org.telegram.friends

import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.io.File

// Reading feedback, for those who hold a channel's key. Channels aren't chats: they are added to the chat list only
// where it is drawn, so that folders, Assistant and the phone's assistant never see them.

/** Where someone may answer: their Friends ID and the name they gave, and the chat with them if they are a friend. */
internal data class FeedbackContact(val id: String, val name: String, val chat: String)

internal data class ChannelItem(val id: String, val n: Long, val text: String, val source: String, val screen: String,
                                val at: Long, val image: String, val contact: FeedbackContact?) {
    companion object {
        fun decode(row: JSONObject) = ChannelItem(row.getString("id"), row.optLong("n"), row.string("text"),
            source(row), row.string("screen"), row.optLong("received_at_ms").takeIf { it > 0 } ?: row.optLong("sent_at_ms"),
            row.string("image_path"),
            row.optJSONObject("reply_to")?.let { FeedbackContact(it.string("friends_id"), it.string("name"), it.string("conversation_id")) }
                ?.takeIf { it.id.isNotBlank() })

        /** "SZ Chat 0.5 (55) · Android 16 · Google Pixel 9". */
        private fun source(row: JSONObject): String {
            val app = row.optJSONObject("app") ?: JSONObject()
            val build = app.string("build")
            val version = app.string("version") + if (build.isBlank()) "" else " ($build)"
            return listOf("SZ Chat $version".trim(), row.string("system").ifBlank { app.string("platform") }, row.string("device"))
                .filter { it.isNotBlank() }.joinToString(" · ")
        }
    }
}

internal class ChannelStore {
    /** As rows of the chat list, newest first. */
    var rows by mutableStateOf<List<JSONObject>>(emptyList())
        private set

    private suspend fun request(kind: String, args: JSONObject = JSONObject()): JSONObject =
        try { FriendsHost.call(kind, args) } catch (late: TimeoutCancellationException) { throw IllegalStateException(late) }

    suspend fun load() {
        rows = request("channels").entries("channels").map { channel ->
            val latest = channel.optJSONObject("latest")
            val time = latest?.optLong("timestamp_ms") ?: 0
            JSONObject().put("kind", "channel").put("conversation_id", "channel:" + channel.getString("id"))
                .put("channel_id", channel.getString("id")).put("title", channel.string("name"))
                .put("subtitle", when {
                    latest != null -> latest.string("text").ifBlank { "Screenshot" }
                    channel.optBoolean("loading") -> "Loading…"
                    else -> "No feedback yet"
                })
                .put("timestamp_ms", time).put("time_label", chatTime(time)).put("unread_count", channel.optInt("unread"))
        }.sortedByDescending { it.optLong("timestamp_ms") }
    }

    /** The channel's ID, to open it. */
    suspend fun add(link: String): String? {
        val answer = request("channel_add", JSONObject().put("link", link))
        load()
        return answer.string("id").ifBlank { null }
    }

    suspend fun remove(id: String) { request("channel_remove", JSONObject().put("channel_id", id)); load() }

    class Items(val items: List<ChannelItem>, val more: Boolean, val loading: Boolean)

    /** Newest first. */
    suspend fun items(id: String, before: Long?, limit: Int): Items {
        val answer = request("channel_items", JSONObject().put("channel_id", id).put("limit", limit).putOpt("before", before))
        return Items(answer.entries("items").map(ChannelItem::decode).sortedByDescending { it.n },
            answer.optBoolean("more"), answer.optBoolean("loading"))
    }

    /** New feedback arrives at once while this runs. */
    suspend fun watch() {
        try {
            request("channels_watch", JSONObject().put("on", true))
            awaitCancellation()
        } finally {
            withContext(NonCancellable) { runCatching { request("channels_watch", JSONObject().put("on", false)) } }
        }
    }

    suspend fun read(id: String, n: Long) { request("channel_read", JSONObject().put("channel_id", id).put("n", n)); load() }
    suspend fun delete(id: String, item: String) { request("channel_delete", JSONObject().put("channel_id", id).put("item", item)); load() }
}

@Composable
internal fun FollowFeedback(channels: ChannelStore, revision: Any?) {
    val on = revision != null
    val owner = LocalLifecycleOwner.current
    LaunchedEffect(on) { Feedback.available = on }
    LaunchedEffect(channels, revision) {
        if (on) try { channels.load() }
        catch (cancel: CancellationException) { throw cancel }
        catch (_: Exception) { /* Shows what it has. The next change asks again. */ }
    }
    LaunchedEffect(channels, on, owner) {
        if (on) owner.lifecycle.repeatOnLifecycle(Lifecycle.State.RESUMED) {
            try { channels.watch() }
            catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { /* They still arrive, only later. */ }
        }
    }
}

@Composable
internal fun ChannelAvatar(size: Dp) {
    Box(Modifier.size(size).background(MaterialTheme.colorScheme.primary, CircleShape), Alignment.Center) {
        Icon(painterResource(R.drawable.feedback), "Feedback", Modifier.size(size * .54f), tint = MaterialTheme.colorScheme.onPrimary)
    }
}

/** Asked for every scanned reader link. */
@Composable
internal fun ReadChannel(name: String, link: String, ready: Boolean, channels: ChannelStore, open: (String?) -> Unit, close: () -> Unit) {
    val scope = rememberCoroutineScope()
    var busy by remember { mutableStateOf(false) }
    var failed by remember { mutableStateOf(false) }
    AlertDialog(onDismissRequest = { if (!busy) close() }, properties = folderDialog, title = { Text("Read $name?") },
        text = { Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Text("The feedback people send will appear in your chats.")
            if (failed) Text("Couldn’t add it. Please try again.", Modifier.semantics { liveRegion = LiveRegionMode.Polite },
                color = MaterialTheme.colorScheme.error)
        } },
        confirmButton = { TextButton(enabled = ready && !busy, onClick = {
            busy = true
            failed = false
            scope.launch {
                try { open(channels.add(link)) }
                catch (cancel: CancellationException) { throw cancel }
                catch (_: Exception) { failed = true }
                finally { busy = false }
            }
        }) { Text("Read") } },
        dismissButton = { TextButton(close, enabled = !busy) { Text("Cancel") } })
}

@Composable
internal fun ChannelScreen(id: String, channels: ChannelStore, revision: Any?, back: () -> Unit, answer: (FeedbackContact) -> Unit) {
    val scope = rememberCoroutineScope()
    val row = channels.rows.firstOrNull { it.string("channel_id") == id }
    var items by remember(id) { mutableStateOf<List<ChannelItem>?>(null) }
    var wanted by remember(id) { mutableIntStateOf(50) }
    var more by remember(id) { mutableStateOf(false) }
    var loading by remember(id) { mutableStateOf(true) }
    var read by remember(id) { mutableLongStateOf(0) }
    var busy by remember(id) { mutableStateOf(false) }
    var error by remember(id) { mutableStateOf<String?>(null) }
    var picture by remember(id) { mutableStateOf<File?>(null) }
    var deleting by remember(id) { mutableStateOf<ChannelItem?>(null) }
    var leaving by remember(id) { mutableStateOf(false) }
    fun perform(problem: String, act: suspend () -> Unit) {
        if (busy) return
        busy = true
        error = null
        scope.launch {
            try { act() }
            catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { error = problem }
            finally { busy = false }
        }
    }
    // Asked again with every change. Older feedback can arrive after it was asked for.
    val owner = LocalLifecycleOwner.current
    LaunchedEffect(id, revision, wanted, owner) { owner.repeatOnLifecycle(Lifecycle.State.RESUMED) {
        try {
            val all = mutableListOf<ChannelItem>()
            do {
                val page = channels.items(id, all.lastOrNull()?.n, minOf(100, wanted - all.size))
                all += page.items
                more = page.more
                loading = page.loading
            } while (page.more && page.items.isNotEmpty() && all.size < wanted)
            items = all
            error = null
            all.firstOrNull()?.n?.takeIf { it > read }?.let {
                channels.read(id, it)
                read = it
            }
        } catch (cancel: CancellationException) { throw cancel }
        catch (_: Exception) { error = "Couldn’t load the feedback." }
    } }
    // Removed here, or on another account.
    LaunchedEffect(row == null) { if (row == null) back() }
    picture?.let { PrivateImageViewer(it) { picture = null } }
    deleting?.let { item ->
        AlertDialog(onDismissRequest = { deleting = null }, properties = folderDialog, title = { Text("Delete this feedback?") },
            text = { Text("It will be gone for everyone who reads this channel.") },
            confirmButton = { TextButton({
                deleting = null
                perform("Couldn’t delete it. Please try again.") {
                    channels.delete(id, item.id)
                    items = items?.filterNot { it.id == item.id }
                }
            }) { Text("Delete", color = MaterialTheme.colorScheme.error) } },
            dismissButton = { TextButton({ deleting = null }) { Text("Cancel") } })
    }
    if (leaving) AlertDialog(onDismissRequest = { leaving = false }, properties = folderDialog,
        title = { Text("Remove ${row?.string("title").orEmpty()} from your chats?") },
        text = { Text("Other readers keep it.") },
        confirmButton = { TextButton({
            leaving = false
            perform("Couldn’t remove it. Please try again.") { channels.remove(id); back() }
        }) { Text("Remove", color = MaterialTheme.colorScheme.error) } },
        dismissButton = { TextButton({ leaving = false }) { Text("Cancel") } })
    Column(Modifier.fillMaxSize()) {
        Header(row?.string("title").orEmpty(), back = back) {
            TelegramButton(R.drawable.msg_delete, "Remove from chats") { leaving = true }
        }
        Box(Modifier.fillMaxWidth().weight(1f).background(chatBackdrop())) {
            ChatPattern()
            val shown = items
            if (loading && error == null) LinearProgressIndicator(Modifier.fillMaxWidth())
            else if (shown?.isEmpty() == true) Text("No feedback yet", Modifier.align(Alignment.Center),
                color = MaterialTheme.colorScheme.onSurfaceVariant)
            val list = rememberLazyListState()
            val away = followMessages(list, remember(shown) { shown.orEmpty().map { JSONObject().put("item_id", it.id) } }, 0)
            LazyColumn(Modifier.fillMaxSize(), state = list, reverseLayout = true, contentPadding = PaddingValues(10.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp, Alignment.Bottom)) {
                items(shown.orEmpty(), key = { it.id }) { item ->
                    ChannelBubble(item, { picture = File(item.image) }, { deleting = item }, answer)
                }
                if (more && !loading) item {
                    TextButton({ wanted = shown.orEmpty().size + 50 }) { Text("Show earlier feedback") }
                }
            }
            if (away) NewestMessages { scope.launch { list.animateScrollToItem(0) } }
        }
        error?.let { Text(it, Modifier.padding(12.dp), color = MaterialTheme.colorScheme.error) }
    }
}

@Composable
private fun ChannelBubble(item: ChannelItem, enlarge: () -> Unit, delete: () -> Unit, answer: (FeedbackContact) -> Unit) {
    val colors = MaterialTheme.colorScheme
    val size = LocalAppearance.current.textSize
    Surface(shape = bubbleShape(false), color = colors.surfaceVariant, contentColor = colors.onSurface) {
        Column(Modifier.widthIn(max = 310.dp)
            .combinedClickable(onClick = {}, onLongClick = delete, onLongClickLabel = "Delete")
            .padding(horizontal = 12.dp, vertical = 7.dp), verticalArrangement = Arrangement.spacedBy(5.dp)) {
            if (item.image.isNotBlank()) AsyncImage(File(item.image), "Screenshot", Modifier.heightIn(max = 320.dp)
                .clip(RoundedCornerShape(8.dp)).combinedClickable(onClick = enlarge, onLongClick = delete, onLongClickLabel = "Delete"))
            if (item.text.isNotBlank()) Text(item.text, fontSize = size.sp, lineHeight = (size + 5).sp)
            for (line in listOf(item.source, item.screen.ifBlank { null }?.let { "Screen: $it" }.orEmpty())) if (line.isNotBlank())
                Text(line, fontSize = 13.sp, color = colors.onSurfaceVariant)
            item.contact?.let { contact ->
                val name = contact.name.ifBlank { contact.id }
                TextButton({ answer(contact) }) { Text(if (contact.chat.isBlank()) "Add $name to answer" else "Message $name") }
            }
            Text(listOf(chatDay(item.at)?.let(::dayLabel).orEmpty(), clockLabel(item.at)).filter { it.isNotBlank() }
                .joinToString(" ").asLabel(), Modifier.align(Alignment.End), fontSize = 12.sp,
                color = LocalContentColor.current.copy(alpha = .82f))
        }
    }
}
