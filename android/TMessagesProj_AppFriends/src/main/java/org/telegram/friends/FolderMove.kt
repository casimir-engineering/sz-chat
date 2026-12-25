package org.telegram.friends

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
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
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.launch
import org.json.JSONObject

/**
 * Puts [folders], and [chats] selected with them, into another folder, or folders alone into another tab. All of them
 * are in [from] now, or in the list of a tab. A tap on a place moves them there. Places that can't be are missing.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun FolderMover(store: FolderStore, folders: List<ChatFolder>, chats: Set<String>, from: ChatFolder?, plugins: PluginStore,
                         close: () -> Unit, done: (FolderChange) -> Unit) {
    val state = store.state ?: return
    val scope = rememberCoroutineScope()
    val colors = MaterialTheme.colorScheme
    var query by remember { mutableStateOf("") }
    var tried by remember { mutableStateOf(false) }
    var naming by remember { mutableStateOf(false) }
    val closed = folders.flatMapTo(mutableSetOf()) { state.within(it.id) }.apply { from?.let { add(it.id) } }
    val shown = state.items.filter { it.id !in closed && found(query, it.name) }
    // The tab that they are in now. A chat can't be put into another one.
    val here = folders.firstOrNull()?.let { state.tabOf(it, plugins.tabs) }
    val choice = folderTabs() && plugins.tabs.isNotEmpty()
    val tabs = if (!choice || chats.isNotEmpty()) emptyList() else (listOf(null) + plugins.apps.filter { it.linked })
        .filter { (from != null || it?.id != here) && found(query, it?.name ?: "Chats") }
    val typed = query.trim().takeIf { shown.isEmpty() && tabs.isEmpty() && validGroupTitle(it) && state.items.none { folder -> folder.name.equals(it, ignoreCase = true) } }
    val outermost = from?.let { state.above(it).firstOrNull() ?: it }

    /** Into [target], or out of all folders, there into [tab], which is called [place]. A new folder is made where they are now, with [name]. */
    suspend fun move(target: ChatFolder?, name: String? = null, picture: JSONObject? = null, tab: String? = null, place: String? = null): Boolean {
        val before = store.state ?: return false
        tried = true
        val now = if (choice) here ?: IN_CHATS else null
        if (name != null && !store.apply(before, listOf(folderAction("create", name = name, parent = from?.id, tab = now)))) return false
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
            folders.forEach { add(placeFolder(it.id, into?.id, tab = tab ?: now)) }
            if (into != null && added.isNotEmpty()) add(folderAction("add", into.id, added))
            if (from != null && taken.isNotEmpty()) add(folderAction("remove", from.id, taken))
        })
        if (!moved) return false
        done(FolderChange((into?.name ?: place)?.let { "Moved to “$it”" } ?: "Moved out of “${outermost?.name}”") {
            val then = store.state
            then != null && store.apply(then, buildList {
                // Out of a folder again, it is where it was without a word. Out of a tab, that has to be said.
                folders.filter { then.named(it.id) != null }.sortedBy { siblings.indexOf(it.id) }
                    .forEach { add(placeFolder(it.id, from?.id?.takeIf { id -> then.named(id) != null }, siblings.indexOf(it.id), it.tab ?: now.takeIf { into == null })) }
                if (from != null && then.named(from.id) != null && taken.isNotEmpty()) add(folderAction("add", from.id, taken))
                if (into != null && then.named(into.id) != null) {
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
                if (outermost != null && tabs.isEmpty() && query.isBlank()) item(key = "out") {
                    SheetAction(R.drawable.msg_removefolder, "Out of “${outermost.name}”", !store.busy) { scope.launch { move(null) } }
                }
                items(tabs, key = { it?.id ?: IN_CHATS }) { app ->
                    Row(Modifier.fillMaxWidth().clickable(enabled = !store.busy, role = Role.Button) { scope.launch { move(null, tab = app?.id ?: IN_CHATS, place = app?.name ?: "Chats") } }
                        .heightIn(min = 60.dp).padding(horizontal = 20.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                        if (app != null) AppIcon(app.source, app.name, 42.dp, icon = app.icon)
                        else Box(Modifier.size(42.dp).background(colors.primary.copy(alpha = .14f), CircleShape), Alignment.Center) {
                            Icon(painterResource(MainTab.CHATS.icon), null, Modifier.size(22.dp), tint = colors.primary)
                        }
                        Text(app?.name ?: "Chats", Modifier.weight(1f).padding(horizontal = 14.dp), fontSize = 16.sp, fontWeight = FontWeight.Medium,
                            maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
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
