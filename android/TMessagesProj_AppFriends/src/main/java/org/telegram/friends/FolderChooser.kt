package org.telegram.friends

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.selection.triStateToggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.launch
import org.json.JSONObject

/** What was just done with folders, in words, and how to take it back. [waits]: taking it back waits until the library has time. */
internal class FolderChange(val text: String, val waits: Boolean = false, val undo: suspend () -> Boolean)

/** Which of [chats] are in this folder: all, some or none. */
internal fun ChatFolder.holds(chats: Set<String>) = when (this.chats.count(chats::contains)) {
    0 -> ToggleableState.Off
    chats.size -> ToggleableState.On
    else -> ToggleableState.Indeterminate
}

/**
 * Puts [chats] into folders and takes them out. Nothing changes before Done, or before a new folder is made.
 * [label] says which chats these are, and [shows] which chats of a folder can be seen now. A new folder is made in [open],
 * or in [tab].
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun FolderChooser(store: FolderStore, chats: Set<String>, label: String, open: ChatFolder?, tab: String?, shows: (String) -> Boolean,
                           close: () -> Unit, create: () -> Unit, done: (FolderChange?) -> Unit) {
    val state = store.state ?: return
    val folders = state.items
    val scope = rememberCoroutineScope()
    val colors = MaterialTheme.colorScheme
    var query by remember { mutableStateOf("") }
    // Folders that shall hold all the chats (true) or none of them (false).
    var wanted by remember { mutableStateOf(emptyMap<String, Boolean>()) }
    var tried by remember { mutableStateOf(false) }
    val shown = folders.filter { found(query, it.name) }
    val typed = query.trim().takeIf { shown.isEmpty() && validGroupTitle(it) }

    fun save(name: String? = null, then: () -> Unit = {}) {
        val base = store.state ?: return
        val put = mutableListOf<String>()
        val taken = mutableListOf<String>()
        val undo = mutableListOf<JSONObject>()
        val actions = mutableListOf<JSONObject>()
        for (folder in base.items) when (wanted[folder.id]) {
            true -> (chats - folder.chats).takeIf { it.isNotEmpty() }?.let {
                actions += folderAction("add", folder.id, it)
                undo += folderAction("remove", folder.id, it)
                put += folder.name
            }
            false -> chats.intersect(folder.chats).takeIf { it.isNotEmpty() }?.let {
                actions += folderAction("remove", folder.id, it)
                undo += folderAction("add", folder.id, it)
                taken += folder.name
            }
            null -> Unit
        }
        if (name != null) {
            actions += folderAction("create", name = name, chats = chats, parent = open?.id, tab = tab)
            put += name
        }
        if (actions.isEmpty()) {
            done(null)
            then()
            return
        }
        tried = true
        scope.launch {
            if (!store.apply(base, actions)) return@launch
            if (name != null) store.state?.items?.find { base.named(it.id) == null }?.let { undo += folderAction("delete", it.id) }
            done(FolderChange(when {
                taken.isEmpty() -> if (put.size == 1) "Added to “${put[0]}”" else "Added to ${put.size} folders"
                put.isEmpty() -> if (taken.size == 1) "Removed from “${taken[0]}”" else "Removed from ${taken.size} folders"
                else -> "Folders changed"
            }) {
                val now = store.state
                val left = undo.filter { now?.named(it.string("folder_id")) != null }
                now != null && (left.isEmpty() || store.apply(now, left))
            })
            then()
        }
    }

    ModalBottomSheet(onDismissRequest = close, sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = colors.surface) {
        Column(Modifier.fillMaxWidth().imePadding()) {
            Row(Modifier.fillMaxWidth().padding(start = 20.dp, end = 10.dp), verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f).padding(end = 8.dp)) {
                    Text("Add to folder", fontSize = 20.sp, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Text(label, fontSize = 14.sp, color = colors.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
                TextButton({ save() }, enabled = !store.busy) { Text("Done", fontSize = 16.sp, fontWeight = FontWeight.SemiBold) }
            }
            ListSearch(query, SEARCH_FROM, Modifier.padding(horizontal = 16.dp, vertical = 6.dp), "Search folders") { query = it }
            if (tried) store.failure?.let {
                Text(it, Modifier.padding(horizontal = 20.dp, vertical = 4.dp).semantics { liveRegion = LiveRegionMode.Polite }, color = colors.error)
            }
            // The sheet stays as high as it was while a search hides folders.
            var highest by remember { mutableIntStateOf(0) }
            LazyColumn(Modifier.weight(1f, fill = false).heightIn(min = with(LocalDensity.current) { highest.toDp() })
                .onSizeChanged { if (it.height > highest) highest = it.height }, contentPadding = PaddingValues(bottom = 16.dp)) {
                item(key = "new") {
                    SheetAction(R.drawable.folder_new, if (typed == null) "New folder" else "New folder “$typed”", !store.busy) {
                        if (typed != null) save(typed) else if (wanted.isEmpty()) create() else save(then = create)
                    }
                }
                items(shown, key = { it.id }) { folder ->
                    val before = folder.holds(chats)
                    val now = when (wanted[folder.id]) {
                        true -> ToggleableState.On
                        false -> ToggleableState.Off
                        null -> before
                    }
                    Row(Modifier.fillMaxWidth().triStateToggleable(now, !store.busy, Role.Checkbox) {
                        val next = now != ToggleableState.On
                        wanted = if (before == (if (next) ToggleableState.On else ToggleableState.Off)) wanted - folder.id
                            else wanted + (folder.id to next)
                    }.heightIn(min = 60.dp).padding(horizontal = 20.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                        val count = folder.chats.count(shows)
                        FolderLine(folder, listOf(state.path(folder), when (count) { 0 -> "No chats"; 1 -> "1 chat"; else -> "$count chats" })
                            .filter { it.isNotEmpty() }.joinToString(" · "))
                        TriStateCheckbox(now, null)
                    }
                }
            }
        }
    }
}

/** A first line of such a sheet, for something else than one of the folders. */
@Composable
internal fun SheetAction(icon: Int, label: String, enabled: Boolean, action: () -> Unit) {
    val tint = MaterialTheme.colorScheme.primary
    Row(Modifier.fillMaxWidth().clickable(enabled = enabled, role = Role.Button, onClick = action)
        .heightIn(min = 60.dp).padding(horizontal = 20.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.size(42.dp).background(tint.copy(alpha = .14f), CircleShape), Alignment.Center) {
            Icon(painterResource(icon), null, Modifier.size(22.dp), tint = tint)
        }
        Text(label, Modifier.weight(1f).padding(horizontal = 14.dp), color = tint, fontSize = 16.sp,
            fontWeight = FontWeight.Medium, maxLines = 2, overflow = TextOverflow.Ellipsis)
    }
}

