package org.telegram.friends

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.window.PopupProperties
import androidx.compose.ui.window.SecureFlagPolicy
import app.shenzhen.friends.plugin.FriendsAvatar
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import org.json.JSONObject

private val privateDialog = DialogProperties(securePolicy = SecureFlagPolicy.SecureOn)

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
) {
    if (!expanded) return
    DropdownMenu(
        expanded = true,
        onDismissRequest = close,
        properties = PopupProperties(focusable = true, securePolicy = SecureFlagPolicy.SecureOn),
    ) {
        if (reply != null) MenuEntry("Reply", R.drawable.msg_reply_small) { close(); reply() }
        if (forward != null) MenuEntry("Forward", R.drawable.msg_forward) { close(); forward() }
        if (info != null) MenuEntry("Info", R.drawable.msg_info) { close(); info() }
        val available = supportedActions(item)
        for (entry in available) {
            val method = entry.string("action")
            val icon = when (method) {
                "retry_item" -> R.drawable.msg_retry
                "cancel_message", "cancel_transfer", "decline_offer" -> R.drawable.msg_cancel
                else -> R.drawable.msg_download
            }
            MenuEntry(actionLabel(method, entry.string("label")), icon, destructive = icon == R.drawable.msg_cancel) {
                close()
                action(entry)
            }
        }
        if (item.entries("actions").size > available.size) {
            MenuEntry("More options", R.drawable.ic_ab_other) { close(); more() }
        }
    }
}

@Composable
private fun MenuEntry(title: String, icon: Int, destructive: Boolean = false, run: () -> Unit) {
    val color = if (destructive) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurface
    DropdownMenuItem(
        text = { Text(title, color = color) },
        leadingIcon = { Icon(painterResource(icon), null, Modifier.size(23.dp), tint = color) },
        onClick = run,
    )
}

private fun actionLabel(name: String, fallback: String) = when (name) {
    "cancel_message" -> "Cancel sending"
    "cancel_transfer" -> "Cancel transfer"
    else -> fallback
}

@Composable
internal fun ActionConfirmation(pending: PendingAction, cancel: () -> Unit, confirm: () -> Unit) {
    val (title, text, button) = when (pending.command.name) {
        "cancel_message" -> Triple("Cancel sending?", "A message already delivered cannot be recalled.", "Cancel sending")
        "cancel_transfer" -> Triple("Cancel transfer?", "This stops the transfer. Copies already delivered will remain.", "Stop transfer")
        "decline_offer" -> Triple("Decline this file?", "The file will not be downloaded.", "Decline")
        "accept_offer" -> Triple("Accept this file?", "The file will be saved privately in this app.", "Accept")
        "retry_item" -> Triple("Try again?", "Retry the failed message or file transfer in this chat.", "Retry")
        else -> return
    }
    val destructive = pending.command.name.startsWith("cancel") || pending.command.name == "decline_offer"
    AlertDialog(
        properties = privateDialog,
        onDismissRequest = cancel,
        title = { Text(title) },
        text = { Text(text) },
        dismissButton = { TextButton(onClick = cancel) { Text(if (destructive) "Keep" else "Cancel") } },
        confirmButton = {
            TextButton(onClick = confirm) {
                Text(button, color = if (destructive) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.primary)
            }
        },
    )
}

@Composable
internal fun ForwardDialog(source: String, message: String, close: () -> Unit, success: (String) -> Unit) {
    val list by FriendsHost.list.collectAsState()
    val ready by FriendsHost.ready.collectAsState()
    var selected by remember { mutableStateOf<String?>(null) }
    var query by remember { mutableStateOf("") }
    var sending by remember { mutableStateOf(false) }
    var failure by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()
    val targets = remember(list, source, query) { forwardRecipients(list, source, query) }
    val destination = targets.firstOrNull { it.string("conversation_id") == selected }
    // One attempt per destination, including retry after a lost acknowledgment.
    val attempts = remember(message) { mutableMapOf<String, Draft>() }
    val dismiss = { if (!sending) close() }
    AlertDialog(
        properties = privateDialog,
        onDismissRequest = dismiss,
        title = {
            Text(if (destination == null) "Forward to" else "Forward to ${destination.string("title")}?",
                maxLines = 3, overflow = TextOverflow.Ellipsis)
        },
        text = {
            Column {
                if (destination == null) {
                    OutlinedTextField(
                        query, { query = it.take(200) }, singleLine = true,
                        label = { Text("Search friends") }, modifier = Modifier.fillMaxWidth(),
                    )
                    Spacer(Modifier.height(8.dp))
                    if (targets.isEmpty()) {
                        Text(if (query.isBlank()) "No other friends available." else "No matching friends.")
                    }
                    LazyColumn(Modifier.heightIn(max = 320.dp)) {
                        items(targets, key = { it.string("conversation_id") }) { row ->
                            Row(Modifier.fillMaxWidth().clickable(enabled = !sending && ready) {
                                failure = null
                                selected = row.string("conversation_id")
                            }.padding(vertical = 10.dp), verticalAlignment = Alignment.CenterVertically) {
                                FriendsAvatar(row.optJSONObject("avatar"), 40.dp)
                                Text(row.string("title"), Modifier.padding(start = 12.dp), fontWeight = FontWeight.Medium,
                                    maxLines = 2, overflow = TextOverflow.Ellipsis)
                            }
                        }
                    }
                } else {
                    Text(message, maxLines = 8, overflow = TextOverflow.Ellipsis, fontSize = 16.sp)
                    Text("Only the message text will be sent.", Modifier.padding(top = 14.dp), fontSize = 13.sp)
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
                        val current = forwardRecipients(FriendsHost.list.value, source)
                            .firstOrNull { it.string("conversation_id") == targetId }
                        check(current != null && current.string("title") == destination.string("title")) {
                            "This contact changed. Choose the recipient again."
                        }
                        attempts.getOrPut(targetId) { Draft(message) }.send(targetId)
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
