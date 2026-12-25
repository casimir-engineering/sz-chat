package org.telegram.friends

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.unit.dp
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.io.File

/** A folder among the pins and the selected rows of the chat list. */
internal fun folderKey(id: String) = "folder/$id"

/**
 * What can be done with the selected [folders], in the place where chats have it. [keys] is all that is selected:
 * with chats among it, only what fits both is there. [done] ends the selection.
 */
@Composable
internal fun FolderTools(store: FolderStore, library: ChatLibrary, folders: List<ChatFolder>, keys: Set<String>, done: () -> Unit) {
    val only = folders.singleOrNull()?.takeIf { keys.size == 1 }
    var more by remember { mutableStateOf(false) }
    var renaming by remember { mutableStateOf<ChatFolder?>(null) }
    var pictured by remember { mutableStateOf<ChatFolder?>(null) }
    var deleting by remember { mutableStateOf(emptyList<ChatFolder>()) }
    if (keys.size == folders.size) TelegramButton(R.drawable.msg_delete, if (only != null) "Delete folder" else "Delete folders", enabled = !store.busy) { deleting = folders }
    Box {
        TelegramButton(R.drawable.ic_ab_other, "More options") { more = true }
        DropdownMenu(more, { more = false }, shape = MaterialTheme.shapes.large, containerColor = MaterialTheme.colorScheme.surface) {
            if (library.loaded) {
                val pinned = keys.all { it in library.state.pins }
                MenuAction(if (pinned) R.drawable.msg_unpin else R.drawable.msg_pin, if (pinned) "Unpin" else "Pin to top") {
                    more = false
                    library.update(library.state.batch(keys, pin = !pinned))
                    done()
                }
            }
            if (only != null) {
                MenuAction(R.drawable.msg_edit, "Rename") { more = false; renaming = only }
                if (FriendsHost.list.collectAsState().value?.opt("folders_revision") != null)
                    MenuAction(R.drawable.msg_gallery, "Change picture") { more = false; pictured = only }
            }
        }
    }
    renaming?.let { folder -> RenameFolder(store, folder, { renaming = null }, done) }
    pictured?.let { folder ->
        var saved by remember { mutableStateOf(false) }
        PictureSheet(folder.name, folder.picture.isNotBlank(), { pictured = null; if (saved) done() }, {
            store.setPicture(folder.id, it)
            saved = true
        }) { FolderPicture(folder.picture, it) }
    }
    if (deleting.isNotEmpty()) DeleteFolders(store, library, deleting, { deleting = emptyList() }, done)
}

@Composable
private fun RenameFolder(store: FolderStore, folder: ChatFolder, close: () -> Unit, done: () -> Unit) {
    val scope = rememberCoroutineScope()
    val focus = remember { FocusRequester() }
    var name by remember { mutableStateOf(folder.name) }
    var tried by remember { mutableStateOf(false) }
    val valid = validGroupTitle(name)
    val taken = store.state?.items.orEmpty().any { it.id != folder.id && it.name.equals(name.trim(), ignoreCase = true) }
    LaunchedEffect(Unit) { focus.requestFocus() }
    AlertDialog(onDismissRequest = close, title = { Text("Rename folder") }, text = {
        Column {
            OutlinedTextField(name, { name = it.take(160) }, Modifier.fillMaxWidth().focusRequester(focus),
                label = { Text("Folder name") }, singleLine = true, enabled = !store.busy, isError = taken || name.isNotEmpty() && !valid)
            val problem = when {
                taken -> "You already have a folder with this name."
                name.isNotEmpty() && !valid -> "Use 1–80 letters or symbols."
                tried -> store.failure
                else -> null
            }
            problem?.let { Text(it, Modifier.padding(top = 6.dp), color = MaterialTheme.colorScheme.error) }
        }
    }, dismissButton = { TextButton(close) { Text("Cancel") } }, confirmButton = {
        TextButton(enabled = valid && !taken && !store.busy, onClick = {
            val base = store.state
            if (name.trim() == folder.name || base == null) close() else {
                tried = true
                scope.launch { if (store.apply(base, listOf(folderAction("rename", folder.id, name = name)))) { close(); done() } }
            }
        }) { Text("Rename") }
    })
}

