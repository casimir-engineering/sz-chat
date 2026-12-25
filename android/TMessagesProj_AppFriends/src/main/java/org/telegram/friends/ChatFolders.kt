package org.telegram.friends

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.*
import androidx.compose.foundation.selection.toggleable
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
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import org.json.JSONObject


@Composable
private fun FolderRow(icon: Int, label: String, detail: String = "", enabled: Boolean = true, picture: String = "", open: () -> Unit) {
    Row(Modifier.fillMaxWidth().clickable(enabled = enabled, onClick = open)
        .heightIn(min = 50.dp).padding(horizontal = 6.dp), verticalAlignment = Alignment.CenterVertically) {
        if (picture.isNotBlank()) FolderPicture(picture, 24.dp)
        else Icon(painterResource(icon), null, Modifier.size(24.dp), tint = MaterialTheme.colorScheme.primary)
        Text(label, Modifier.weight(1f).padding(horizontal = 12.dp), fontSize = 16.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
        if (detail.isNotEmpty()) Text(detail, color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 14.sp)
    }
}

internal suspend fun changePicture(context: android.content.Context, change: suspend () -> Unit) {
    try { change() }
    catch (_: kotlinx.coroutines.TimeoutCancellationException) { pictureNotice(context) }
    catch (cancel: kotlinx.coroutines.CancellationException) { throw cancel }
    catch (_: Exception) { pictureNotice(context) }
}

private fun pictureNotice(context: android.content.Context) =
    android.widget.Toast.makeText(context, "Couldn’t change the picture. Try again.", android.widget.Toast.LENGTH_SHORT).show()

/**
 * [parent] is the folder that a new one is made in, [tab] the tab that it is made in, as in [ChatFolder.tab].
 * [app]: the tab of this linked app, where it can only be with chats of that app.
 */
private data class FolderEdit(val base: Folders, val folder: ChatFolder?, val selected: Set<String>, val parent: ChatFolder? = null, val app: String? = null, val tab: String? = null) {
    /** The linked app whose tab a new one will be in. */
    val under get() = app ?: tab.takeIf { it != IN_CHATS }
}

@Composable
internal fun ChatFolders(store: FolderStore, directory: Map<String, JSONObject>, initial: Set<String>?,
                         open: () -> Unit, back: () -> Unit, plugins: PluginStore, shared: Boolean = false, only: String? = null) {
    val scope = rememberCoroutineScope()
    val base = store.state
    if (base == null) {
        Column { Header("Chat folders", back = back)
            store.failure?.let { TextButton({ scope.launch { store.load() } }) { Text("Retry loading folders") } }
        }
        return
    }
    var query by remember { mutableStateOf("") }
    // With [only], this page is for that one folder.
    var edit by remember { mutableStateOf(initial?.let {
        val parent = base.named(store.tab).takeIf { nestedFolders() }
        val tab = if (parent == null) store.here(plugins.tabs) else null
        // A new folder made in an app's tab is to be there. If that can't be said, it would be in Chats without a chat of the app.
        FolderEdit(base, null, it, parent, if (tab != null) null else
            plugins.tabs.firstOrNull { app -> appTab(app) == store.tab && it.all { chat -> chat.startsWith("${appTab(app)}:") } }, tab) }
        ?: base.named(only)?.let { FolderEdit(base, it, it.chats) }) }
    fun cancel() { if (initial != null || only != null) back() else edit = null }
    BackHandler(edit != null) { cancel() }
    PageChange(edit, { _, to -> to == null }, "Folder editor") { editing ->
        if (editing != null) EditFolder(store, editing, directory, plugins, shared, ::cancel) { saved ->
            if (initial != null) {
                if (editing.under == null) store.openFolder(saved?.id, plugins.tabs)
                open()
            } else cancel()
        } else Column {
            Header("Chat folders", back = back)
            LazyColumn(Modifier.padding(horizontal = 12.dp)) {
                item { PluginAppsPanel(plugins, shared) }
                item {
                    FolderRow(R.drawable.msg_addfolder, "New folder") { edit = FolderEdit(base, null, emptySet()) }
                    Text(if (shared) "Your folders are the same on all your devices. A chat can be in several folders."
                        else "Folders organize chats on this device. A chat can be in several folders.",
                        Modifier.padding(horizontal = 6.dp, vertical = 10.dp), fontSize = 14.sp,
                        color = MaterialTheme.colorScheme.onSurfaceVariant)
                    store.failure?.let { Text(it, color = MaterialTheme.colorScheme.error) }
                }
                item { ListSearch(query, base.items.size, Modifier.padding(horizontal = 6.dp, vertical = 4.dp)) { query = it } }
                val shown = base.items.filter { found(query, it.name) }
                if (shown.isEmpty() && base.items.isNotEmpty()) item { NothingFound(Modifier.padding(horizontal = 6.dp)) }
                items(shown, key = { it.id }) { item ->
                    val siblings = base.inside(item.parent)
                    val index = siblings.indexOf(item)
                    Row(Modifier.fillMaxWidth().animateItem().padding(start = if (query.isBlank()) (20 * base.above(item).size.coerceAtMost(5)).dp else 0.dp), verticalAlignment = Alignment.CenterVertically) {
                        Box(Modifier.weight(1f)) {
                            FolderRow(R.drawable.msg_folders, item.name, item.chats.count(plugins::shows).toString(), picture = item.picture) {
                                edit = FolderEdit(base, item, item.chats)
                            }
                        }
                        fun move(to: Int) { scope.launch { store.apply(base, listOf(if (nestedFolders()) placeFolder(item.id, item.parent, to) else folderAction("move", item.id, index = to))) } }
                        // Moving one makes no sense while others are hidden.
                        if (siblings.size > 1 && query.isBlank()) {
                            TelegramButton(R.drawable.msg_go_up, "Move ${item.name} up", enabled = !store.busy && index > 0) { move(index - 1) }
                            TelegramButton(R.drawable.msg_go_down, "Move ${item.name} down",
                                enabled = !store.busy && index < siblings.lastIndex) { move(index + 1) }
                        }
                    }
                    HorizontalDivider(Modifier.padding(start = 42.dp), thickness = 0.5.dp)
                }
            }
        }
    }
}

@Composable
private fun PluginAppsPanel(store: PluginStore, pictures: Boolean) {
    val list by app.shenzhen.friends.plugin.FriendsHost.list.collectAsState()
    // The friend whose chat carries the app. Null for an app that was connected by its own code.
    fun sender(app: PluginApp): String? {
        if (store.connections.any { it.peerId == app.peerId }) return null
        val name = list?.entries("rows")?.firstOrNull { it.string("conversation_id") == app.peerId }?.string("title")
        return name?.takeIf { it.isNotBlank() && it != app.name && it != app.peerId }
    }
    val scope = rememberCoroutineScope()
    var pending by remember { mutableStateOf<Pair<PluginApp, Boolean>?>(null) }
    var query by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    val context = androidx.compose.ui.platform.LocalContext.current
    var pictured by remember { mutableStateOf<PluginApp?>(null) }
    val choosePicture = rememberPicturePicker { image -> pictured?.let { store.setPicture(it, image) } }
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
        ListSearch(query, store.apps.size, Modifier.padding(horizontal = 6.dp, vertical = 4.dp)) { query = it }
        val shown = store.apps.filter { found(query, it.name, sender(it).orEmpty()) }
        if (shown.isEmpty() && store.apps.isNotEmpty()) NothingFound(Modifier.padding(horizontal = 6.dp))
        shown.forEach { app ->
            Row(Modifier.fillMaxWidth().padding(vertical = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                if (pictures && app.linked) Box(Modifier.padding(start = 6.dp, end = 12.dp)) {
                    ChangeablePicture(app.ownIcon, "Use original picture", !busy, { pictured = app; choosePicture() }, {
                        scope.launch { changePicture(context) { store.setPicture(app, null) } }
                    }) { AppIcon(app.source, app.name, 42.dp, icon = app.icon) }
                }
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
            if (app.linked) TranslateApp(app)
            HorizontalDivider(thickness = 0.5.dp)
        }
    }
}

@Composable
private fun EditFolder(store: FolderStore, edit: FolderEdit, directory: Map<String, JSONObject>,
                       plugins: PluginStore, pictures: Boolean, back: () -> Unit, saved: (ChatFolder?) -> Unit) {
    val scope = rememberCoroutineScope()
    var kept by remember { mutableStateOf(edit.folder) }
    val old = kept
    var name by remember { mutableStateOf(old?.name.orEmpty()) }
    var chats by remember { mutableStateOf(edit.selected) }
    var picture by remember { mutableStateOf<JSONObject?>(null) }
    var saving by remember { mutableStateOf(false) }
    var pictureFailed by remember { mutableStateOf(false) }
    var deleting by remember { mutableStateOf(false) }
    val ready = !store.busy && !saving
    val valid = validGroupTitle(name)
    val changed = name.trim() != old?.name || chats != old.chats
    // A change elsewhere doesn't matter here while this folder is as it was.
    val base = store.state?.takeIf { now -> old == null || now.named(old.id)?.let { it.name == old.name && it.chats == old.chats } == true } ?: edit.base
    // Where these chats don't show while they are in the folder. Null: they show in their tab all the same.
    fun hiddenFrom(chats: Set<String>): String? {
        val top = (old ?: edit.parent)?.let { base.above(it).firstOrNull() ?: it }
        // One with chats stays in its tab, whatever goes into it or out of it.
        val stays = top?.takeIf { folderTabs() && plugins.tabs.isNotEmpty() && it.all.isNotEmpty() }?.let { base.tabOf(it, plugins.tabs) ?: IN_CHATS }
        val said = if (top != null) top.tab ?: stays else edit.tab
        val id = if (said != null) said.takeIf { it in plugins.tabs } else tabOf(top?.all.orEmpty() - old?.chats.orEmpty() + chats, plugins.tabs)
        val app = plugins.apps.firstOrNull { it.id == id }
        val main = "in the main list"
        if (said == null) return app?.let { "under “${it.name}”" } ?: main
        val own = app?.takeIf { chats.isEmpty() || chats.any { chat -> chat.startsWith("${appTab(it.id)}:") } }?.let { "under “${it.name}”" }
        return listOfNotNull(main.takeIf { app == null && chats.isEmpty() || !chats.all(::isAppRef) }, own).joinToString(" or ").ifEmpty { null }
    }
    val stale = !saving && base.revision != store.state?.revision
    fun save() {
        saving = true
        pictureFailed = false
        scope.launch {
            var done = false
            try {
                if (changed) {
                    if (!store.apply(base, editFolder(old, name, chats, edit.parent?.id, edit.tab))) return@launch
                    kept = store.state?.items?.find { if (old == null) base.named(it.id) == null else it.id == old.id }
                }
                // Only a folder that exists can get a picture. If that fails, the page stays with it, for another try.
                val folder = kept
                val chosen = picture
                if (folder != null && chosen != null) store.setPicture(folder.id, chosen)
                done = true
                saved(folder)
            } catch (_: kotlinx.coroutines.TimeoutCancellationException) { pictureFailed = true }
            catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { pictureFailed = true }
            finally { if (!done) saving = false }
        }
    }
    Column(Modifier.fillMaxSize()) {
        Header(if (edit.folder != null) "Edit folder" else if (edit.parent != null) "New folder in ${edit.parent.name}" else "New folder", "${chats.count(plugins::shows)} selected", back) {
            if (edit.folder != null) TelegramButton(R.drawable.msg_delete, "Delete folder", enabled = ready && !stale) { deleting = true }
            TelegramButton(R.drawable.input_done, "Save folder", enabled = (changed || picture != null) && valid && (edit.app == null || chats.isNotEmpty()) && ready && !stale, onClick = ::save)
        }
        Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 6.dp), verticalAlignment = Alignment.CenterVertically) {
            if (pictures) Box(Modifier.padding(end = 12.dp)) {
                val now = old?.let { store.state?.named(it.id) }?.picture.orEmpty()
                val removed = picture?.string("kind") == "none"
                PictureChoice(PictureUse.folder(name.trim()), picture, if (picture == null) now.isNotBlank() else !removed, ready, {
                    picture = it ?: JSONObject().put("kind", "none").takeIf { now.isNotBlank() }
                    pictureFailed = false
                }) { FolderPicture(if (removed) "" else now, it) }
            }
            OutlinedTextField(name, { name = it.take(160) }, Modifier.weight(1f),
                label = { Text("Folder name") }, singleLine = true, enabled = ready, isError = name.isNotEmpty() && !valid)
        }
        val error = when {
            stale -> "Folders changed. Reopen the folder to edit it."
            name.isNotEmpty() && !valid -> "Use 1–80 letters or symbols."
            pictureFailed -> "Couldn’t save the picture. Try again."
            else -> store.failure
        }
        error?.let { Text(it, Modifier.padding(horizontal = 16.dp), color = MaterialTheme.colorScheme.error) }
        Text(if (edit.app != null && chats.isEmpty()) "Choose at least one chat."
            else hiddenFrom(chats)?.let { "Chats in a folder no longer show $it." }.orEmpty(), Modifier.padding(horizontal = 16.dp, vertical = 2.dp),
            fontSize = 14.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
        // Clearing the selection must not drop conversations that aren't listed now.
        val unseen = edit.selected.filterNotTo(linkedSetOf(), plugins::shows)
        val offered = remember(directory, edit) {
            val (own, others) = edit.under?.let { app -> directory.entries.partition { it.key.startsWith("${appTab(app)}:") } } ?: return@remember directory
            (if (edit.app == null) own + others else own).associate { it.key to it.value }
        }
        ChatPicker(offered, chats, Modifier.weight(1f), ready) { chats = it + unseen }
    }
    if (deleting && old != null) AlertDialog(onDismissRequest = { deleting = false }, title = { Text("Delete ${old.name}?") }, text = {
            val alone = store.state?.inside(old.id).orEmpty().isEmpty()
            Text((if (alone) "Its chats stay." else "Its chats and the folders inside stay.") + hiddenFrom(old.chats)?.let {
                " ${if (alone) "They" else "The chats"} show $it again, unless they’re in another folder." }.orEmpty()) },
        dismissButton = { TextButton({ deleting = false }) { Text("Cancel") } },
        confirmButton = { TextButton(enabled = !store.busy, onClick = {
            deleting = false
            scope.launch { if (store.apply(base, listOf(folderAction("delete", old.id)))) saved(null) }
        }) { Text("Delete folder", color = MaterialTheme.colorScheme.error) } })
}

@Composable
internal fun ChatPicker(directory: Map<String, JSONObject>, selected: Set<String>, modifier: Modifier,
                        enabled: Boolean = true, allowed: Set<String> = emptySet(), change: (Set<String>) -> Unit) {
    var query by remember { mutableStateOf("") }
    var selectedOnly by remember { mutableStateOf(false) }
    val matches = remember(query, directory) {
        directory.filterValues { found(query, it.string("title")) }
    }
    val visible = remember(matches, selectedOnly, selected, allowed) {
        matches.filterKeys { !selectedOnly || it in selected || it in allowed }.entries.toList()
    }
    Column(modifier.fillMaxWidth()) {
        Row(Modifier.padding(horizontal = 14.dp, vertical = 4.dp), verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            ListSearch(query, directory.size, Modifier.weight(1f), "Search chats") { query = it }
            FilterChip(selectedOnly, { selectedOnly = !selectedOnly }, label = { Text("Selected") })
        }
        Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp), horizontalArrangement = Arrangement.SpaceBetween) {
            TextButton({ change(selected + (matches.keys - allowed)) }, enabled = enabled && matches.isNotEmpty() && !selectedOnly) {
                Text(if (query.isBlank()) "Select all" else "Select matches")
            }
            TextButton({ change(emptySet()) }, enabled = enabled && selected.isNotEmpty()) { Text("Clear selection") }
        }
        LazyColumn(Modifier.weight(1f)) {
            if (visible.isEmpty()) item { NothingFound(Modifier.padding(horizontal = 16.dp)) }
            items(visible, key = { it.key }) { (ref, row) ->
                val before = ref in allowed
                val checked = before || ref in selected
                Row(Modifier.fillMaxWidth().toggleable(checked, enabled && !before, Role.Checkbox) { change(selected.toggleChat(ref)) }
                    .padding(horizontal = 16.dp, vertical = 7.dp), verticalAlignment = Alignment.CenterVertically) {
                    ChatAvatar(row, 44.dp)
                    Column(Modifier.weight(1f).padding(horizontal = 12.dp)) {
                        Text(row.string("title"), fontSize = 16.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        if (before) Text("Already allowed", color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 13.sp)
                    }
                    Checkbox(checked, null, enabled = !before)
                }
            }
        }
    }
}
