package org.telegram.friends

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.ClipOp
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.PopupProperties
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import org.json.JSONObject


/** Without [run] it only says something. */
internal class MenuChoice(val title: String, val icon: Int, val run: (() -> Unit)?)

@Composable
internal fun ActionMenu(
    expanded: Boolean,
    close: () -> Unit,
    item: JSONObject,
    reply: (() -> Unit)?,
    forward: (() -> Unit)?,
    action: (JSONObject) -> Unit,
    more: () -> Unit,
    info: (() -> Unit)?,
    react: ((String) -> Unit)? = null,
    delete: (() -> Unit)? = null,
    select: (() -> Unit)? = null,
    extra: List<MenuChoice> = emptyList(),
    // What can be put on the message. Null: any emoji.
    reactions: List<String>? = null,
) {
    var part by remember { mutableStateOf<String?>(null) }
    part?.let { CopyPart(it) { part = null } }
    var picking by remember { mutableStateOf(false) }
    if (picking && react != null) ReactionPicker(reactions, { picking = false }, react)
    if (!expanded) return
    val context = LocalContext.current
    val words = copyText(item)
    DropdownMenu(
        expanded = true,
        onDismissRequest = close,
        properties = PopupProperties(focusable = true),
    ) {
        if (react != null) QuickReactions(item, reactions, { close(); picking = true }) { close(); react(it) }
        // What the sign under the message stands for.
        signMeaning(item)?.let { Text(it.asKnownLabel(), Modifier.padding(horizontal = Sizes.menuSide, vertical = 6.dp), style = Texts.rowDetail, color = Tones.textGray.now) }
        if (reply != null) MenuEntry("Reply", R.drawable.msg_reply_small) { close(); reply() }
        if (forward != null) MenuEntry("Forward", R.drawable.msg_forward) { close(); forward() }
        if (words.isNotBlank()) MenuEntry("Copy", null) { close(); copyPrivateText(context, "Message", plainWords(words)) }
        if (words.trim().any(Char::isWhitespace) || words.length > 12) MenuEntry("Copy part", null) { close(); part = wordsToCopy(item.string("item_id"), words) }
        val address = sharedCard(item)?.let(::cardAddress).orEmpty()
        if (address.isNotEmpty()) MenuEntry("Copy link", R.drawable.msg_link) { close(); copyPrivateText(context, "Link", address) }
        for (choice in extra) MenuEntry(choice.title, choice.icon, enabled = choice.run != null) { close(); choice.run?.invoke() }
        if (select != null) MenuEntry("Select", R.drawable.msg_select) { close(); select() }
        if (info != null) MenuEntry("Info", R.drawable.msg_info) { close(); info() }
        for (entry in supportedActions(item).filterNot { it.string("action") in setOf("open", "open_file") && extra.any { own -> own.title == "Open" } }
            .sortedBy { it.string("action") == "recall_message" }) {
            val method = entry.string("action")
            val icon = when (method) {
                "retry_item" -> R.drawable.msg_retry
                "cancel_message", "cancel_transfer", "decline_offer" -> R.drawable.msg_cancel
                "recall_message" -> R.drawable.msg_delete
                "edit_message" -> R.drawable.msg_edit
                "open", "open_file" -> R.drawable.msg_view_file
                else -> R.drawable.msg_download
            }
            MenuEntry(actionLabel(method, entry.string("label")), icon, destructive = icon == R.drawable.msg_cancel || method == "recall_message") {
                close()
                action(entry)
            }
        }
        if (transferOptions(item).isNotEmpty()) {
            MenuEntry("More options", R.drawable.ic_ab_other) { close(); more() }
        }
        if (delete != null) MenuEntry(if (supportedActions(item).any { it.string("action") == "recall_message" }) "Delete for me" else "Delete", R.drawable.msg_delete, destructive = true) { close(); delete() }
    }
}

@Composable
private fun MenuEntry(title: String, icon: Int?, destructive: Boolean = false, enabled: Boolean = true, run: () -> Unit) {
    val color = if (!enabled) MaterialTheme.colorScheme.onSurfaceVariant else if (destructive) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurface
    DropdownMenuItem(
        text = { Text(title, color = color) },
        leadingIcon = {
            if (icon != null) Icon(painterResource(icon), null, Modifier.size(23.dp), tint = color)
            else CopyIcon(color)
        },
        onClick = run,
        enabled = enabled,
    )
}

