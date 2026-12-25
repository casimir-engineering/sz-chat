package org.telegram.friends

import android.content.Context
import android.widget.Toast
import androidx.compose.animation.animateContentSize
import androidx.compose.animation.core.tween
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.launch
import org.json.JSONObject
import java.util.UUID

@Composable
internal fun NewGroup(groups: GroupFeed?, home: () -> Unit, find: () -> Unit, created: (String) -> Unit) {
    val inbox = ordinaryChats()
    val friends = remember(inbox) { groupMembers(inbox) }
    val context = LocalContext.current
    var picture by remember { mutableStateOf<JSONObject?>(null) }
    val changeable = "groups.change" in FriendsHost.helperCapabilities()
    GroupPicker(friends, groups != null, groups?.supportsOwner == true, home, find, if (!changeable) null else { title, enabled ->
        PictureChoice(PictureUse.group(title.trim()), picture, picture != null, enabled, { picture = it }) { GroupAvatar(it) }
    }) { title, ids, token, direct ->
        val group = requireNotNull(groups).create(title, ids, token, direct)
        // The group exists and its invitations are out, with or without the picture.
        val chosen = picture
        if (chosen != null) try { FriendsHost.call("change_group", JSONObject().put("group_id", group).put("picture", chosen)) }
        catch (_: TimeoutCancellationException) { pictureMissing(context) }
        catch (cancel: CancellationException) { throw cancel }
        catch (_: Exception) { pictureMissing(context) }
        created(group)
    }
}

private fun pictureMissing(context: Context) =
    Toast.makeText(context, "The group is ready, but its picture wasn’t saved. Choose it again under Group info.", Toast.LENGTH_LONG).show()

