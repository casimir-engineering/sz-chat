package org.telegram.friends

import android.widget.Toast
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.lifecycleScope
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
 * with [chats] among it, only what fits both is there. They are in the folder [from], or in the list of a tab. [done] ends the selection.
 */
@Composable
internal fun FolderTools(store: FolderStore, library: ChatLibrary, folders: List<ChatFolder>, keys: Set<String>,
                         chats: Set<String>, from: ChatFolder?, plugins: PluginStore, inbox: JSONObject?, done: () -> Unit) {
    val only = folders.singleOrNull()?.takeIf { keys.size == 1 }
    var more by remember { mutableStateOf(false) }
    var renaming by remember { mutableStateOf<ChatFolder?>(null) }
    var pictured by remember { mutableStateOf<ChatFolder?>(null) }
    var deleting by remember { mutableStateOf(emptyList<ChatFolder>()) }
    var moving by remember { mutableStateOf(false) }
    val mute = rememberFolderMute(store, inbox, done)
    if (nestedFolders()) TelegramButton(R.drawable.msg_addfolder, "Move to folder", enabled = !store.busy) { moving = true }
    if (moving) FolderMover(store, folders, chats, from, plugins, { moving = false }) { change ->
        moving = false
        store.changed = change
        done()
    }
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
                if (folderMutes()) mute.Item(only) { more = false }
                MenuAction(R.drawable.msg_edit, "Rename") { more = false; renaming = only }
                if (FriendsHost.list.collectAsState().value?.opt("folders_revision") != null)
                    MenuAction(R.drawable.msg_gallery, "Change picture") { more = false; pictured = only }
            }
        }
    }
    renaming?.let { folder -> NameFolder(store, "Rename folder", folder.name, folder, "Rename", { renaming = null }) { name, _ ->
        val base = store.state
        (name == folder.name || base != null && store.apply(base, listOf(folderAction("rename", folder.id, name = name)))).also { if (it) done() }
    } }
    pictured?.let { folder ->
        var saved by remember { mutableStateOf(false) }
        PictureSheet(PictureUse.folder(folder.name), folder.picture.isNotBlank(), { pictured = null; if (saved) done() }, {
            store.setPicture(folder.id, it)
            saved = true
        }) { FolderPicture(folder.picture, it) }
    }
    if (deleting.isNotEmpty()) DeleteFolders(store, library, deleting, { deleting = emptyList() }, done)
}

/** Muting a folder from a menu, with what it asks. [done]: something was changed. */
internal class FolderMute(private val store: FolderStore, private val inbox: () -> JSONObject?, private val done: () -> Unit) {
    private var muting by mutableStateOf<ChatFolder?>(null)
    /** The question waits while the chats are chosen that notify all the same. */
    private var choosing by mutableStateOf(false)
    /** A folder that is only quiet with the one around it, and that one. */
    private var within by mutableStateOf<Pair<ChatFolder, ChatFolder>?>(null)

    @Composable
    fun Item(folder: ChatFolder, close: () -> Unit) {
        val change = changing()
        val around = store.state?.named(folder.mutedIn)
        when {
            around != null -> MenuAction(R.drawable.msg_mute, "Muted with “${around.name}”") { close(); within = folder to around }
            folder.muted -> MenuAction(R.drawable.msg_notifications, "Unmute") { close(); change(folder, false, null) }
            else -> MenuAction(R.drawable.msg_mute, "Mute") { close(); muting = folder }
        }
    }

    @Composable
    private fun changing(): (ChatFolder, Boolean, Long?) -> Unit {
        val scope = LocalLifecycleOwner.current.lifecycleScope
        val context = LocalContext.current
        return { folder, muted, until ->
            scope.launch {
                try {
                    store.mute(folder.id, muted, until)
                    done()
                } catch (cancel: CancellationException) { throw cancel }
                catch (_: Exception) {
                    Toast.makeText(context, "Couldn’t ${if (muted) "mute" else "unmute"} this folder. Try again.", Toast.LENGTH_SHORT).show()
                }
            }
        }
    }

    @Composable
    fun Asks() {
        val change = changing()
        muting?.let { folder ->
            val base = store.state
            val rows = inbox()?.entries("rows").orEmpty()
            val heard = remember(folder, base, rows) { base?.heardIn(folder, rows) ?: 0 }
            val chats = remember(folder, rows) { rows.filter { it.has("muted") && !incomingRequest(it) && runCatching { chatRef(it) }.getOrNull() in folder.all } }
            if (choosing) AlwaysChats(folder.name, chats) { choosing = false }
            else MuteChoices({ muting = null }, "Mute “${folder.name}”", listOfNotNull(
                "This includes the folders inside it.".takeIf { base?.inside(folder.id).orEmpty().isNotEmpty() }, "Chats you add later are muted too.",
                when (heard) {
                    0 -> null
                    1 -> "1 of its chats will still notify you, because it is also in a folder that isn’t muted or is set to always notify."
                    else -> "$heard of its chats will still notify you, because they are also in a folder that isn’t muted or are set to always notify."
                }).joinToString(" "), {
                    if (chats.isNotEmpty() && notifiesAhead()) ChatOption(R.drawable.msg_notifications, "Chats that always notify") { choosing = true }
                }) { until ->
                muting = null
                change(folder, true, until)
            }
        }
        within?.let { (folder, around) ->
            AlertDialog(onDismissRequest = { within = null }, title = { Text("Unmute “${around.name}”?") },
                text = { Text("“${folder.name}” is in it and is muted with it.") },
                dismissButton = { TextButton({ within = null }) { Text("Cancel") } },
                confirmButton = { TextButton({ within = null; change(around, false, null) }) { Text("Unmute") } })
        }
    }
}

