package org.telegram.friends

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.shenzhen.friends.plugin.FriendsException
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import org.json.JSONObject
import java.text.DateFormat
import java.util.Date

@Composable
internal fun PluginFolderScreen(app: PluginApp, store: PluginStore, back: () -> Unit,
                                openThread: (String) -> Unit) {
    var query by remember(app.id) { mutableStateOf("") }
    var rows by remember(app.id) { mutableStateOf<List<PluginThread>>(emptyList()) }
    var more by remember(app.id) { mutableStateOf(false) }
    var loading by remember(app.id) { mutableStateOf(false) }
    var error by remember(app.id) { mutableStateOf<String?>(null) }
    var generation by remember(app.id) { mutableIntStateOf(0) }
    var shown by remember(app.id) { mutableStateOf("") }
    val scope = rememberCoroutineScope()
    fun load(reset: Boolean) {
        val request = ++generation
        scope.launch {
            loading = true
            error = null
            try {
                val search = query.trim()
                // A refresh reloads as many conversations as "Show more" had opened.
                val wanted = if (reset && search == shown) rows.size else 0
                var next = if (reset) emptyList() else rows
                var remaining: Boolean
                do {
                    val result = store.threads(app.id, search, next.size)
                    if (request != generation) return@launch
                    val page = (result.optJSONArray("threads") ?: org.json.JSONArray()).let { array ->
                        List(array.length()) { PluginThread.decode(array.getJSONObject(it)) }
                    }
                    val before = next.size
                    next = (next + page).distinctBy { it.id }
                    remaining = result.optBoolean("more")
                } while (remaining && next.size > before && next.size < wanted)
                rows = next
                more = remaining
                shown = search
            } catch (cancel: CancellationException) { throw cancel }
            catch (e: Exception) { if (request == generation) error = e.message ?: "Couldn’t load app conversations." }
            finally { if (request == generation) loading = false }
        }
    }
    LaunchedEffect(app.id, query, store.revision) { load(true) }
    Column(Modifier.fillMaxSize()) {
        Header(app.name, app.source, back = back)
        OutlinedTextField(query, { query = it.take(160) }, Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 8.dp),
            shape = CircleShape, singleLine = true,
            placeholder = { Text("Search conversations and messages") })
        error?.let { Text(it, Modifier.padding(horizontal = 16.dp, vertical = 6.dp), color = MaterialTheme.colorScheme.error) }
        if (rows.isEmpty() && !loading && error == null) {
            Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                Text(if (query.isBlank()) "No conversations yet" else "No matching conversations",
                    color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        } else LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 12.dp)) {
            items(rows, key = { it.id }) { row -> PluginThreadRow(row) { openThread(row.id) } }
            if (more) item {
                TextButton(onClick = { load(false) }, enabled = !loading, modifier = Modifier.fillMaxWidth()) {
                    Text(if (loading) "Loading…" else "Show more")
                }
            }
            if (loading && rows.isEmpty()) item { LinearProgressIndicator(Modifier.fillMaxWidth().padding(20.dp)) }
        }
    }
}