@Composable
internal fun GroupPicker(
    friends: List<JSONObject>, connected: Boolean, allowsOwner: Boolean, home: () -> Unit, find: () -> Unit,
    picture: (@Composable (String, Boolean) -> Unit)? = null,
    create: suspend (String, List<String>, String, Boolean) -> Unit,
) {
    val contacts = remember(friends) { friends.associateBy { it.string("conversation_id") } }
    var title by remember { mutableStateOf("") }
    var filter by remember { mutableStateOf("") }
    val selected = remember { mutableStateMapOf<String, Unit>() }
    var selectionVersion by remember { mutableIntStateOf(0) }
    var directChosen by remember { mutableStateOf(false) }
    val direct = directChosen || !allowsOwner
    var selectedOnly by remember { mutableStateOf(false) }
    var review by remember(connected, direct) { mutableStateOf<List<String>?>(null) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val token = remember(title, selectionVersion, direct) { UUID.randomUUID().toString() }
    val valid = connected && validGroupTitle(title) && selected.size >= 2 && (!direct || selected.size <= 7)
    val scope = rememberCoroutineScope()
    val keyboard = LocalSoftwareKeyboardController.current
    val matches = remember(friends, filter) {
        friends.filter { found(filter, it.string("title")) }
    }
    val visible = if (selectedOnly) remember(matches, selectionVersion) {
        matches.filter { it.string("conversation_id") in selected }
    } else matches
    val scroll = rememberLazyListState()
    LaunchedEffect(filter, selectedOnly) {
        scroll.scrollToItem(if (filter.isBlank()) 0 else 1)
    }
    val available = remember(contacts) { contacts.keys.toSet() }
    LaunchedEffect(available, connected, direct) {
        val stale = selected.keys.filterNot { it in available }
        if (connected && stale.isNotEmpty()) {
            review = null
            stale.forEach { selected.remove(it) }
            selectionVersion++
            error = "Some friends are no longer available. Review the selection again."
        }
    }
    fun confirm() {
        if (busy || !valid) return
        keyboard?.hide()
        review = selected.keys.sortedBy { contacts[it]?.string("title").orEmpty() }
    }
    Column(Modifier.fillMaxSize()) {
        Header("New group", if (direct) "${selected.size} of 7 friends selected" else "${selected.size} selected", home) {
            TelegramButton(R.drawable.input_done, "Review group", enabled = valid && !busy, onClick = ::confirm)
        }
        LazyColumn(Modifier.weight(1f), state = scroll) {
            item {
                Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                    if (picture != null) Box(Modifier.padding(end = 12.dp)) { picture(title, !busy) }
                    OutlinedTextField(title, { title = it.take(250) }, Modifier.weight(1f),
                        label = { Text("Group name") }, singleLine = true, enabled = !busy,
                        isError = title.isNotBlank() && !validGroupTitle(title))
                }
                if (allowsOwner) Row(
                    Modifier.fillMaxWidth().toggleable(direct, !busy, Role.Switch) { directChosen = it }
                        .padding(horizontal = 18.dp, vertical = 4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(Modifier.weight(1f).padding(end = 8.dp)) {
                        Text("Direct group", fontWeight = FontWeight.Medium)
                        Text(if (direct) "Choose 2–7 mutual friends. Everyone must accept."
                            else "Invite 2+ friends. Chat as they join.",
                            color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 13.sp, lineHeight = 17.sp)
                    }
                    Switch(direct, onCheckedChange = null, enabled = !busy)
                }
                if (title.isNotBlank() && !validGroupTitle(title) || direct && selected.size > 7)
                    Text(if (direct && selected.size > 7) "Remove friends or turn off Direct group."
                        else "Use 1–80 characters without control characters.",
                        Modifier.padding(horizontal = 16.dp), color = MaterialTheme.colorScheme.error)
                if (!allowsOwner && connected) Text("Choose 2–7 mutual friends. Everyone must accept.",
                    Modifier.padding(horizontal = 16.dp), color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            stickyHeader {
                Surface {
                    Row(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 4.dp),
                        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        ListSearch(filter, friends.size, Modifier.weight(1f), "Search friends", !busy) { filter = it }
                        FilterChip(selectedOnly, { selectedOnly = !selectedOnly }, label = { Text("Selected") }, enabled = !busy)
                    }
                }
            }
            item {
                Column(Modifier.fillMaxWidth().animateContentSize(tween(170))) {
                    if (!direct && matches.isNotEmpty() && !selectedOnly) {
                        Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp), horizontalArrangement = Arrangement.SpaceBetween) {
                            TextButton(enabled = !busy, onClick = {
                                for (row in matches) selected[row.string("conversation_id")] = Unit
                                selectionVersion++
                            }) { Text(if (filter.isBlank()) "Select all (${matches.size})".asLabel() else "Select matches (${matches.size})".asLabel()) }
                            TextButton(enabled = !busy && selected.isNotEmpty(), onClick = {
                                selected.clear()
                                selectionVersion++
                            }) { Text("Clear selection") }
                        }
                    }
                }
                if (friends.size < 2) Button(onClick = find, modifier = Modifier.padding(16.dp)) { Text("Add friends") }
            }
            if (visible.isEmpty()) item {
                if (selectedOnly && selected.isEmpty()) Text("No friends selected", Modifier.padding(18.dp),
                    color = MaterialTheme.colorScheme.onSurfaceVariant)
                else if (friends.isNotEmpty()) NothingFound(Modifier.padding(horizontal = 18.dp))
            }
            items(visible, key = { it.string("conversation_id") }) { row ->
                val id = row.string("conversation_id")
                val checked = id in selected
                val enabled = !busy && (checked || !direct || selected.size < 7)
                Row(Modifier.fillMaxWidth().toggleable(value = checked, enabled = enabled, role = Role.Checkbox) {
                    if (it) selected[id] = Unit else selected.remove(id)
                    selectionVersion++
                }.padding(horizontal = 16.dp, vertical = 9.dp), verticalAlignment = Alignment.CenterVertically) {
                    FriendsAvatar(row.optJSONObject("avatar") ?: remember(row) { initialsAvatar(row.string("title")) }, 46.dp)
                    Text(row.string("title"), Modifier.weight(1f).padding(horizontal = 14.dp),
                        fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Checkbox(checked, onCheckedChange = null, enabled = enabled)
                }
            }
        }
        error?.let { Text(it, Modifier.padding(14.dp), color = MaterialTheme.colorScheme.error) }
        Button(onClick = ::confirm, enabled = valid && !busy,
            modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp)) {
            Text(if (busy) "Creating group…" else "Review group")
        }
    }
    val ids = review
    if (ids != null && valid) AlertDialog(onDismissRequest = { review = null },
        title = { Text(title.trim(), maxLines = 2, overflow = TextOverflow.Ellipsis) },
        text = { LazyColumn(Modifier.heightIn(max = 460.dp)) {
            item {
                Text(if (direct) "Everyone sees the list and must be friends. Once all accept, you can go offline."
                    else "Your friends can join independently. Your device forwards messages while online. Members see who wrote each message. No past messages are shared.")
                if (groupsOnOneDevice()) Text(GROUP_DEVICE_LIMIT, Modifier.padding(top = 8.dp))
                Text("${ids.size} invitations".asLabel(), Modifier.padding(vertical = 12.dp),
                    color = MaterialTheme.colorScheme.primary, fontWeight = FontWeight.SemiBold)
            }
            items(ids, key = { it }) { id ->
                Text(contacts[id]?.string("title").orEmpty(), Modifier.padding(vertical = 4.dp), fontWeight = FontWeight.Medium)
            }
        } },
        confirmButton = { TextButton(onClick = {
            if (busy) return@TextButton
            review = null
            busy = true
            error = null
            scope.launch {
                try { create(title, ids, token, direct) }
                catch (cancel: CancellationException) { throw cancel }
                catch (e: Exception) { error = groupFailure(e, direct) }
                finally { busy = false }
            }
        }) { Text("Send invitations") } },
        dismissButton = { TextButton(onClick = { review = null }) { Text("Back") } })
}