@Composable
private fun CopyIcon(color: Color) = androidx.compose.foundation.Canvas(Modifier.size(23.dp)) {
    val line = Stroke(1.6.dp.toPx(), join = StrokeJoin.Round)
    val sheet = Size(size.width * .46f, size.height * .54f)
    val corner = CornerRadius(2.dp.toPx())
    val back = Offset(size.width * .16f, size.height * .12f)
    val front = Offset(size.width * .38f, size.height * .34f)
    clipRect(front.x - line.width, front.y - line.width, size.width, size.height, ClipOp.Difference) {
        drawRoundRect(color, back, sheet, corner, line)
    }
    drawRoundRect(color, front, sheet, corner, line)
}

private fun actionLabel(name: String, fallback: String) = when (name) {
    "cancel_message" -> "Cancel sending"
    "cancel_transfer" -> "Cancel transfer"
    else -> fallback
}

@Composable
internal fun ActionConfirmation(pending: PendingAction, cancel: () -> Unit, confirm: () -> Unit) {
    val question = pending.question
    val (title, text, button) = if (question != null) Triple(question.string("title"), question.string("body"), question.string("confirm_label"))
    else when (pending.command.name) {
        "cancel_message" -> Triple("Cancel sending?", "A message already delivered cannot be recalled.", "Cancel sending")
        "cancel_transfer" -> Triple("Cancel transfer?", "This stops the transfer. Copies already delivered will remain.", "Stop transfer")
        "recall_message" -> Triple("Delete for everyone?", "This message will disappear for everyone in this chat.", "Delete")
        "decline_offer" -> Triple("Decline this file?", "The file will not be downloaded.", "Decline")
        "accept_offer" -> Triple("Accept this file?", "The file will be saved privately in this app.", "Accept")
        "retry_item" -> Triple("Try again?", "Retry the failed message or file transfer in this chat.", "Retry")
        else -> return
    }
    val destructive = pending.command.name.startsWith("cancel") || pending.command.name in setOf("decline_offer", "recall_message")
    AlertDialog(
        onDismissRequest = cancel,
        title = { Text(title) },
        text = { Text(text) },
        dismissButton = { TextButton(onClick = cancel) { Text(question?.string("cancel_label").orEmpty().ifBlank { if (destructive) "Keep" else "Cancel" }) } },
        confirmButton = {
            TextButton(onClick = confirm) {
                Text(button, color = if (destructive) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.primary)
            }
        },
    )
}

