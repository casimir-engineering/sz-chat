package org.telegram.friends

import android.widget.Toast
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import app.shenzhen.friends.plugin.FriendsException
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import org.json.JSONObject

// A chat and a contact are two things: deleting a chat takes its messages and its place in the list, and the friend or
// the group stays. It is found again in the search, a friend also under Contacts, and it comes back when somebody writes.

/** Whether a deleted chat also leaves the list. */
internal fun canDeleteChats() = "chats.delete" in FriendsHost.helperCapabilities()

/** A request is no chat yet. It is answered or withdrawn instead. */
internal fun deletableChat(row: JSONObject) = canDeleteChats() && row.string("conversation_id").isNotBlank() &&
    row.string("request_direction").isBlank() && !incomingRequest(row) &&
    (row.string("kind") != "group" || row.optBoolean("can_delete"))

/** Refusals that say themselves what to do. */
private val reasons = setOf("not_allowed", "stale", "group_needs_update")

/** Asks before these chats go, and then deletes them. The other function runs once they are gone. */
internal fun deleteChats(rows: List<JSONObject>, done: () -> Unit) {
    if (rows.isNotEmpty()) asked = rows to done
}

private var asked by mutableStateOf<Pair<List<JSONObject>, () -> Unit>?>(null)

/** The question itself, over whatever page asked it. */
@Composable
internal fun ChatDeletion(library: ChatLibrary) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    DisposableEffect(Unit) { onDispose { asked = null } }
    val (rows, done) = asked ?: return
    fun delete() {
        asked = null
        scope.launch {
            var failed = 0
            var said: String? = null
            for (row in rows) try {
                deleteChat(row)
                val id = row.string("conversation_id")
                library.update(library.state.forget(id))
                MessageNotifications.withdraw(context, chatRef(row))
            } catch (cancel: CancellationException) { throw cancel }
            catch (problem: Exception) {
                failed++
                said = problem.message.takeIf { (problem as? FriendsException)?.code in reasons && !it.isNullOrBlank() }
            }
            if (failed < rows.size) done()
            if (failed > 0) Toast.makeText(context, when {
                rows.size == 1 -> said ?: "Couldn’t delete this chat. Try again."
                failed == 1 -> "Couldn’t delete one chat. Try again."
                else -> "Couldn’t delete $failed chats. Try again."
            }, Toast.LENGTH_LONG).show()
        }
    }
    val only = rows.singleOrNull()
    if (only != null && isChannelRef(only.string("conversation_id"))) {
        LeaveChannel(only.string("title"), { asked = null }, ::delete)
        return
    }
    AlertDialog(onDismissRequest = { asked = null },
        title = { Text(deletionTitle(rows)) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) { deletionNotes(rows).forEach { Text(it) } }
        },
        dismissButton = { TextButton({ asked = null }) { Text("Cancel") } },
        confirmButton = { TextButton(::delete) { Text("Delete", color = MaterialTheme.colorScheme.error) } })
}

private suspend fun deleteChat(row: JSONObject) {
    val id = row.string("conversation_id")
    when {
        isChannelRef(id) -> ChannelStore().remove(id)
        else -> FriendsHost.call("delete_history", JSONObject().put("conversation_id", chatRef(row)))
    }
}

internal fun deletionTitle(rows: List<JSONObject>): String {
    val row = rows.singleOrNull() ?: return "Delete ${rows.size} chats?"
    return when {
        row.string("kind") == "you" -> "Delete everything in this chat?"
        row.string("kind") == "group" || row.optBoolean("group") -> "Delete the chat “${row.string("title")}”?"
        else -> "Delete your chat with ${row.string("title")}?"
    }
}

/** What happens to the messages, to the people, and when the chat is back. */
internal fun deletionNotes(rows: List<JSONObject>): List<String> {
    val one = rows.size == 1
    val (channels, chats) = rows.partition { isChannelRef(it.string("conversation_id")) }
    val friends = chats.filter(::callablePeer)
    // One they left, or that ended, simply goes.
    val groups = chats.filter { if (it.string("kind") == "group") it.string("group_state") == "active" else it.optBoolean("group") }
    return buildList {
        if (chats.isNotEmpty()) add(when {
            friends.size == 1 && one -> "The messages are deleted on your devices. ${rows[0].string("title")} keeps their copy, " +
                "and anything you sent that is still waiting to go won’t be sent."
            friends.isNotEmpty() -> "The messages are deleted on your devices. The others keep their copies. " +
                "Anything still waiting to go to a friend won’t be sent."
            chats.all { it.string("kind") == "you" } -> "The messages are deleted on your devices."
            one && groups.isEmpty() && chats[0].string("kind") != "group" ->
                "The messages are deleted on your devices. ${rows[0].string("title")} keeps their copy."
            else -> "The messages are deleted on your devices. The others keep their copies."
        })
        val stays = when {
            friends.size == 1 && one -> "${rows[0].string("title")} stays in your contacts."
            groups.size == 1 && one -> "You stay in the group, and the chat comes back when somebody writes."
            friends.isNotEmpty() && groups.isNotEmpty() -> "Your friends stay in your contacts, and you stay in the groups."
            friends.isNotEmpty() -> "Your friends stay in your contacts."
            groups.isNotEmpty() -> "You stay in the groups."
            chats.isNotEmpty() && chats.none { it.string("kind") == "you" || it.string("kind") == "group" } -> "It comes back when somebody writes."
                .takeIf { one } ?: "They come back when somebody writes."
            else -> null
        }
        stays?.let(::add)
        if (channels.isNotEmpty()) add(if (chats.isEmpty()) "The channels are removed from your chats. The others in them keep them."
            else if (channels.size == 1) "The channel is removed from your chats." else "The channels are removed from your chats.")
    }
}
