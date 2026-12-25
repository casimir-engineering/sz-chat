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
                         open: () -> Unit, back: () -> Unit, plugins: PluginStore, library: ChatLibrary, shared: Boolean = false, only: String? = null) {
    val scope = rememberCoroutineScope()
    val base = store.state
    if (base == null) {
        Column { Header("Chat folders", back = back)
            store.failure?.let { TextButton({ scope.launch { store.load() } }) { Text("Retry loading folders") } }
        }
        return
    }
    val tree = rememberFolderTree(store, plugins)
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
        } else FolderTreePage(tree, plugins, library, directory, back, { edit = FolderEdit(store.state ?: base, it, it.chats) }) { parent ->
            parent?.let { tree.open(it.id, true) }
            edit = FolderEdit(store.state ?: base, null, emptySet(), parent, tab = IN_CHATS.takeIf { parent == null && folderTabs() && plugins.tabs.isNotEmpty() })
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
