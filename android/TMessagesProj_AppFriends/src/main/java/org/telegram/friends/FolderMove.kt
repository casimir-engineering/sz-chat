package org.telegram.friends

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.launch
import org.json.JSONObject

/**
 * Puts [folders], and [chats] selected with them, into another folder. All of them are in [from] now, or in the main
 * list. A tap on a place moves them there. Places that can't be are missing.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun FolderMover(store: FolderStore, folders: List<ChatFolder>, chats: Set<String>, from: ChatFolder?,
                         close: () -> Unit, done: (FolderChange) -> Unit) {
    val state = store.state ?: return
    val scope = rememberCoroutineScope()
    val colors = MaterialTheme.colorScheme
    var query by remember { mutableStateOf("") }
    var tried by remember { mutableStateOf(false) }
    var naming by remember { mutableStateOf(false) }
    val closed = folders.flatMapTo(mutableSetOf()) { state.within(it.id) }.apply { from?.let { add(it.id) } }
    val shown = state.items.filter { it.id !in closed && found(query, it.name) }
    val typed = query.trim().takeIf { shown.isEmpty() && validGroupTitle(it) && state.items.none { folder -> folder.name.equals(it, ignoreCase = true) } }
    val outermost = from?.let { state.above(it).firstOrNull() ?: it }

    /** Into [target], or out of all folders. A new folder is made where they are now, with [name]. */
    suspend fun move(target: ChatFolder?, name: String? = null, picture: JSONObject? = null): Boolean {
        val before = store.state ?: return false
        tried = true
        if (name != null && !store.apply(before, listOf(folderAction("create", name = name, parent = from?.id)))) return false
        val made = if (name == null) null else store.state?.items?.find { before.named(it.id) == null } ?: return false
        // Before the move: with it the selection ends, and this page with that.
        if (made != null && picture != null) try { store.setPicture(made.id, picture) } catch (e: Exception) {
            if (e is kotlinx.coroutines.CancellationException && e !is kotlinx.coroutines.TimeoutCancellationException) throw e
            // As if nothing had been done, for another try with the same name and picture.
            store.state?.let { store.apply(it, listOf(folderAction("delete", made.id))) }
            throw e
        }
        val base = store.state ?: return false
        val into = made ?: target
        val siblings = before.inside(from?.id).map { it.id }
        val added = into?.let { chats - it.chats }.orEmpty()
        val taken = from?.let { chats.intersect(it.chats) }.orEmpty()
        val moved = store.apply(base, buildList {
            folders.forEach { add(placeFolder(it.id, into?.id)) }
            if (into != null && added.isNotEmpty()) add(folderAction("add", into.id, added))
            if (from != null && taken.isNotEmpty()) add(folderAction("remove", from.id, taken))
        })
        if (!moved) return false
        done(FolderChange(if (into != null) "Moved to “${into.name}”" else "Moved out of “${outermost?.name}”") {
            val now = store.state
            now != null && store.apply(now, buildList {
                folders.filter { now.named(it.id) != null }.sortedBy { siblings.indexOf(it.id) }
                    .forEach { add(placeFolder(it.id, from?.id?.takeIf { id -> now.named(id) != null }, siblings.indexOf(it.id))) }
                if (from != null && now.named(from.id) != null && taken.isNotEmpty()) add(folderAction("add", from.id, taken))
                if (into != null && now.named(into.id) != null) {
                    if (made != null) add(folderAction("delete", into.id))
                    else if (added.isNotEmpty()) add(folderAction("remove", into.id, added))
                }
            })
        })
        return true
    }

    ModalBottomSheet(onDismissRequest = close, sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = colors.surface) {
        Column(Modifier.fillMaxWidth().imePadding()) {
            Column(Modifier.fillMaxWidth().padding(horizontal = 20.dp)) {
                Text("Move to folder", fontSize = 20.sp, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
                val parts = listOfNotNull(folders.singleOrNull()?.name ?: "${folders.size} folders",
                    when (chats.size) { 0 -> null; 1 -> "1 chat"; else -> "${chats.size} chats" })
                Text(parts.joinToString(", "), fontSize = 14.sp, color = colors.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
            ListSearch(query, SEARCH_FROM, Modifier.padding(horizontal = 16.dp, vertical = 6.dp), "Search folders") { query = it }
            if (tried && !naming) store.failure?.let {
                Text(it, Modifier.padding(horizontal = 20.dp, vertical = 4.dp).semantics { liveRegion = LiveRegionMode.Polite }, color = colors.error)
            }
            var highest by remember { mutableIntStateOf(0) }
            LazyColumn(Modifier.weight(1f, fill = false).heightIn(min = with(LocalDensity.current) { highest.toDp() })
                .onSizeChanged { if (it.height > highest) highest = it.height }, contentPadding = PaddingValues(bottom = 16.dp)) {
                item(key = "new") {
                    SheetAction(R.drawable.msg_addfolder, if (typed == null) "New folder" else "New folder “$typed”", !store.busy) {
                        if (typed == null) naming = true else scope.launch { move(null, typed) }
                    }
                }
                if (outermost != null && query.isBlank()) item(key = "out") {
                    SheetAction(R.drawable.msg_removefolder, "Out of “${outermost.name}”", !store.busy) { scope.launch { move(null) } }
                }
                items(shown, key = { it.id }) { folder ->
                    Row(Modifier.fillMaxWidth().clickable(enabled = !store.busy, role = Role.Button) { scope.launch { move(folder) } }
                        .heightIn(min = 60.dp).padding(horizontal = 20.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                        FolderLine(folder, state.path(folder))
                    }
                }
            }
        }
    }
    if (naming) NameFolder(store, "New folder", "", null, "Create", { naming = false }) { name, picture -> move(null, name, picture) }
}
