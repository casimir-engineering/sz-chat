package org.telegram.friends

import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedContent
import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.*
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.window.SecureFlagPolicy
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import org.json.JSONObject

internal val folderDialog = DialogProperties(securePolicy = SecureFlagPolicy.SecureOn)

@Composable
internal fun FolderSheet(store: FolderStore, selection: Set<String>, close: () -> Unit,
                         done: () -> Unit, create: () -> Unit) {
    val base = store.state ?: return
    val scope = rememberCoroutineScope()
    val current = base.named(store.tab)
    AlertDialog(onDismissRequest = close, properties = folderDialog, title = { Text("Add to folder") },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState())) {
                fun save(op: String, folder: ChatFolder) {
                    scope.launch { if (store.apply(base, listOf(folderAction(op, folder.id, selection)))) done() }
                }
                FolderRow(R.drawable.msg_addfolder, "New folder", open = create)
                if (current != null && current.chats.containsAll(selection)) {
                    FolderRow(R.drawable.msg_removefolder, "Remove from ${current.name}") { save("remove", current) }
                }
                for (folder in base.items) {
                    val full = folder.chats.containsAll(selection)
                    FolderRow(R.drawable.msg_folders, folder.name, if (full) "Added" else "", !full && !store.busy) {
                        save("add", folder)
                    }
                }
                store.failure?.let { Text(it, color = MaterialTheme.colorScheme.error) }
            }
        }, confirmButton = { TextButton(onClick = close) { Text("Cancel") } })
}

@Composable
private fun FolderRow(icon: Int, label: String, detail: String = "", enabled: Boolean = true, open: () -> Unit) {
    Row(Modifier.fillMaxWidth().clickable(enabled = enabled, onClick = open)
        .heightIn(min = 50.dp).padding(horizontal = 6.dp), verticalAlignment = Alignment.CenterVertically) {
        Icon(painterResource(icon), null, Modifier.size(24.dp), tint = MaterialTheme.colorScheme.primary)
        Text(label, Modifier.weight(1f).padding(horizontal = 12.dp), fontSize = 16.sp, maxLines = 1,
            overflow = TextOverflow.Ellipsis)
        if (detail.isNotEmpty()) Text(detail, color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 14.sp)
    }
}

private data class FolderEdit(val base: Folders, val folder: ChatFolder?, val selected: Set<String>)

@Composable
internal fun ChatFolders(store: FolderStore, directory: Map<String, JSONObject>, initial: Set<String>?,
                         open: () -> Unit, back: () -> Unit, plugins: PluginStore) {
    val scope = rememberCoroutineScope()
    val base = store.state
    if (base == null) {
        Column { Header("Chat folders", back = back)
            store.failure?.let { TextButton({ scope.launch { store.load() } }) { Text("Retry loading folders") } }
        }
        return
    }
    var edit by remember { mutableStateOf(initial?.let { FolderEdit(base, null, it) }) }
    fun cancel() { if (initial != null) back() else edit = null }
    BackHandler(edit != null) { cancel() }
    AnimatedContent(edit, label = "Folder editor") { editing ->
        if (editing != null) EditFolder(store, editing, directory, plugins, ::cancel) { saved ->
            if (initial != null) {
                store.tab = saved?.id
                open()
            } else edit = null
        } else Column {
            Header("Chat folders", back = back)
            LazyColumn(Modifier.padding(horizontal = 12.dp)) {
                item { PluginAppsPanel(plugins) }
                item {
                    FolderRow(R.drawable.msg_addfolder, "New folder") { edit = FolderEdit(base, null, emptySet()) }
                    Text("Folders organize chats on this device. A chat can be in several folders.",
                        Modifier.padding(horizontal = 6.dp, vertical = 10.dp), fontSize = 14.sp,
                        color = MaterialTheme.colorScheme.onSurfaceVariant)
                    store.failure?.let { Text(it, color = MaterialTheme.colorScheme.error) }
                }
                itemsIndexed(base.items, key = { _, item -> item.id }) { index, item ->
                    Row(Modifier.fillMaxWidth().animateItem(), verticalAlignment = Alignment.CenterVertically) {
                        Box(Modifier.weight(1f)) {
                            FolderRow(R.drawable.msg_folders, item.name, item.chats.count(plugins::shows).toString()) {
                                edit = FolderEdit(base, item, item.chats)
                            }
                        }
                        fun move(to: Int) { scope.launch { store.apply(base, listOf(folderAction("move", item.id, index = to))) } }
                        if (base.items.size > 1) {
                            TelegramButton(R.drawable.msg_go_up, "Move ${item.name} up", enabled = !store.busy && index > 0) { move(index - 1) }
                            TelegramButton(R.drawable.msg_go_down, "Move ${item.name} down",
                                enabled = !store.busy && index < base.items.lastIndex) { move(index + 1) }
                        }
                    }
                    HorizontalDivider(Modifier.padding(start = 42.dp), thickness = 0.5.dp)
                }
            }
        }
    }
}

