package org.telegram.friends

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.shenzhen.friends.plugin.FriendsException
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import org.json.JSONObject

/** What the library says went wrong, in its own words where it has some. */
internal fun peopleFailure(error: Exception, otherwise: String) =
    (error as? FriendsException)?.message?.takeIf { it.isNotBlank() && it != error.code } ?: otherwise

/** Friends who can be added to the group now. */
internal fun addable(friends: List<JSONObject>, group: JSONObject): List<JSONObject> {
    val not = (if (group.has("cannot_add")) group.strings("cannot_add") else emptyList()).toSet() +
        group.entries("members").filterNot { it.optBoolean("left") || it.optBoolean("declined") }.map { it.string("conversation_id") }
    return friends.filter { it.string("conversation_id") !in not }
}

/** A line such as "Leo left". It stands for no message: nothing can be read up to it, or be found by it. */
internal fun aboutPeople(row: JSONObject) = row.string("kind") == "event" && row.string("history_id").startsWith("e")

/** "Add people" and "Leave group" on the group's page, each only where the library offers it. */
@Composable
internal fun GroupPeopleActions(feed: GroupSession, data: JSONObject, delete: (() -> Unit)?, add: () -> Unit) {
    val leave = data.optJSONObject("leave")?.takeIf { "leave" in feed.membership }
    var asking by remember { mutableStateOf<JSONObject?>(null) }
    if ("add" !in feed.membership && leave == null && delete == null) return
    ContactSection {
        if ("add" in feed.membership) ContactRow("Add people", tint = MaterialTheme.colorScheme.primary, onClick = add)
        leave?.let { ContactRow(it.string("label"), tint = MaterialTheme.colorScheme.error) { asking = it.optJSONObject("confirm") } }
        delete?.let { ContactRow("Delete chat", tint = MaterialTheme.colorScheme.error, onClick = it) }
    }
    asking?.let { question ->
        AskFirst(question, "Couldn’t leave the group. Try again.", { asking = null }) { feed.leave() }
    }
}

/** Asks in the library's words, then does it. Stays open with the reason if that fails. */
@Composable
internal fun AskFirst(question: JSONObject, failure: String, close: () -> Unit, act: suspend () -> Unit) {
    val scope = rememberCoroutineScope()
    var busy by remember(question) { mutableStateOf(false) }
    var error by remember(question) { mutableStateOf<String?>(null) }
    AlertDialog(onDismissRequest = { if (!busy) close() }, title = { Text(question.string("title")) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                question.string("body").takeIf { it.isNotBlank() }?.let { Text(it) }
                error?.let { Text(it, color = MaterialTheme.colorScheme.error) }
            }
        },
        dismissButton = { TextButton(close, enabled = !busy) { Text(question.string("cancel_label").ifBlank { "Cancel" }) } },
        confirmButton = {
            TextButton(enabled = !busy, onClick = {
                busy = true
                error = null
                scope.launch {
                    try { act(); close() }
                    catch (cancel: CancellationException) { throw cancel }
                    catch (e: Exception) { error = peopleFailure(e, failure) }
                    finally { busy = false }
                }
            }) {
                Text(question.string("confirm_label").ifBlank { "Continue" },
                    color = if (busy) LocalContentColor.current else if (question.optBoolean("destructive")) MaterialTheme.colorScheme.error
                        else MaterialTheme.colorScheme.primary)
            }
        })
}

/** Choose friends to invite into a group that exists. */
@Composable
internal fun AddPeople(group: JSONObject, feed: GroupSession, close: () -> Unit) {
    val inbox = ordinaryChats()
    val friends = remember(inbox, group) { addable(groupMembers(inbox), group) }
    var filter by remember { mutableStateOf("") }
    var chosen by remember { mutableStateOf(emptySet<String>()) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()
    // Somebody may stop being a friend, or be added elsewhere, while this is open.
    val ids = remember(friends, chosen) { friends.map { it.string("conversation_id") }.filter { it in chosen } }
    val visible = remember(friends, filter) { friends.filter { found(filter, it.string("title")) } }
    BackHandler { if (!busy) close() }
    Column(Modifier.fillMaxSize()) {
        Header("Add people", if (ids.isEmpty()) group.string("title") else "${ids.size} selected", back = { if (!busy) close() })
        LazyColumn(Modifier.weight(1f)) {
            item {
                Column(Modifier.padding(horizontal = 16.dp, vertical = 4.dp), Arrangement.spacedBy(8.dp)) {
                    if (friends.isNotEmpty()) Text("They get an invitation, and see only what is written after they join.",
                        color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 14.sp, lineHeight = 19.sp)
                    group.string("cannot_add_note").takeIf { it.isNotBlank() }?.let {
                        Text(it, color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 14.sp, lineHeight = 19.sp)
                    }
                    if (friends.isEmpty() && group.string("cannot_add_note").isBlank())
                        Text("No other friends to add.", color = MaterialTheme.colorScheme.onSurfaceVariant)
                    ListSearch(filter, friends.size, hint = "Search friends", enabled = !busy) { filter = it }
                }
            }
            if (visible.isEmpty() && friends.isNotEmpty()) item { NothingFound(Modifier.padding(horizontal = 18.dp)) }
            items(visible, key = { it.string("conversation_id") }) { row ->
                val id = row.string("conversation_id")
                val checked = id in chosen
                Row(Modifier.fillMaxWidth().toggleable(checked, !busy, Role.Checkbox) { chosen = if (it) chosen + id else chosen - id }
                    .padding(horizontal = 16.dp, vertical = 9.dp), verticalAlignment = Alignment.CenterVertically) {
                    FriendsAvatar(row.optJSONObject("avatar") ?: remember(row) { initialsAvatar(row.string("title")) }, 46.dp)
                    Text(row.string("title"), Modifier.weight(1f).padding(horizontal = 14.dp),
                        fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Checkbox(checked, onCheckedChange = null, enabled = !busy)
                }
            }
        }
        error?.let { Text(it, Modifier.padding(horizontal = 16.dp, vertical = 8.dp), color = MaterialTheme.colorScheme.error) }
        if (friends.isNotEmpty()) Button(enabled = ids.isNotEmpty() && !busy, onClick = {
            busy = true
            error = null
            scope.launch {
                try { feed.changeMembers(add = ids); close() }
                catch (cancel: CancellationException) { throw cancel }
                catch (e: Exception) { error = peopleFailure(e, "Couldn’t add them. Try again.") }
                finally { busy = false }
            }
        }, modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp)) {
            Text(if (ids.size < 2) "Send invitation" else "Send ${ids.size} invitations")
        }
    }
}
