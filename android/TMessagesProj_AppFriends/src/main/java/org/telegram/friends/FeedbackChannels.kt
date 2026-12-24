package org.telegram.friends

import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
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
import app.shenzhen.friends.plugin.FriendsException
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.io.File

// Reading feedback, for those who hold a channel's key. Channels aren't chats: they are added to the chat list only
// where it is drawn, so that folders, Assistant and the phone's assistant never see them.

/** Where someone may answer: their Friends ID and the name they gave, and the chat with them if they are a friend. */
internal data class FeedbackContact(val id: String, val name: String, val chat: String)

/** Somebody in the channel marked an item as done, perhaps with a few words. */
internal class DoneMark(val text: String, val author: String, val at: Long, val sending: Boolean)

/** One item of a channel: feedback, or what somebody in the channel wrote. Drawn like any message. */
internal class ChannelItem(val id: String, val n: Long, val post: Boolean, val mine: Boolean, val state: String, val image: String,
                           val source: String, val screen: String, val contact: FeedbackContact?, val message: JSONObject,
                           val done: DoneMark? = null, val mark: Boolean = false) {
    val waiting get() = state == "sending" || state == "failed"

    companion object {
        fun decode(row: JSONObject): ChannelItem {
            val post = row.string("kind") == "post"
            val author = row.optJSONObject("author").takeIf { post }
            val mine = author?.optBoolean("mine") == true
            val state = row.string("state").takeIf { mine }.orEmpty()
            val image = row.string("image_path")
            val size = row.optJSONObject("image")
            val picture = image.isNotBlank() || size != null
            val at = row.optLong("received_at_ms").takeIf { it > 0 } ?: row.optLong("sent_at_ms")
            val message = JSONObject().put("item_id", row.getString("id")).put("kind", if (picture) "transfer" else "message")
                .put("direction", if (mine) "out" else "in")
                .put("sender", if (mine) "" else author?.let(::authorName).orEmpty())
                .put(if (picture) "caption" else "text", row.string("text"))
                .put("time_label", listOf(chatDay(at)?.let(::dayLabel).orEmpty(), clockLabel(at)).filter { it.isNotBlank() }.joinToString(" "))
                .put("status", JSONObject().put("label", when (state) {
                    "sending" -> "Sending…"
                    "failed" -> "Not sent"
                    "sent" -> "Sent"
                    else -> ""
                }))
            row.optJSONObject("quote")?.let { message.put("quote", JSONObject().put("text", it.string("text").ifBlank { "Photo" })
                .put("sender", it.string("name")).put("item_id", it.string("id"))) }
            val actions = JSONArray()
            if (state == "failed") actions.put(JSONObject().put("action", "retry_item").put("label", "Try again"))
            if (picture) {
                message.put("media", "photo").put("state", "delivered").put("thumbnail", JSONObject().put("path", image)
                    .put("width", size?.optInt("width") ?: 0).put("height", size?.optInt("height") ?: 0))
                if (image.isNotBlank()) actions.put(JSONObject().put("action", "open").put("label", "Open"))
            }
            message.put("actions", actions)
            return ChannelItem(row.getString("id"), row.optLong("n"), post, mine, state, image,
                if (post) "" else source(row), if (post) "" else row.string("screen"),
                row.optJSONObject("reply_to")?.let { FeedbackContact(it.string("friends_id"), it.string("name"), it.string("conversation_id")) }
                    ?.takeIf { !post && it.id.isNotBlank() }, message,
                row.optJSONObject("done")?.let { done ->
                    val by = done.optJSONObject("author")
                    DoneMark(done.string("text"), if (by?.optBoolean("mine") == true) "you" else by?.let(::authorName).orEmpty(),
                        done.optLong("timestamp_ms"), done.optBoolean("sending"))
                }, row.optBoolean("mark"))
        }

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

private const val notLoaded = "Couldn’t load this channel."

private fun authorName(author: JSONObject) = author.string("name").ifBlank { author.string("friends_id") }.ifBlank { "No name" }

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
                    latest != null -> {
                        val author = latest.optJSONObject("author")
                        val text = latest.string("text").ifBlank { if (author == null) "Screenshot" else "Photo" }
                        if (author == null) text else (if (author.optBoolean("mine")) "You" else authorName(author)) + ": " + text
                    }
                    channel.optBoolean("loading") -> "Loading…"
                    channel.optBoolean("can_post") -> "No messages yet"
                    else -> "No feedback yet"
                })
                .put("can_post", channel.optBoolean("can_post")).put("can_mark", channel.optBoolean("can_mark"))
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

    /** Newest first. [open]: only what isn't done. */
    suspend fun items(id: String, before: Long?, limit: Int, open: Boolean = false): Items {
        val answer = request("channel_items", JSONObject().put("channel_id", id).put("limit", limit).putOpt("before", before)
            .putOpt("open", true.takeIf { open }))
        return Items(answer.entries("items").map(ChannelItem::decode).asReversed(),
            answer.optBoolean("more"), answer.optBoolean("loading"))
    }

    /** One picture at most. Everybody in the channel sees it. */
    suspend fun post(id: String, message: Draft) {
        val photo = message.files.firstOrNull()
        val folder = if (photo == null) null else withContext(Dispatchers.IO) { FriendsHost.newOutgoingFolder() }
        try {
            // Leaves room for the text within the 2 MB of one item.
            val image = photo?.let { withContext(Dispatchers.IO) { photoWithin(it, File(folder, "photo.jpg"), 1_500_000) } }
            request("channel_post", JSONObject().put("channel_id", id).put("text", message.body.trim())
                .putOpt("image_path", image?.absolutePath).putOpt("quote_item", message.quoted))
        } finally {
            folder?.let { withContext(NonCancellable + Dispatchers.IO) { it.deleteRecursively() } }
        }
        // The library keeps its own copy.
        photo?.parentFile?.let { withContext(NonCancellable + Dispatchers.IO) { it.deleteRecursively() } }
        load()
    }

    suspend fun retry(id: String, item: String) { request("channel_retry", JSONObject().put("channel_id", id).put("item", item)) }
    suspend fun discard(id: String, item: String) { request("channel_discard", JSONObject().put("channel_id", id).put("item", item)); load() }

    /** For everybody in the channel. */
    suspend fun mark(id: String, item: String, done: Boolean, text: String = "") {
        request("channel_done", JSONObject().put("channel_id", id).put("item", item).put("done", done).putOpt("text", text.trim().ifEmpty { null }))
        load()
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
    var failed by remember { mutableStateOf<String?>(null) }
    AlertDialog(onDismissRequest = { if (!busy) close() }, title = { Text("Join $name?") },
        text = { Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Text("You can read and write there, like in a group.")
            failed?.let { Text(it, Modifier.semantics { liveRegion = LiveRegionMode.Polite },
                color = MaterialTheme.colorScheme.error) }
        } },
        confirmButton = { TextButton(enabled = ready && !busy, onClick = {
            busy = true
            failed = null
            scope.launch {
                try { open(channels.add(link)) }
                catch (cancel: CancellationException) { throw cancel }
                catch (e: Exception) {
                    failed = if ((e as? FriendsException)?.code == "invalid_field") "SZ Chat can’t use this code." else "Couldn’t join. Please try again."
                }
                finally { busy = false }
            }
        }) { Text("Join") } },
        dismissButton = { TextButton(close, enabled = !busy) { Text("Cancel") } })
}