@Composable
internal fun rememberFolderMute(store: FolderStore, inbox: JSONObject?, done: () -> Unit): FolderMute {
    val now by rememberUpdatedState(done)
    val chats by rememberUpdatedState(inbox)
    return remember(store) { FolderMute(store, { chats }) { now() } }.also { it.Asks() }
}

/** The menu on the page of a folder. */
@Composable
internal fun FolderMenu(store: FolderStore, base: Folders, folder: ChatFolder, inbox: JSONObject?, edit: () -> Unit) {
    var open by remember { mutableStateOf(false) }
    val mute = rememberFolderMute(store, inbox) { }
    Box {
        TelegramButton(R.drawable.ic_ab_other, "More options") { open = true }
        DropdownMenu(open, { open = false }, shape = MaterialTheme.shapes.large, containerColor = MaterialTheme.colorScheme.surface) {
            mute.Item(base.named(folder.id) ?: folder) { open = false }
            MenuAction(R.drawable.msg_edit, "Edit folders") { open = false; edit() }
        }
    }
}

/** Asks for a name that no other folder has than [own], and for a picture. [save] says whether it worked, and throws if the picture didn't. */
@Composable
internal fun NameFolder(store: FolderStore, title: String, before: String, own: ChatFolder?, button: String, close: () -> Unit, save: suspend (String, JSONObject?) -> Boolean) {
    val scope = rememberCoroutineScope()
    val focus = remember { FocusRequester() }
    var name by remember { mutableStateOf(before) }
    var tried by remember { mutableStateOf(false) }
    var picture by remember { mutableStateOf<JSONObject?>(null) }
    var saving by remember { mutableStateOf(false) }
    var pictureFailed by remember { mutableStateOf(false) }
    // What has begun is not left halfway.
    val leave = { if (!saving) close() }
    val pictures = FriendsHost.list.collectAsState().value?.opt("folders_revision") != null
    val valid = validGroupTitle(name)
    // While it is being saved, the new folder is there already, with this very name.
    val taken = !saving && store.state?.items.orEmpty().any { it.id != own?.id && it.name.equals(name.trim(), ignoreCase = true) }
    LaunchedEffect(Unit) { focus.requestFocus() }
    AlertDialog(onDismissRequest = leave, title = { Text(title) }, text = {
        Column {
            Row(verticalAlignment = Alignment.CenterVertically) {
                if (pictures) Box(Modifier.padding(end = 12.dp)) {
                    val now = own?.picture.orEmpty()
                    val removed = picture?.string("kind") == "none"
                    PictureChoice(PictureUse.folder(name.trim()), picture, if (picture == null) now.isNotBlank() else !removed, !saving && !store.busy, {
                        picture = it ?: JSONObject().put("kind", "none").takeIf { now.isNotBlank() }
                        pictureFailed = false
                    }) { FolderPicture(if (removed) "" else now, it) }
                }
                OutlinedTextField(name, { name = it.take(160) }, Modifier.weight(1f).focusRequester(focus),
                    label = { Text("Folder name") }, singleLine = true, enabled = !saving && !store.busy, isError = taken || name.isNotEmpty() && !valid)
            }
            val problem = when {
                taken -> "You already have a folder with this name."
                name.isNotEmpty() && !valid -> "Use 1–80 letters or symbols."
                pictureFailed -> "Couldn’t save the picture. Try again."
                tried -> store.failure
                else -> null
            }
            problem?.let { Text(it, Modifier.padding(top = 6.dp), color = MaterialTheme.colorScheme.error) }
        }
    }, dismissButton = { TextButton(leave, enabled = !saving) { Text("Cancel") } }, confirmButton = {
        TextButton(enabled = valid && !taken && !saving && !store.busy, onClick = {
            tried = true
            saving = true
            pictureFailed = false
            scope.launch {
                try {
                    // The page can be gone once the name is saved, so a folder that is there gets its picture first.
                    val chosen = picture
                    if (own != null && chosen != null) store.setPicture(own.id, chosen)
                    if (save(name.trim(), chosen)) close()
                } catch (_: kotlinx.coroutines.TimeoutCancellationException) { pictureFailed = true }
                catch (cancel: CancellationException) { throw cancel }
                catch (_: Exception) { pictureFailed = true }
                finally { saving = false }
            }
        }) { Text(button) }
    })
}

@Composable
internal fun DeleteFolders(store: FolderStore, library: ChatLibrary, folders: List<ChatFolder>, close: () -> Unit, done: () -> Unit) {
    val scope = rememberCoroutineScope()
    var tried by remember { mutableStateOf(false) }
    val only = folders.singleOrNull()
    fun delete() {
        val base = store.state ?: return
        tried = true
        scope.launch {
            val pins = library.state.pins
            val gone = base.items.withIndex().filter { (_, item) -> folders.any { it.id == item.id } }
                .map { (place, item) -> Gone(item, place, if (nestedFolders()) null else keptPicture(item)) }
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
                val filled = folders.any { store.state?.inside(it.id).orEmpty().isNotEmpty() }
                Text("${if (only != null) "Its" else "Their"} chats ${if (filled) "and the folders inside " else ""}won’t be deleted.")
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
    if (nestedFolders()) {
        // The same folders, with all that was in them.
        if (!store.apply(base, gone.asReversed().map { folderAction("restore", it.folder.id) })) return false
        val back = gone.map { folderKey(it.folder.id) }.filter { it in pins }
        if (back.isNotEmpty()) library.state.let { now ->
            library.update(now.copy(pins = (now.pins + back).distinct().sortedBy { pins.indexOf(it) }))
        }
        return true
    }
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