@Composable
private fun DeleteFolders(store: FolderStore, library: ChatLibrary, folders: List<ChatFolder>, close: () -> Unit, done: () -> Unit) {
    val scope = rememberCoroutineScope()
    var tried by remember { mutableStateOf(false) }
    val only = folders.singleOrNull()
    fun delete() {
        val base = store.state ?: return
        tried = true
        scope.launch {
            val pins = library.state.pins
            val gone = base.items.withIndex().filter { (_, item) -> folders.any { it.id == item.id } }
                .map { (place, item) -> Gone(item, place, keptPicture(item)) }
            if (!store.apply(base, gone.map { folderAction("delete", it.folder.id) })) return@launch
            library.update(library.state.batch(gone.mapTo(linkedSetOf()) { folderKey(it.folder.id) }, pin = false))
            store.changed = FolderChange(if (only != null) "Folder “${only.name}” deleted" else "${gone.size} folders deleted") {
                bringBack(store, library, gone, pins)
            }
            close()
            done()
        }
    }
    AlertDialog(onDismissRequest = close,
        title = { Text(if (only != null) "Delete folder “${only.name}”?" else "Delete ${folders.size} folders?") },
        text = {
            Column {
                Text(if (only != null) "Its chats won’t be deleted." else "Their chats won’t be deleted.")
                if (tried) store.failure?.let { Text(it, Modifier.padding(top = 6.dp), color = MaterialTheme.colorScheme.error) }
            }
        },
        dismissButton = { TextButton(close) { Text("Cancel") } },
        confirmButton = { TextButton(::delete, enabled = !store.busy) { Text("Delete", color = MaterialTheme.colorScheme.error) } })
}

private class Gone(val folder: ChatFolder, val place: Int, val picture: JSONObject?)

/** Its picture, whose file goes with the folder. */
private suspend fun keptPicture(folder: ChatFolder): JSONObject? = if (folder.picture.isBlank()) null else withContext(Dispatchers.IO) {
    runCatching { File(folder.picture).readBytes() }.getOrNull()?.let {
        JSONObject().put("kind", "image").put("data_base64", android.util.Base64.encodeToString(it, android.util.Base64.NO_WRAP))
    }
}

/** Makes deleted folders again, with their chats, their places, their pictures and their pins as in [pins]. */
private suspend fun bringBack(store: FolderStore, library: ChatLibrary, gone: List<Gone>, pins: List<String>): Boolean {
    val base = store.state ?: return false
    if (!store.apply(base, gone.map { folderAction("create", name = it.folder.name, chats = it.folder.chats) })) return false
    val made = store.state ?: return false
    val new = gone.associateWith { old -> made.items.find { base.named(it.id) == null && it.name == old.folder.name.trim() } }
    val keys = new.entries.mapNotNull { (old, now) -> now?.let { folderKey(old.folder.id) to folderKey(it.id) } }.toMap()
    val order = pins.map { keys[it] ?: it }
    val back = order.filter { it in keys.values }
    if (back.isNotEmpty()) library.state.let { now ->
        library.update(now.copy(pins = (now.pins + back).distinct().sortedBy { order.indexOf(it) }))
    }
    // The folders are back. If a place or a picture fails now, making them once more would only give a second one.
    try {
        store.apply(made, new.entries.mapNotNull { (old, now) -> now?.let { folderAction("move", it.id, index = old.place) } })
        for ((old, now) in new) if (now != null && old.picture != null) store.setPicture(now.id, old.picture)
    } catch (cancel: CancellationException) { throw cancel } catch (_: Exception) { }
    return true
}