@Composable
private fun LeaveChannel(title: String, close: () -> Unit, leave: () -> Unit) =
    AlertDialog(onDismissRequest = close, title = { Text("Remove $title from your chats?") },
        text = { Text("The others in the channel keep it.") },
        confirmButton = { TextButton(leave) { Text("Remove", color = MaterialTheme.colorScheme.error) } },
        dismissButton = { TextButton(close) { Text("Cancel") } })

/** The page behind a channel's picture in the list. */
@Composable
internal fun ChannelInfo(id: String, channels: ChannelStore, back: () -> Unit, message: () -> Unit) {
    val scope = rememberCoroutineScope()
    val row = channels.rows.firstOrNull { it.string("channel_id") == id }
    val title = remember(id) { row?.string("title").orEmpty() }
    var leaving by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    var failed by remember { mutableStateOf(false) }
    LaunchedEffect(row == null) { if (row == null) back() }
    Column(Modifier.fillMaxSize()) {
        Header("Channel info", back = back)
        Column(Modifier.fillMaxWidth().padding(horizontal = 24.dp, vertical = 28.dp), Arrangement.spacedBy(8.dp), Alignment.CenterHorizontally) {
            ChannelAvatar(132.dp)
            Text(title, fontSize = 26.sp, lineHeight = 32.sp, fontWeight = androidx.compose.ui.text.font.FontWeight.SemiBold,
                textAlign = androidx.compose.ui.text.style.TextAlign.Center)
            TextButton(message) { Text(if (row?.optBoolean("can_post") == true) "Message" else "Read") }
            if (failed) Text("Couldn’t remove it. Please try again.", Modifier.semantics { liveRegion = LiveRegionMode.Polite },
                color = MaterialTheme.colorScheme.error)
        }
        Column(Modifier.padding(horizontal = 16.dp)) { ContactSection {
            ContactRow("Remove from chats", tint = MaterialTheme.colorScheme.error, enabled = !busy) { leaving = true }
        } }
    }
    if (leaving) LeaveChannel(title, { leaving = false }) {
        leaving = false
        busy = true
        failed = false
        scope.launch {
            try { channels.remove(id) }
            catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { failed = true }
            finally { busy = false }
        }
    }
}

