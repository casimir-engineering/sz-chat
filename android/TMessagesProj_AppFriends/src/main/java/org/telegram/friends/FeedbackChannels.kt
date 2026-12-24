package org.telegram.friends

import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import app.shenzhen.friends.plugin.FriendsException
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.io.File

// Feedback channels, for those who hold a channel's key. To the library a channel is a chat like any other. Here is
// what only channels have: joining and leaving, where feedback came from, and what is done.

internal fun isChannelRef(ref: String) = ref.startsWith("channel:")

/** Chats that aren't between friends: those of linked apps, and channels. */
internal fun isLinkedRef(ref: String) = isAppRef(ref) || isChannelRef(ref)

/** The longest message in a channel. */
internal const val CHANNEL_CHARACTERS = 8000

/** Where someone may answer: their Friends ID and the name they gave, and the chat with them if they are a friend. */
internal class FeedbackContact(val id: String, val name: String, val chat: String)

private fun contact(item: JSONObject) = item.optJSONObject("feedback")?.optJSONObject("contact")
    ?.let { FeedbackContact(it.string("friends_id"), it.string("name"), it.string("conversation_id")) }?.takeIf { it.id.isNotBlank() }

internal class ChannelStore {
    private suspend fun request(kind: String, args: JSONObject = JSONObject()): JSONObject =
        try { FriendsHost.call(kind, args) } catch (late: TimeoutCancellationException) { throw IllegalStateException(late) }

    /** The chat of the channel, to open it. */
    suspend fun add(link: String): String? =
        request("channel_add", JSONObject().put("link", link)).string("id").ifBlank { null }?.let { "channel:$it" }

    suspend fun remove(chat: String) { request("channel_remove", JSONObject().put("channel_id", chat.removePrefix("channel:"))) }

    /** For everybody in the channel. */
    suspend fun mark(chat: String, item: String, done: Boolean, text: String = "") {
        request("channel_done", JSONObject().put("channel_id", chat.removePrefix("channel:")).put("item", item).put("done", done)
            .putOpt("text", text.trim().ifEmpty { null }))
    }

    /** New messages arrive at once while this runs. */
    suspend fun watch() {
        try {
            request("channels_watch", JSONObject().put("on", true))
            awaitCancellation()
        } finally {
            withContext(NonCancellable) { runCatching { request("channels_watch", JSONObject().put("on", false)) } }
        }
    }
}

/** Runs [send] with [photos] as small as a channel takes them. The library has read them once [send] returns. */
internal suspend fun withChannelPhotos(photos: List<File>, send: suspend (List<File>) -> Unit) {
    if (photos.isEmpty()) return send(photos)
    val folder = withContext(Dispatchers.IO) { FriendsHost.newOutgoingFolder() }
    try {
        // Leaves room for the text within the 2 MB of one message.
        send(withContext(Dispatchers.IO) {
            photos.mapIndexed { index, photo -> photoWithin(photo, File(folder, "photo-${index + 1}.jpg"), 1_500_000) }
        })
    } finally {
        withContext(NonCancellable + Dispatchers.IO) { folder.deleteRecursively() }
    }
}