@Composable
private fun PluginThreadRow(row: PluginThread, open: () -> Unit) {
    Row(Modifier.fillMaxWidth().clickable(onClick = open).padding(horizontal = 16.dp, vertical = 11.dp),
        verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.size(48.dp).clip(CircleShape).background(MaterialTheme.colorScheme.primaryContainer),
            contentAlignment = Alignment.Center) {
            Text(row.title.trim().take(1).ifBlank { "•" }.uppercase(), color = MaterialTheme.colorScheme.onPrimaryContainer,
                fontWeight = FontWeight.SemiBold)
        }
        Column(Modifier.weight(1f).padding(start = 12.dp, end = 8.dp), verticalArrangement = Arrangement.spacedBy(3.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(row.title.ifBlank { row.sender.ifBlank { "Conversation" } }, Modifier.weight(1f),
                    fontSize = 16.sp, fontWeight = if (row.unread > 0) FontWeight.Bold else FontWeight.Medium,
                    maxLines = 1, overflow = TextOverflow.Ellipsis)
                Text(shortDate(row.timestamp), fontSize = 12.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            Text(row.text.ifBlank { row.sender }, maxLines = 2, overflow = TextOverflow.Ellipsis,
                fontSize = 14.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        if (row.unread > 0) {
            Box(Modifier.defaultMinSize(minWidth = 22.dp, minHeight = 22.dp).clip(CircleShape)
                .background(MaterialTheme.colorScheme.primary).padding(horizontal = 6.dp), contentAlignment = Alignment.Center) {
                Text(if (row.unread > 99) "99+" else row.unread.toString(), color = MaterialTheme.colorScheme.onPrimary,
                    fontSize = 11.sp, fontWeight = FontWeight.Bold)
            }
        }
    }
    HorizontalDivider(Modifier.padding(start = 76.dp), thickness = 0.5.dp)
}

@Composable
internal fun PluginConversationScreen(app: PluginApp, threadId: String, store: PluginStore, back: () -> Unit) {
    var history by remember(app.id, threadId) { mutableStateOf<PluginHistory?>(null) }
    var loading by remember(app.id, threadId) { mutableStateOf(true) }
    var error by remember(app.id, threadId) { mutableStateOf<String?>(null) }
    // About the reply being written. A refresh must not clear it.
    var notice by remember(app.id, threadId) { mutableStateOf<String?>(null) }
    var search by remember(app.id, threadId) { mutableStateOf(false) }
    var query by remember(app.id, threadId) { mutableStateOf("") }
    var shown by remember(app.id, threadId) { mutableStateOf("") }
    var draft by remember(app.id, threadId, store) { mutableStateOf(store.draft(app.id, threadId)) }
    var sending by remember(app.id, threadId) { mutableStateOf(false) }
    var generation by remember(app.id, threadId) { mutableIntStateOf(0) }
    var readThrough by remember(app.id, threadId) { mutableLongStateOf(0L) }
    val scope = rememberCoroutineScope()
    LaunchedEffect(app.id, threadId, draft) { store.saveDraft(app.id, threadId, draft) }
    fun reload(markRead: Boolean = false) {
        val request = ++generation
        scope.launch {
            loading = true
            error = null
            try {
                val search = query.trim()
                val current = store.history(app.id, threadId, query = search)
                if (request != generation) return@launch
                history = history?.takeIf { search == shown }?.refreshed(current) ?: current
                shown = search
                if (markRead && query.isBlank()) current.messages.lastOrNull()?.seq?.let { seq ->
                    if (seq > readThrough) {
                        readThrough = seq
                        store.read(app.id, threadId, seq)
                    }
                }
            } catch (cancel: CancellationException) { throw cancel }
            catch (e: Exception) { if (request == generation) error = e.message ?: "Couldn’t load this conversation." }
            finally { if (request == generation) loading = false }
        }
    }
    LaunchedEffect(app.id, threadId, query, store.revision) { reload(markRead = query.isBlank()) }
    val title = history?.title?.ifBlank { threadId } ?: threadId
    Column(Modifier.fillMaxSize()) {
        Header(title, app.name, back = back) {
            TelegramButton(android.R.drawable.ic_menu_search, if (search) "Close search" else "Search messages") {
                search = !search
                query = ""
            }
        }
        if (search) OutlinedTextField(query, { query = it.takeCodePoints(160) },
            Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 6.dp), singleLine = true,
            placeholder = { Text("Search in this conversation") })
        Box(Modifier.fillMaxSize().weight(1f).background(chatBackdrop())) {
            val messages = history?.messages.orEmpty()
            if (messages.isEmpty() && loading) CircularProgressIndicator(Modifier.align(Alignment.Center))
            else LazyColumn(Modifier.fillMaxSize(), reverseLayout = true,
                contentPadding = PaddingValues(horizontal = 10.dp, vertical = 12.dp),
                verticalArrangement = Arrangement.spacedBy(5.dp, Alignment.Bottom)) {
                items(messages.asReversed(), key = { it.seq }) { message ->
                    PluginMessageBubble(message)
                }
                if (history?.more == true) item {
                    TextButton(enabled = !loading, onClick = {
                        val before = messages.firstOrNull()?.seq ?: 0L
                        val queryAtRequest = shown
                        scope.launch {
                            try {
                                val previous = store.history(app.id, threadId, before, queryAtRequest)
                                // A refresh may have added newer messages meanwhile. Extend what is shown now.
                                val now = history
                                if (now != null && queryAtRequest == shown && now.messages.firstOrNull()?.seq == before) {
                                    history = now.copy(messages = previous.messages + now.messages, more = previous.more)
                                }
                            } catch (cancel: CancellationException) { throw cancel }
                            catch (e: Exception) {
                                if (queryAtRequest == shown) error = e.message ?: "Couldn’t load earlier messages."
                            }
                        }
                    }) { Text("Show earlier messages") }
                }
            }
            (notice ?: error)?.let { Text(it, Modifier.align(Alignment.BottomCenter).padding(12.dp), color = MaterialTheme.colorScheme.error) }
        }
        val canReply = !search && query.isBlank() && history?.canReply == true && history?.eventId?.isNotBlank() == true
        Row(Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 6.dp), verticalAlignment = Alignment.Bottom) {
            OutlinedTextField(draft, { draft = it.takeCodePoints(3000); notice = null }, Modifier.weight(1f), enabled = canReply,
                placeholder = { Text(if (canReply) "Message" else "Replies aren’t available") }, maxLines = 5,
                shape = RoundedCornerShape(24.dp))
            Spacer(Modifier.width(6.dp))
            TelegramButton(android.R.drawable.ic_menu_send, if (sending) "Sending" else "Send",
                enabled = canReply && draft.isNotBlank() && !sending) {
                val body = draft.trim()
                val target = history?.eventId.orEmpty()
                if (body.isNotEmpty() && target.isNotEmpty() && !sending) {
                    sending = true
                    notice = null
                    scope.launch {
                        try {
                            val status = store.reply(app.id, threadId, target, body)
                            if (status != "queued") throw IllegalStateException()
                            if (draft.trim() == body) draft = ""
                            reload(markRead = false)
                        } catch (cancel: CancellationException) { throw cancel }
                        catch (e: Exception) {
                            val stale = (e as? FriendsException)?.code == "conflict" ||
                                e.message.orEmpty().contains("conflict", true) || e.message.orEmpty().contains("stale", true)
                            if (stale) {
                                notice = "The latest message changed. Review it before sending again."
                                reload()
                            } else notice = e.message ?: "Couldn’t send the reply. Please try again."
                        } finally { sending = false }
                    }
                }
            }
        }
    }
}

@Composable
private fun PluginMessageBubble(message: PluginMessage) {
    Row(Modifier.fillMaxWidth(), horizontalArrangement = if (message.outgoing) Arrangement.End else Arrangement.Start) {
        Column(Modifier.widthIn(max = 340.dp).clip(RoundedCornerShape(18.dp))
            .background(if (message.outgoing) MaterialTheme.colorScheme.primaryContainer else MaterialTheme.colorScheme.surfaceContainerHigh)
            .padding(horizontal = 12.dp, vertical = 8.dp)) {
            if (!message.outgoing && message.sender.isNotBlank()) Text(message.sender, fontSize = 12.sp,
                color = MaterialTheme.colorScheme.primary, fontWeight = FontWeight.SemiBold)
            Text(message.text, fontSize = 16.sp, color = MaterialTheme.colorScheme.onSurface)
            Row(Modifier.align(Alignment.End), horizontalArrangement = Arrangement.spacedBy(5.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(shortDate(message.timestamp), fontSize = 11.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
                if (message.outgoing && message.status.isNotBlank()) Text(statusLabel(message.status), fontSize = 11.sp,
                    color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
    }
}

private fun statusLabel(status: String): String = when (status) {
    "queued" -> "Queued"
    "submitted" -> "Submitted"
    "failed" -> "Failed"
    "expired" -> "Expired"
    "sent" -> "Sent"
    else -> "Received"
}

private fun shortDate(timestamp: Long): String = if (timestamp <= 0) "" else DateFormat.getDateTimeInstance(
    DateFormat.SHORT, DateFormat.SHORT).format(Date(timestamp))