@Composable
internal fun ChannelScreen(id: String, channels: ChannelStore, revision: Any?, draft: MutableState<Draft>,
                           back: () -> Unit, answer: (FeedbackContact) -> Unit) {
    val scope = rememberCoroutineScope()
    val row = channels.rows.firstOrNull { it.string("channel_id") == id }
    val marks = row?.optBoolean("can_mark") == true
    var openOnly by remember(id) { mutableStateOf(false) }
    var items by remember(id, openOnly) { mutableStateOf<List<ChannelItem>?>(null) }
    var wanted by remember(id, openOnly) { mutableIntStateOf(50) }
    var more by remember(id, openOnly) { mutableStateOf(false) }
    var loading by remember(id, openOnly) { mutableStateOf(true) }
    var marking by remember(id) { mutableStateOf<ChannelItem?>(null) }
    var read by remember(id) { mutableLongStateOf(0) }
    var busy by remember(id) { mutableStateOf(false) }
    var error by remember(id) { mutableStateOf<String?>(null) }
    var picture by remember(id) { mutableStateOf<File?>(null) }
    var deleting by remember(id) { mutableStateOf<ChannelItem?>(null) }
    var leaving by remember(id) { mutableStateOf(false) }
    var sent by remember(id) { mutableIntStateOf(0) }
    var changed by remember(id) { mutableIntStateOf(0) }
    val writes = row?.optBoolean("can_post") == true
    val composer = remember { JSONObject().put("placeholder", "Message").put("enabled", true).put("max_characters", 8000).put("send_label", "Send") }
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
    LaunchedEffect(id, openOnly, revision, changed, wanted, owner) { owner.repeatOnLifecycle(Lifecycle.State.RESUMED) {
        try {
            val all = mutableListOf<ChannelItem>()
            do {
                val page = channels.items(id, all.lastOrNull { it.n > 0 }?.n, minOf(100, wanted - all.size), openOnly)
                all += page.items.filter { item -> all.none { it.id == item.id } }
                more = page.more
                loading = page.loading
            } while (page.more && page.items.any { it.n > 0 } && all.size < wanted)
            items = all
            if (error == notLoaded) error = null
            // What is only listed as open hasn't all been seen.
            if (!openOnly) all.maxOfOrNull { it.n }?.takeIf { it > read }?.let {
                channels.read(id, it)
                read = it
            }
        } catch (cancel: CancellationException) { throw cancel }
        catch (_: Exception) { error = notLoaded }
    } }
    // Removed here, or on another account.
    LaunchedEffect(row == null) { if (row == null) back() }
    picture?.let { PrivateImageViewer(it) { picture = null } }
    deleting?.let { item ->
        AlertDialog(onDismissRequest = { deleting = null }, title = { Text(if (item.post) "Delete this message?" else "Delete this feedback?") },
            text = { Text(if (item.waiting) "It hasn’t been sent." else "It will be gone for everyone in this channel.") },
            confirmButton = { TextButton({
                deleting = null
                perform("Couldn’t delete it. Please try again.") {
                    if (item.waiting) try { channels.discard(id, item.id) }
                    catch (gone: FriendsException) {
                        if (gone.code != "not_found") throw gone
                        changed++
                        error = "This message was sent in the meantime. You can still delete it for everyone."
                        return@perform
                    } else channels.delete(id, item.id)
                    items = items?.filterNot { it.id == item.id }
                }
            }) { Text("Delete", color = MaterialTheme.colorScheme.error) } },
            dismissButton = { TextButton({ deleting = null }) { Text("Cancel") } })
    }
    marking?.let { item ->
        MarkDone(item.done?.text.orEmpty(), { marking = null }) { text ->
            marking = null
            perform("Couldn’t mark it. Please try again.") { channels.mark(id, item.id, true, text); changed++ }
        }
    }
    if (leaving) LeaveChannel(row?.string("title").orEmpty(), { leaving = false }) {
        leaving = false
        perform("Couldn’t remove it. Please try again.") { channels.remove(id); draft.value = Draft(); back() }
    }
    Column(Modifier.fillMaxSize()) {
        Header(row?.string("title").orEmpty(), back = back) {
            if (marks) FilterChip(openOnly, { openOnly = !openOnly }, { Text("Open") }, Modifier.padding(horizontal = 4.dp))
            TelegramButton(R.drawable.msg_delete, "Remove from chats") { leaving = true }
        }
        Box(Modifier.fillMaxWidth().weight(1f).background(chatBackdrop())) {
            ChatPattern()
            val shown = items
            if (loading && error == null) LinearProgressIndicator(Modifier.fillMaxWidth())
            else if (shown?.isEmpty() == true) Text(if (openOnly) "Everything is done" else if (writes) "No messages yet" else "No feedback yet", Modifier.align(Alignment.Center),
                color = MaterialTheme.colorScheme.onSurfaceVariant)
            val list = rememberLazyListState()
            val away = followMessages(list, remember(shown) { shown.orEmpty().map { it.message } }, sent)
            LazyColumn(Modifier.fillMaxSize(), state = list, reverseLayout = true, contentPadding = PaddingValues(10.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp, Alignment.Bottom)) {
                items(shown.orEmpty(), key = { it.id }) { item ->
                    MessageBubble(item.message, {}, false, writes && !item.waiting,
                        onReply = { draft.value = draft.value.replyingTo(it, item.id) }, onForward = {},
                        onAction = { action ->
                            if (action.string("action") == "retry_item") perform("Couldn’t send it. Please try again.") { channels.retry(id, item.id) }
                            else picture = File(item.image)
                        },
                        onQuote = { quoted ->
                            val place = shown.orEmpty().indexOfFirst { it.id == quoted }
                            if (place >= 0) scope.launch { list.animateScrollToItem(place) }
                        },
                        onDelete = { deleting = item },
                        extra = when {
                            !marks || item.mark || item.waiting || item.n <= 0 -> emptyList()
                            item.done == null -> listOf(MenuChoice("Mark as done", R.drawable.input_done) { marking = item })
                            else -> listOf(MenuChoice("Mark as open", R.drawable.chats_undo) {
                                perform("Couldn’t mark it. Please try again.") { channels.mark(id, item.id, false); changed++ }
                            })
                        },
                        footer = if (item.post && item.done == null) null else ({
                            if (!item.post) FeedbackOrigin(item, answer)
                            item.done?.let { DoneLine(it) }
                        }))
                }
                if (more && !loading) item {
                    TextButton({ wanted = shown.orEmpty().size + 50 }) { Text("Show earlier messages") }
                }
            }
            if (away) NewestMessages { scope.launch { list.animateScrollToItem(0) } }
        }
        error?.let { Text(it, Modifier.padding(12.dp), color = MaterialTheme.colorScheme.error) }
        if (writes) {
            // Who sent feedback isn't in the channel.
            items?.firstOrNull { !it.post && it.id == draft.value.quoted }?.let { item ->
                Text("Only people in this channel see your answer, not the person who sent the feedback.",
                    Modifier.padding(start = 16.dp, top = 10.dp, end = 16.dp), color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 14.sp)
                item.contact?.let { Box(Modifier.padding(start = 4.dp)) { AnswerInChat(it, answer) } }
            }
            Composer("channel:$id", draft, composer, { sent++ }, features = setOf("photo"), most = 1,
                deliver = { channels.post(id, it) }) { error = it }
        }
    }
}