@Composable
internal fun FollowFeedback(channels: ChannelStore, on: Boolean) {
    val owner = LocalLifecycleOwner.current
    LaunchedEffect(on) { Feedback.available = on }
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
        Icon(painterResource(R.drawable.feedback), "Channel", Modifier.size(size * .54f), tint = MaterialTheme.colorScheme.onPrimary)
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
internal fun LeaveChannel(title: String, close: () -> Unit, leave: () -> Unit) =
    AlertDialog(onDismissRequest = close, title = { Text("Remove $title from your chats?") },
        text = { Text("The others in the channel keep it.") },
        confirmButton = { TextButton(leave) { Text("Remove", color = MaterialTheme.colorScheme.error) } },
        dismissButton = { TextButton(close) { Text("Cancel") } })

/** What a channel's chat has besides: a view of what is still open, and marking things done. */
internal class ChannelChat(private val id: String, private val scope: CoroutineScope, private val failed: (String?) -> Unit) {
    var openOnly by mutableStateOf(false)
    private var marking by mutableStateOf<JSONObject?>(null)
    private val store = ChannelStore()

    private fun mark(item: JSONObject, done: Boolean, text: String = "") {
        failed(null)
        scope.launch {
            try { store.mark(id, item.string("item_id"), done, text) }
            catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { failed("Couldn’t mark it. Please try again.") }
        }
    }

    fun choices(item: JSONObject): List<MenuChoice> = when {
        item.optBoolean("mark") || item.string("kind") !in setOf("message", "transfer") || !canDeleteHere(item) ||
            item.entries("actions").any { it.string("action") == "retry_item" } -> emptyList()
        item.optJSONObject("done") == null -> listOf(MenuChoice("Mark as done", R.drawable.input_done) { marking = item })
        else -> listOf(MenuChoice("Mark as open", R.drawable.chats_undo) { mark(item, false) })
    }

    fun footer(item: JSONObject, answer: (FeedbackContact) -> Unit): (@Composable ColumnScope.() -> Unit)? {
        val done = item.optJSONObject("done")
        val from = item.optJSONObject("feedback")
        return if (done == null && from == null) null else ({
            from?.let { FeedbackOrigin(it, contact(item), answer) }
            done?.let { DoneLine(it) }
        })
    }

    @Composable
    fun Dialogs() {
        marking?.let { item ->
            MarkDone({ marking = null }) { text -> marking = null; mark(item, true, text) }
        }
    }

    /** What an empty screen says. */
    @Composable
    fun BoxScope.EmptyState(view: JSONObject) {
        if (view.optJSONObject("channel")?.optBoolean("loading") == true) LinearProgressIndicator(Modifier.fillMaxWidth())
        else if (view.entries("items").isEmpty()) Text(if (openOnly) "Everything is done" else "No messages yet",
            Modifier.align(Alignment.Center), color = MaterialTheme.colorScheme.onSurfaceVariant)
    }

    /** Over the text field while somebody answers feedback: who sent it isn't in the channel. */
    @Composable
    fun AnswerNote(quoted: JSONObject?, answer: (FeedbackContact) -> Unit) {
        if (quoted?.optJSONObject("feedback") == null) return
        Text("Only people in this channel see your answer, not the person who sent the feedback.",
            Modifier.padding(start = 16.dp, top = 10.dp, end = 16.dp), color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 14.sp)
        contact(quoted)?.let { Box(Modifier.padding(start = 4.dp)) { AnswerInChat(it, answer) } }
    }
}

/** Null for any other chat. */
@Composable
internal fun rememberChannel(id: String, failed: (String?) -> Unit): ChannelChat? {
    val scope = rememberCoroutineScope()
    return remember(id) { if (isChannelRef(id)) ChannelChat(id, scope, failed) else null }
}

@Composable
private fun MarkDone(close: () -> Unit, mark: (String) -> Unit) {
    var text by remember { mutableStateOf("") }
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
private fun DoneLine(done: JSONObject) {
    val at = done.optLong("timestamp_ms")
    val text = done.string("text")
    var who by remember(at) { mutableStateOf(false) }
    Column(Modifier.clickable(onClickLabel = "Show who marked it") { who = !who }.padding(vertical = 5.dp)) {
        Text("✅ ${text.ifBlank { "Done" }}", fontSize = 15.sp, fontWeight = FontWeight.Medium)
        if (done.optBoolean("sending")) Text("Sending…", fontSize = 13.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
        else if (who) {
            val author = done.optJSONObject("author")
            val name = if (author?.optBoolean("mine") == true) "you" else author?.string("name").orEmpty()
                .ifBlank { author?.string("friends_id").orEmpty() }.ifBlank { "someone" }
            Text("Marked by $name, " + listOf(chatDay(at)?.let(::dayLabel).orEmpty(), clockLabel(at)).filter { it.isNotBlank() }.joinToString(" "),
                fontSize = 13.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

/** "SZ Chat 0.5 (55) · Android 16 · Google Pixel 9". */
private fun source(from: JSONObject): String {
    val app = from.optJSONObject("app") ?: JSONObject()
    val build = app.string("build")
    val version = app.string("version") + if (build.isBlank()) "" else " ($build)"
    return listOf("SZ Chat $version".trim(), from.string("system").ifBlank { app.string("platform") }, from.string("device"))
        .filter { it.isNotBlank() }.joinToString(" · ")
}

/** Where feedback came from, and how to answer it where the person allows that. */
@Composable
private fun FeedbackOrigin(from: JSONObject, contact: FeedbackContact?, answer: (FeedbackContact) -> Unit) {
    for (line in listOf(source(from), from.string("screen").ifBlank { null }?.let { "Screen: $it" }.orEmpty())) if (line.isNotBlank())
        Text(line, Modifier.padding(top = 4.dp), fontSize = 13.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
    contact?.let { AnswerInChat(it, answer) }
}

@Composable
private fun AnswerInChat(contact: FeedbackContact, answer: (FeedbackContact) -> Unit) {
    val name = contact.name.ifBlank { contact.id }
    TextButton({ answer(contact) }) { Text(if (contact.chat.isBlank()) "Add $name to answer" else "Message $name") }
}