/** A folder in such a sheet: its picture, its name and [detail] below it. */
@Composable
internal fun RowScope.FolderLine(folder: ChatFolder, detail: String) {
    FolderPicture(folder.picture, 42.dp, badge = true)
    Column(Modifier.weight(1f).padding(horizontal = 14.dp)) {
        Text(folder.name, Modifier.folderName(folder.name), fontSize = 16.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
        if (detail.isNotEmpty()) Text(detail, fontSize = 14.sp, color = MaterialTheme.colorScheme.onSurfaceVariant,
            maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

/** What was just done with folders, for a few seconds, with Undo. */
@Composable
internal fun FolderChangeBar(store: FolderStore, modifier: Modifier) {
    val change = store.changed ?: return
    val scope = rememberCoroutineScope()
    val context = androidx.compose.ui.platform.LocalContext.current
    var undoing by remember(change) { mutableStateOf(false) }
    LaunchedEffect(change) {
        kotlinx.coroutines.delay(5000)
        // An Undo that is on its way is not cut off.
        while (undoing) kotlinx.coroutines.delay(100)
        if (store.changed === change) store.changed = null
    }
    Snackbar(modifier, action = {
        TextButton(enabled = (change.waits || !store.busy) && !undoing, onClick = {
            undoing = true
            scope.launch {
                val undone = try { change.undo() } finally { undoing = false }
                if (undone) store.changed = null
                else android.widget.Toast.makeText(context, "Couldn’t undo. Try again.", android.widget.Toast.LENGTH_SHORT).show()
            }
        }) { Text("Undo", color = MaterialTheme.colorScheme.inversePrimary) }
    }) { Text(change.text, Modifier.semantics { liveRegion = LiveRegionMode.Polite }, maxLines = 2, overflow = TextOverflow.Ellipsis) }
}