@Composable
private fun MarkDone(before: String, close: () -> Unit, mark: (String) -> Unit) {
    var text by remember { mutableStateOf(before) }
    AlertDialog(onDismissRequest = close, title = { Text("Mark as done") },
        text = {
            OutlinedTextField(text, { text = it.replace('\n', ' ').takeCodePoints(200) }, Modifier.fillMaxWidth(),
                label = { Text("Note (optional)") }, placeholder = { Text("In Android 41") }, singleLine = true)
        },
        dismissButton = { TextButton(close) { Text("Cancel") } },
        confirmButton = { TextButton({ mark(text) }) { Text("Mark as done") } })
}

/** That it is done, with the words of whoever marked it. A tap shows who, and when. */
@Composable
private fun DoneLine(done: DoneMark) {
    var who by remember(done.at) { mutableStateOf(false) }
    Column(Modifier.clickable(onClickLabel = "Show who marked it") { who = !who }.padding(vertical = 5.dp)) {
        if (done.text.isBlank()) Text("✅ Done", fontSize = 15.sp, fontWeight = androidx.compose.ui.text.font.FontWeight.Medium)
        else Text("✅ ${done.text}", fontSize = 15.sp, fontWeight = androidx.compose.ui.text.font.FontWeight.Medium)
        if (done.sending) Text("Sending…", fontSize = 13.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
        else if (who) Text("Marked by ${done.author.ifBlank { "someone" }}, " +
            listOf(chatDay(done.at)?.let(::dayLabel).orEmpty(), clockLabel(done.at)).filter { it.isNotBlank() }.joinToString(" "),
            fontSize = 13.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

/** Where feedback came from, and how to answer it where the person allows that. */
@Composable
private fun FeedbackOrigin(item: ChannelItem, answer: (FeedbackContact) -> Unit) {
    for (line in listOf(item.source, item.screen.ifBlank { null }?.let { "Screen: $it" }.orEmpty())) if (line.isNotBlank())
        Text(line, Modifier.padding(top = 4.dp), fontSize = 13.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
    item.contact?.let { AnswerInChat(it, answer) }
}

@Composable
private fun AnswerInChat(contact: FeedbackContact, answer: (FeedbackContact) -> Unit) {
    val name = contact.name.ifBlank { contact.id }
    TextButton({ answer(contact) }) { Text(if (contact.chat.isBlank()) "Add $name to answer" else "Message $name") }
}