@Composable
private fun PluginAppsPanel(store: PluginStore) {
    val list by app.shenzhen.friends.plugin.FriendsHost.list.collectAsState()
    // The friend whose chat carries the app. Null for an app that was connected by its own code.
    fun sender(app: PluginApp): String? {
        if (store.connections.any { it.peerId == app.peerId }) return null
        val name = list?.entries("rows")?.firstOrNull { it.string("conversation_id") == app.peerId }?.string("title")
        return name?.takeIf { it.isNotBlank() && it != app.name && it != app.peerId }
    }
    val scope = rememberCoroutineScope()
    var pending by remember { mutableStateOf<Pair<PluginApp, Boolean>?>(null) }
    var busy by remember { mutableStateOf(false) }
    val action = pending
    if (action != null) {
        val (app, linked) = action
        val friend = sender(app)
        AlertDialog(onDismissRequest = { if (!busy) pending = null },
            title = { Text(if (linked) "Link ${app.name}?" else "Unlink ${app.name}?") },
            text = { Text(when {
                linked && friend != null -> "$friend sends its conversations. They will have their own tab, " +
                    "and your chat with $friend will be hidden until you unlink the app."
                linked -> "Its conversations will have their own tab."
                friend != null -> "Its tab will close, and your chat with $friend will be back in Chats. " +
                    "Link it again to see its conversations."
                else -> "Its tab will close. Link it again to see its conversations."
            }) },
            confirmButton = { TextButton(enabled = !busy, onClick = {
                busy = true
                scope.launch {
                    try { store.link(app, linked); pending = null }
                    catch (_: Exception) { }
                    finally { busy = false }
                }
            }) { Text(if (linked) "Link app" else "Unlink") } },
            dismissButton = { TextButton(enabled = !busy, onClick = { pending = null }) { Text("Cancel") } })
    }
    Column(Modifier.fillMaxWidth().padding(bottom = 8.dp)) {
        Text("Apps", Modifier.padding(start = 6.dp, top = 8.dp, bottom = 4.dp),
            fontSize = 17.sp, fontWeight = FontWeight.SemiBold)
        store.failure?.let { Text(it, Modifier.padding(6.dp), color = MaterialTheme.colorScheme.error) }
        if (store.apps.isEmpty() && !store.loading) {
            Text(if (appsInFolders()) "No apps yet. To add one, scan the QR code it shows." else "No apps have sent messages yet.", Modifier.padding(horizontal = 6.dp, vertical = 8.dp),
                color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        store.apps.forEach { app ->
            Row(Modifier.fillMaxWidth().padding(vertical = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f).padding(end = 8.dp)) {
                    Text(app.name, fontSize = 16.sp, fontWeight = FontWeight.Medium)
                    sender(app)?.let {
                        Text("From $it", fontSize = 13.sp, color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                    Text(((if (app.threadCount == 1) "1 conversation" else "${app.threadCount} conversations") +
                        if (app.unread > 0) " · ${app.unread} unread" else "").asLabel(),
                        fontSize = 13.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
                TextButton(enabled = !busy, onClick = { pending = app to !app.linked }) {
                    Text(if (app.linked) "Unlink" else if (sender(app) != null) "Review and link" else "Link")
                }
            }
            HorizontalDivider(thickness = 0.5.dp)
        }
    }
}

@Composable
private fun EditFolder(store: FolderStore, edit: FolderEdit, directory: Map<String, JSONObject>,
                       plugins: PluginStore, back: () -> Unit, saved: (ChatFolder?) -> Unit) {
    val scope = rememberCoroutineScope()
    val old = edit.folder
    var name by remember { mutableStateOf(old?.name.orEmpty()) }
    var chats by remember { mutableStateOf(edit.selected) }
    var deleting by remember { mutableStateOf(false) }
    val valid = validGroupTitle(name)
    val changed = name.trim() != old?.name || chats != old.chats
    val stale = edit.base.revision != store.state?.revision
    Column(Modifier.fillMaxSize()) {
        Header(if (old == null) "New folder" else "Edit folder", "${chats.count(plugins::shows)} selected", back) {
            if (old != null) TelegramButton(R.drawable.msg_delete, "Delete folder", enabled = !store.busy && !stale) { deleting = true }
            TelegramButton(R.drawable.input_done, "Save folder", enabled = changed && valid && !store.busy && !stale) {
                scope.launch {
                    if (store.apply(edit.base, editFolder(old, name, chats))) {
                        saved(store.state?.items?.find { if (old == null) edit.base.named(it.id) == null else it.id == old.id })
                    }
                }
            }
        }
        OutlinedTextField(name, { name = it.take(160) }, Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 6.dp),
            label = { Text("Folder name") }, singleLine = true, enabled = !store.busy, isError = name.isNotEmpty() && !valid)
        val error = when {
            stale -> "Folders changed. Reopen the folder to edit it."
            name.isNotEmpty() && !valid -> "Use 1–80 letters or symbols."
            else -> store.failure
        }
        error?.let { Text(it, Modifier.padding(horizontal = 16.dp), color = MaterialTheme.colorScheme.error) }
        // Clearing the selection must not drop conversations that aren't listed now.
        val unseen = edit.selected.filterNotTo(linkedSetOf(), plugins::shows)
        ChatPicker(directory, chats, Modifier.weight(1f), !store.busy) { chats = it + unseen }
    }
    if (deleting && old != null) AlertDialog(onDismissRequest = { deleting = false }, properties = folderDialog,
        title = { Text("Delete ${old.name}?") }, text = { Text("All chats will stay in your inbox.") },
        dismissButton = { TextButton({ deleting = false }) { Text("Cancel") } },
        confirmButton = { TextButton(enabled = !store.busy, onClick = {
            deleting = false
            scope.launch { if (store.apply(edit.base, listOf(folderAction("delete", old.id)))) saved(null) }
        }) { Text("Delete folder", color = MaterialTheme.colorScheme.error) } })
}

@Composable
internal fun ChatPicker(directory: Map<String, JSONObject>, selected: Set<String>, modifier: Modifier,
                        enabled: Boolean = true, change: (Set<String>) -> Unit) {
    var query by remember { mutableStateOf("") }
    var selectedOnly by remember { mutableStateOf(false) }
    val matches = remember(query, directory) {
        directory.filterValues { it.string("title").contains(query.trim(), ignoreCase = true) }
    }
    val visible = remember(matches, selectedOnly, selected) {
        matches.filterKeys { !selectedOnly || it in selected }.entries.toList()
    }
    Column(modifier.fillMaxWidth()) {
        Row(Modifier.padding(horizontal = 14.dp, vertical = 4.dp), verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            OutlinedTextField(query, { query = it.take(120) }, Modifier.weight(1f), shape = CircleShape,
                placeholder = { Text("Search chats") }, singleLine = true)
            FilterChip(selectedOnly, { selectedOnly = !selectedOnly }, label = { Text("Selected") })
        }
        Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp), horizontalArrangement = Arrangement.SpaceBetween) {
            TextButton({ change(selected + matches.keys) }, enabled = enabled && matches.isNotEmpty() && !selectedOnly) {
                Text(if (query.isBlank()) "Select all" else "Select matches")
            }
            TextButton({ change(emptySet()) }, enabled = enabled && selected.isNotEmpty()) { Text("Clear selection") }
        }
        LazyColumn(Modifier.weight(1f)) {
            if (visible.isEmpty()) item { Text("No matching chats", Modifier.padding(16.dp)) }
            items(visible, key = { it.key }) { (ref, row) ->
                val checked = ref in selected
                Row(Modifier.fillMaxWidth().toggleable(checked, enabled, Role.Checkbox) { change(selected.toggleChat(ref)) }
                    .padding(horizontal = 16.dp, vertical = 7.dp), verticalAlignment = Alignment.CenterVertically) {
                    ChatAvatar(row, 44.dp)
                    Text(row.string("title"), Modifier.weight(1f).padding(horizontal = 12.dp), fontSize = 16.sp,
                        fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Checkbox(checked, null)
                }
            }
        }
    }
}