@Composable
internal fun ForwardDialog(messages: List<Forwarded>, close: () -> Unit, success: (String) -> Unit) {
    val files = messages.any { it.file != null }
    val chats = shownChats()
    val groups = LocalGroups.current
    val carriers = LocalCarriers.current
    fun targets(list: JSONObject?, search: String = ""): List<JSONObject> {
        val taking = groups?.entries("groups").orEmpty().filter { groupTakes(it, messages.mapNotNull(Forwarded::file)) }.map { it.string("group_id") }.toSet()
        val open = inboxWithGroups(JSONObject(), groups)?.entries("rows").orEmpty().filter {
            it.string("kind") == "group" && it.string("group_id") in taking && it.string("group_state") == "active" &&
                found(search, it.string("title"))
        }
        val direct = forwardRecipients(list, search, files).filter { takesFiles(it.string("conversation_id"), messages.mapNotNull(Forwarded::file)) }
        return newestFirst(open + direct, emptyList())
    }
    val ready by FriendsHost.ready.collectAsState()
    var selected by remember { mutableStateOf<String?>(null) }
    var query by remember { mutableStateOf("") }
    var sending by remember { mutableStateOf(false) }
    var failure by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()
    val targets = remember(chats, groups, query) { targets(chats, query) }
    val total = remember(chats, groups) { targets(chats).size }
    val destination = targets.firstOrNull { it.string("conversation_id") == selected }
    // One attempt per destination, including retry after a lost acknowledgment.
    val attempts = remember(messages) { mutableMapOf<String, List<Draft>>() }
    val dismiss = { if (!sending) close() }
    AlertDialog(
        onDismissRequest = dismiss,
        title = {
            Text(if (destination == null) "Forward to" else "Forward to ${destination.string("title")}?",
                maxLines = 3, overflow = TextOverflow.Ellipsis)
        },
        text = {
            Column {
                if (destination == null) {
                    ListSearch(query, total, Modifier.padding(bottom = 8.dp), "Search chats") { query = it }
                    if (targets.isEmpty()) if (query.isBlank()) Text("No chat can take this now.") else NothingFound()
                    LazyColumn(Modifier.heightIn(max = 320.dp)) {
                        items(targets, key = { it.string("conversation_id") }) { row ->
                            Row(Modifier.fillMaxWidth().clickable(enabled = !sending && ready) {
                                failure = null
                                selected = row.string("conversation_id")
                            }.padding(vertical = 10.dp), verticalAlignment = Alignment.CenterVertically) {
                                ChatAvatar(row, 40.dp)
                                Text(row.string("title"), Modifier.padding(start = 12.dp), fontWeight = FontWeight.Medium,
                                    maxLines = 2, overflow = TextOverflow.Ellipsis)
                            }
                        }
                    }
                } else {
                    val message = messages.singleOrNull() ?: Forwarded(name = "${messages.size} messages")
                    if (message.name.isNotBlank()) Text(message.name, fontSize = 16.sp, fontWeight = FontWeight.Medium,
                        maxLines = 2, overflow = TextOverflow.Ellipsis)
                    if (message.text.isNotBlank()) Text(previewWords(message.text), maxLines = 8, overflow = TextOverflow.Ellipsis, fontSize = 16.sp)
                    if (messages.size == 1 && !files) Text("Only the message text will be sent.", Modifier.padding(top = 14.dp), fontSize = 13.sp)
                }
                failure?.let { Text(it, color = MaterialTheme.colorScheme.error, modifier = Modifier.padding(top = 8.dp)) }
            }
        },
        dismissButton = {
            TextButton(enabled = !sending, onClick = {
                if (destination == null) close() else { selected = null; failure = null }
            }) { Text(if (destination == null) "Cancel" else "Back") }
        },
        confirmButton = {
            if (destination != null) TextButton(enabled = ready && !sending, onClick = {
                if (sending) return@TextButton
                sending = true
                val targetId = destination.string("conversation_id")
                scope.launch {
                    try {
                        val current = targets(shownChats(FriendsHost.list.value, carriers))
                            .firstOrNull { it.string("conversation_id") == targetId }
                        check(current != null && current.string("title") == destination.string("title")) {
                            "This chat changed. Choose it again."
                        }
                        val group = current.string("kind") == "group"
                        for (draft in attempts.getOrPut(targetId) { if (group) forwardDrafts(messages, GROUP_BYTES) else forwardDrafts(messages) })
                            if (group)
                                sendToGroup(current.string("group_id"), draft)
                            else draft.send(targetId)
                        success(current.string("title"))
                    } catch (e: CancellationException) {
                        throw e
                    } catch (e: Exception) {
                        failure = e.message ?: "Couldn’t forward this message."
                    } finally {
                        sending = false
                    }
                }
            }) { Text(if (sending) "Sending…" else "Forward") }
        },
    )
}

@Composable
internal fun EditMessage(text: String, limit: Int, characters: Int = Int.MAX_VALUE, close: () -> Unit, save: suspend (String) -> Unit) {
    var field by remember { mutableStateOf(TextFieldValue(text, TextRange(text.length))) }
    val next = field.text
    val focus = remember { FocusRequester() }
    var busy by remember { mutableStateOf(false) }
    var failure by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()
    val tooLong = next.toByteArray().size > limit || next.codePointCount(0, next.length) > characters
    AlertDialog(onDismissRequest = { if (!busy) close() },
        title = { Text("Edit message") },
        text = {
            Column {
                OutlinedTextField(field, { field = it }, enabled = !busy,
                    modifier = Modifier.fillMaxWidth().heightIn(max = 260.dp).focusRequester(focus))
                LaunchedEffect(Unit) { focus.requestFocus() }
                (if (tooLong) "Message is too long." else failure)?.let {
                    Text(it, Modifier.padding(top = 8.dp), color = MaterialTheme.colorScheme.error)
                }
            }
        },
        dismissButton = { TextButton(enabled = !busy, onClick = close) { Text("Cancel") } },
        confirmButton = {
            TextButton(enabled = !busy && !tooLong && next.isNotBlank() && next.trim() != text.trim(), onClick = {
                busy = true
                failure = null
                scope.launch {
                    try { save(next.trim()); close() }
                    catch (cancel: CancellationException) { throw cancel }
                    catch (e: Exception) { failure = e.message ?: "Couldn’t change this message. Try again." }
                    finally { busy = false }
                }
            }) { Text("Save") }
        })
}

@Composable
internal fun DeleteHere(count: Int, close: () -> Unit, delete: () -> Unit) = AlertDialog(
    onDismissRequest = close,
    title = { Text(if (count == 1) "Delete this message?" else "Delete $count messages?") },
    text = { Text(if (count == 1) "It will be deleted from this phone only." else "They will be deleted from this phone only.") },
    dismissButton = { TextButton(onClick = close) { Text("Cancel") } },
    confirmButton = { TextButton(onClick = { close(); delete() }) { Text("Delete", color = MaterialTheme.colorScheme.error) } })
