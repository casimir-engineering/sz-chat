package org.telegram.friends

import androidx.activity.compose.BackHandler
import androidx.compose.animation.*
import androidx.compose.animation.core.tween
import androidx.compose.ui.window.PopupProperties
import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.PagerState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.saveable.listSaver
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.repeatOnLifecycle
import app.shenzhen.friends.plugin.FriendsHost
import android.widget.Toast
import androidx.compose.ui.platform.LocalContext
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import org.json.JSONObject

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun Inbox(snapshot: JSONObject?, ready: Boolean, library: ChatLibrary, settings: () -> Unit,
    addFriends: () -> Unit, accountRequests: () -> Unit,
    store: FolderStore, folders: (Set<String>?) -> Unit, assistant: (Set<String>) -> Unit,
    groups: GroupFeed?, plugins: PluginStore,
    newGroup: () -> Unit, contacts: () -> Unit, openGroup: (String, String?) -> Unit,
    openConnection: (String) -> Unit = {}, info: (String) -> Unit = {}, over: String?, active: Boolean, open: (String, String?) -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val data = snapshot.takeIf { ready }
    val archive = over == ARCHIVE
    val linkedApps = plugins.apps.filter { it.linked }
    // The picture can come after the app itself. Its chats carry it too.
    val icons = remember(data) {
        data?.entries("rows").orEmpty().mapNotNull { it.optJSONObject("app") }.filter { it.string("icon").isNotBlank() }
            .associate { it.string("id") to it.string("icon") }
    }
    // Also while a folder opens over it, the list behind stays where it was.
    val app = linkedApps.firstOrNull { appTab(it.id) == store.under }.takeIf { over == null }
    val appIds = plugins.tabs
    // One of the person's folders, open as a page of its own over Chats.
    val base = store.state
    // While the page of a deleted folder leaves the screen, it still looks as it did.
    val before = remember(over) { arrayOfNulls<ChatFolder>(1) }
    val folder = if (over == null || archive) null else base?.named(over)?.also { before[0] = it } ?: before[0]
    val needs = remember(data) { NeedsYou.of(data) }
    val links = remember(data) { LinkState.of(data) }
    val linkTime = rememberLinkClock(links.isNotEmpty())
    var aboutLink by remember { mutableStateOf<String?>(null) }
    val inbound = remember(data) { data?.entries("rows")?.count(::incomingRequest) ?: 0 }
    val history = rememberHistorySearch(data?.optJSONObject("footer")?.string("friends_id").orEmpty(),
        HistoryScope(), ready, query = { request ->
            FriendsHost.call("search_messages", request).apply {
                val results = optJSONArray("results") ?: org.json.JSONArray()
                val carriers = plugins.carrierPeers
                val visible = org.json.JSONArray()
                for (i in 0 until results.length()) {
                    val hit = results.optJSONObject(i) ?: continue
                    val chat = hit.string("conversation_id")
                    // An app's tab searches that app only, and a folder its own chats.
                    val ref = hit.string("group_id").takeIf { it.isNotEmpty() }?.let { "group:$it" } ?: chat
                    if (chat !in carriers && (app == null || chat.startsWith("${appTab(app.id)}:")) &&
                        (folder == null || ref in folder.all)) visible.put(hit)
                }
                put("results", visible)
            }
        })
    LaunchedEffect(store.search, active) {
        if (active) store.search?.let { history.edit(it); store.search = null }
    }
    LaunchedEffect(app?.id) { if (app != null) history.edit(null) }
    val search = history.input
    val index = library.state
    BackHandler(active && archive && search == null) { store.archive = false }
    BackHandler(active && folder != null && search == null) { store.leave(folder) }
    var selected by remember { mutableStateOf<String?>(null) }
    var newChat by remember { mutableStateOf(false) }
    val combined = remember(data, groups?.data) { inboxWithGroups(data, groups?.data) }
    LaunchedEffect(combined) { MuteTimes.notice(combined?.entries("rows").orEmpty()) }
    // The folders come a moment after the chats. Until then the list doesn't show chats that are about to leave it.
    val unread = remember(combined, index, base) {
        val chats = combined?.entries("rows").orEmpty().filter { isUnread(it, index.reminders) }
        // For a folder the same chats that its number counts.
        val refs = index.rows(combined, null, false).filter { !incomingRequest(it) && isUnread(it, index.reminders) }
            .mapTo(hashSetOf()) { runCatching { chatRef(it) }.getOrNull() }
        chats.mapTo(hashSetOf(), ::listKey) + base?.items.orEmpty().filter { it.all.any(refs::contains) }.map { folderKey(it.id) }
    }
    LocalContext.current.let { context -> SideEffect { ChatOrder.seen(context, combined?.entries("rows").orEmpty().size) } }
    val unreadFirst = ChatOrder.unreadFirst && search == null
    if (unreadFirst) {
        val now by rememberUpdatedState(unread)
        SideEffect { if (!ChatOrder.kept.containsAll(now)) ChatOrder.kept += now }
        // Once the list is there again, so that one sees where a chat goes that was just read.
        androidx.lifecycle.compose.LocalLifecycleOwner.current.let { owner ->
            LaunchedEffect(owner, active, app?.id) {
                if (active) owner.repeatOnLifecycle(androidx.lifecycle.Lifecycle.State.RESUMED) {
                    kotlinx.coroutines.delay(450)
                    ChatOrder.kept = now
                }
            }
        }
    }
    val first = if (unreadFirst) unread + ChatOrder.kept else null
    fun sorted(chats: List<JSONObject>) = if (first != null) unreadFirst(chats, index.pins, first) else newestFirst(chats, index.pins)
    // The linked apps come later too. Folders of their tabs, and the contacts that carry them, must not show in Chats first.
    val linked = remember(combined, base) {
        combined?.entries("rows").orEmpty().any { isAppRef(it.string("conversation_id")) } || base?.items.orEmpty().any { it.all.any(::isAppRef) }
    }
    val waiting = search == null && !archive && over == null &&
        (base == null && store.failure == null && store.account.isNotBlank() && "chat.folders" in FriendsHost.helperCapabilities() ||
            linked && !plugins.loaded && "chat.plugins" in FriendsHost.helperCapabilities())
    val lists = remember(combined, search, index, archive, folder, base, waiting, first, appIds) { HashMap<String?, List<JSONObject>>() }
    /** The chats of Chats, or of a linked app: while one tab follows the other, both are on screen. */
    fun rowsOf(app: PluginApp?) = lists.getOrPut(app?.id) {
        if (waiting) return@getOrPut emptyList()
        // A chat in a folder shows there only. One of an app stays in its tab unless the folder is in that tab too.
        val sorted = if (search != null || archive) emptySet() else base?.items.orEmpty()
            .filter { app == null || base?.tabOf(it, appIds) == app.id }.flatMapTo(mutableSetOf()) { it.chats }
        val chats = index.rows(combined, search, archive).filter { row ->
            val ref = row.string("conversation_id")
            when {
                app != null -> ref.startsWith("${appTab(app.id)}:") && (incomingRequest(row) || ref !in sorted)
                folder != null -> chatRef(row) in if (search != null) folder.all else folder.chats
                // The chats of linked apps have their own tabs. A search or the archive shows them all.
                else -> search != null || archive || !isAppRef(ref) && (incomingRequest(row) || chatRef(row) !in sorted)
            }
        }
        if (first == null && chats.none { isLinkedRef(it.string("conversation_id")) }) chats else sorted(chats)
    }
    // Folders with chats that the library has not listed yet.
    val partly = remember(data, combined, base, appIds) {
        if (data?.optBoolean("more_linked") != true) return@remember emptySet()
        val listed = combined?.entries("rows").orEmpty().mapTo(hashSetOf()) { it.string("conversation_id") }
        base?.items.orEmpty().filter { folder -> folder.all.any { isAppRef(it) && it !in listed && plugins.shows(it) } }.mapTo(hashSetOf()) { it.id }
    }
    val rows = rowsOf(app)
    var loadingOlder by remember { mutableStateOf(false) }
    // The unread chats of an app can be older than those that the library lists at first.
    val missing = unreadFirst && !archive && app != null && data?.optBoolean("more_linked") == true && remember(combined, app) {
        combined?.entries("rows").orEmpty().filter { it.string("conversation_id").startsWith("${appTab(app.id)}:") }
            .sumOf { it.optInt("unread_count") } < app.unread
    }
    var asked by remember(app?.id, unreadFirst) { mutableIntStateOf(0) }
    LaunchedEffect(missing, combined, asked, loadingOlder) {
        if (!missing || loadingOlder || asked >= 20) return@LaunchedEffect
        kotlinx.coroutines.delay(150)
        try { FriendsHost.loadEarlierList() }
        catch (cancel: CancellationException) { throw cancel }
        catch (_: Exception) { return@LaunchedEffect }
        asked++
    }
    val places = androidx.compose.runtime.saveable.rememberSaveableStateHolder()
    var picked by remember(store) { mutableStateOf(emptySet<String>()) }
    val selectedRows = remember(picked, rows) { rows.filter { it.string("conversation_id") in picked } }
    // Folders are among the chats, and are selected in the same way.
    val selectedFolders = if (picked.isEmpty() || archive || search != null) emptyList() else base?.shown(folder, app?.id, appIds).orEmpty().filter { folderKey(it.id) in picked }
    val localIds = selectedRows.mapTo(linkedSetOf()) { it.string("conversation_id") } + selectedFolders.map { folderKey(it.id) }
    val refs = selectedRows.mapTo(linkedSetOf(), ::chatRef)
    // The chats that are being put into folders, and their name or number. They stay the same while the list behind changes.
    var filing by remember { mutableStateOf<Pair<Set<String>, String>?>(null) }
    var more by remember { mutableStateOf(false) }
    BackHandler(localIds.isNotEmpty()) { picked = emptySet() }
    // The chat that a swipe just put into the archive, or took out of it.
    var swiped by remember { mutableStateOf<String?>(null) }
    val into = filing
    if (into != null) FolderChooser(store, into.first, into.second, folder, plugins::shows, { filing = null }, { filing = null; folders(into.first) }) { change ->
        filing = null
        picked = emptySet()
        swiped = null
        store.changed = change
    }
    var muting by remember { mutableStateOf<String?>(null) }
    fun mute(change: suspend () -> Unit) {
        scope.launch {
            try { change() }
            catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { Toast.makeText(context, "Couldn’t change this chat", Toast.LENGTH_SHORT).show() }
        }
    }
    muting?.let { id ->
        MuteChoices({ muting = null }) { until ->
            muting = null
            picked = emptySet()
            mute { MuteTimes.mute(id, until) }
        }
    }
    LaunchedEffect(swiped) {
        if (swiped != null) {
            kotlinx.coroutines.delay(5000)
            swiped = null
        }
    }
    val hidden = remember(combined, index) { index.rows(combined, null, true) }
    val selectedRow = rows.firstOrNull { it.string("conversation_id") == selected }
    if (selectedRow != null) {
        val id = selectedRow.string("conversation_id")
        val pinned = id in index.pins
        val archived = id in index.archived
        val marked = id in index.reminders
        fun apply(next: ChatIndex) { library.update(next); selected = null; picked = emptySet() }
        AlertDialog(onDismissRequest = { selected = null },
            title = { Text(selectedRow.string("title"), maxLines = 1, overflow = TextOverflow.Ellipsis) },
            text = {
                Column {
                    ChatOption(if (pinned) R.drawable.msg_unpin else R.drawable.msg_pin,
                        if (pinned) "Unpin" else "Pin to top") { apply(index.pin(id)) }
                    ChatOption(if (archived) R.drawable.msg_unarchive else R.drawable.msg_archive,
                        if (archived) "Unarchive" else "Archive") { apply(index.archive(id)) }
                    if (!selectedRow.optBoolean("unread")) ChatOption(
                        if (marked) R.drawable.msg_markread else R.drawable.msg_markunread,
                        if (marked) "Mark as read" else "Mark as unread") { apply(index.remind(id)) }
                    if (selectedRow.has("muted") && !incomingRequest(selectedRow)) {
                        fun change(kind: String, fields: JSONObject, failure: String) {
                            selected = null
                            picked = emptySet()
                            scope.launch {
                                try { FriendsHost.call(kind, fields.put("conversation_id", id)) }
                                catch (cancel: CancellationException) { throw cancel }
                                catch (_: Exception) { Toast.makeText(context, failure, Toast.LENGTH_SHORT).show() }
                            }
                        }
                        if (selectedRow.optBoolean("muted")) ChatOption(R.drawable.msg_notifications, "Unmute") {
                            selected = null
                            picked = emptySet()
                            mute { MuteTimes.unmute(id) }
                        } else ChatOption(R.drawable.msg_mute, "Mute") {
                            selected = null
                            muting = id
                        }
                        if (selectedRow.optInt("unread_count") > 0 && selectedRow.string("kind") != "group") ChatOption(R.drawable.msg_markread, "Mark as read") {
                            change("mark_read", JSONObject(), "Couldn’t mark as read")
                            MessageNotifications.withdraw(context, id)
                        }
                    }
                    if (groups != null && selectedRow.string("kind") == "group" &&
                        selectedRow.optInt("unread_count") > 0 && "mesh.relay" in FriendsHost.helperCapabilities()) {
                        ChatOption(R.drawable.msg_markread, "Mark as read") {
                            val group = selectedRow.string("group_id")
                            selected = null
                            picked = emptySet()
                            scope.launch {
                                try {
                                    if (!groups.markFromInbox(group, selectedRow.string("latest_history_id"))) return@launch
                                    if (id in library.state.reminders) library.update(library.state.remind(id))
                                    MessageNotifications.withdraw(context, "group:$group")
                                } catch (cancel: CancellationException) { throw cancel }
                                catch (_: Exception) {
                                    Toast.makeText(context, "Couldn’t mark as read", Toast.LENGTH_SHORT).show()
                                }
                            }
                        }
                    }
                    if (id in index.drafts) ChatOption(R.drawable.msg_delete, "Discard draft") {
                        apply(index.edit(id, Draft()))
                    }
                }
            }, confirmButton = { TextButton(onClick = { selected = null }) { Text("Close") } })
    }
    val matches = history.hits
    val tabs = if (over == null) listOf(null) + linkedApps else listOf(null)
    val tab = tabs.indexOfFirst { it?.id == app?.id }
    val pager = tabPages(tab, tabs.map { it?.id }) { place ->
        // A folder that is open, or just opens, has no tabs beside it.
        if (active && over == null && place in tabs.indices) store.tab = tabs[place]?.let { appTab(it.id) }
    }
    val alert = data?.optJSONObject("removed") ?: data?.optJSONObject("banner")
    val count = data?.optJSONArray("join_requests")?.length() ?: 0
    Box(Modifier.fillMaxSize()) {
        Column(Modifier.fillMaxSize()) {
            if (localIds.isNotEmpty()) {
                val allPinned = localIds.all { it in index.pins }
                val allArchived = localIds.all { it in index.archived }
                fun batch(next: ChatIndex) { library.update(next); picked = emptySet() }
                if (selectedFolders.isNotEmpty()) Header(localIds.size.toString(), back = { picked = emptySet() }) {
                    FolderTools(store, library, selectedFolders, localIds, refs, folder) { picked = emptySet() }
                } else Header(localIds.size.toString(), back = { picked = emptySet() }) {
                    if (base != null) TelegramButton(R.drawable.msg_addfolder, "Add to folder") {
                        filing = refs to (selectedRows.singleOrNull()?.string("title") ?: "${refs.size} chats")
                    }
                    TelegramButton(if (allArchived) R.drawable.msg_unarchive else R.drawable.msg_archive,
                        if (allArchived) "Unarchive" else "Archive", enabled = library.loaded) {
                        batch(index.batch(localIds, archive = !allArchived))
                    }
                    val goes = selectedRows.filter(::deletableChat)
                    if (goes.isNotEmpty()) TelegramButton(R.drawable.msg_delete, if (goes.size == 1) "Delete chat" else "Delete chats", enabled = library.loaded) {
                        deleteChats(goes) { picked = emptySet() }
                    }
                    Box {
                        TelegramButton(R.drawable.ic_ab_other, "More options") { more = true }
                        DropdownMenu(more, { more = false }, shape = MaterialTheme.shapes.large, containerColor = MaterialTheme.colorScheme.surface) {
                            if (library.loaded) MenuAction(if (allPinned) R.drawable.msg_unpin else R.drawable.msg_pin, if (allPinned) "Unpin" else "Pin to top") {
                                more = false
                                batch(index.batch(localIds, pin = !allPinned))
                            }
                            // Feedback channels never go to Assistant.
                            if (base != null && refs.none(::isChannelRef)) MenuAction(R.drawable.msg_bot, "Ask Assistant") { more = false; assistant(refs) }
                            if (localIds.size == 1) MenuAction(R.drawable.msg_settings, "Chat options") { more = false; selected = localIds.first() }
                        }
                    }
                }
            } else SearchHeader(history, (app?.name ?: folder?.name)?.let { "Search $it" }) {
                if (folder != null) Header(folder.name, base?.path(folder).orEmpty(), back = { store.leave(folder) }) {
                    OrderButton()
                    TelegramButton(R.drawable.msg_search, "Search chats") { history.edit("") }
                    TelegramButton(R.drawable.msg_edit, "Edit folders") { folders(null) }
                } else Header(if (archive) "Archived Chats" else "SZ Chat", back = if (archive) ({ store.archive = false }) else null, shrinks = true) {
                    OrderButton()
                    TelegramButton(R.drawable.msg_search, "Search chats") { history.edit("") }
                    Box {
                        TelegramButton(R.drawable.msg_addcontact, when (inbound) {
                            0 -> "Add friends"
                            1 -> "Add friends, 1 request"
                            else -> "Add friends, $inbound requests"
                        }, onClick = addFriends)
                        if (inbound > 0) Box(Modifier.align(Alignment.TopEnd).padding(top = 2.dp).defaultMinSize(18.dp, 18.dp)
                            .background(MaterialTheme.colorScheme.error, CircleShape).padding(horizontal = 4.dp)
                            .clearAndSetSemantics {}, contentAlignment = Alignment.Center) {
                            Text(inbound.toString().asLabel(), fontSize = 12.sp, lineHeight = 14.sp, fontWeight = FontWeight.SemiBold,
                                color = MaterialTheme.colorScheme.onError)
                        }
                    }
                    TelegramButton(R.drawable.msg_settings, "Settings", onClick = settings)
                }
            }
            if (search == null && !archive && folder == null && localIds.isEmpty()) {
                if (linkedApps.isNotEmpty()) {
                    PrimaryScrollableTabRow(tab, Modifier.keepClear(), edgePadding = 4.dp, containerColor = MaterialTheme.colorScheme.surface) {
                        Tab(tab == 0, { store.tab = null }, text = { Text("Chats") }, selectedContentColor = nearbyInk())
                        linkedApps.forEach { item ->
                            val link = links[item.id].takeIf { needs.none { need -> need.app == item.id } }
                            // From another tab the green dot has nothing to explain, so there it is a part of the tab.
                            val about = if (link == null || app?.id != item.id && link.shown(linkTime) == LinkState.Shown.OK) null else ({
                                if (app?.id != item.id) store.openApp(item.id)
                                aboutLink = item.id
                            })
                            Tab(app?.id == item.id, { store.openApp(item.id) }, if (about == null) Modifier else Modifier.semantics {
                                customActions = listOf(CustomAccessibilityAction("About the connection") { about(); true })
                            },
                                selectedContentColor = nearbyInk(), text = {
                                Row(Modifier.widthIn(max = 200.dp), verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                                    AppIcon(item.source, item.name, 20.dp, icon = item.icon.ifBlank { icons[item.id].orEmpty() })
                                    LinkDot(links[item.id], needs.any { it.app == item.id }, linkTime, about)
                                    Text(item.name, Modifier.weight(1f, fill = false), maxLines = 1, overflow = TextOverflow.Ellipsis)
                                    if (item.unread > 0) Text("· ${item.unread}".asLabel())
                                }
                            })
                        }
                    }
                }
                val connecting = plugins.pending
                if (connecting.isNotEmpty()) {
                    androidx.compose.foundation.lazy.LazyRow(
                        Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 5.dp),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        items(connecting, key = { "connection:${it.source}" }) { link ->
                            SuggestionChip(onClick = { openConnection(link.source) }, label = {
                                Text("${link.name} · ${if (link.waiting) "Connecting…" else "Not connected"}",
                                    maxLines = 1, overflow = TextOverflow.Ellipsis)
                            }, icon = { AppIcon(link.source, link.name, 20.dp) })
                        }
                    }
                }
            }
            aboutLink?.let { id ->
                val about = linkedApps.firstOrNull { it.id == id }
                val link = links[id]
                if (about != null && link != null && needs.none { it.app == id }) LinkSheet(about, about.icon.ifBlank { icons[id].orEmpty() }, link, linkTime) { aboutLink = null }
                else SideEffect { aboutLink = null }
            }
            Box(Modifier.weight(1f)) {
                Column(Modifier.fillMaxSize()) {
                    if (alert != null || count > 0) {
                        TextButton(onClick = accountRequests) {
                            Text(alert?.string("text")?.ifBlank { alert.string("title") } ?: "Device requests ($count)")
                        }
                    }
                    if (groups?.failure == true) TextButton(onClick = { groups.revision++ }) { Text("Retry loading groups") }
                    if (search == null && !archive && localIds.isEmpty() && combined?.entries("rows").orEmpty().any {
                            it.string("drop_label").isNotBlank() && it.string("kind") != "you" }) SleepOffer()
                    library.warning?.let { Text(it, Modifier.padding(12.dp), color = MaterialTheme.colorScheme.error) }
                    HorizontalPager(pager, Modifier.weight(1f), key = { tabs.getOrNull(it)?.id ?: "chats:$it" },
                        userScrollEnabled = tabs.size > 1 && search == null && localIds.isEmpty()) { place -> Column(Modifier.fillMaxSize()) {
                    val app = tabs.getOrNull(place)
                    val rows = rowsOf(app)
                    val folderRows = remember(base, combined, index, app?.id, folder, search, archive, waiting, appIds) {
                        if (base == null || combined == null || waiting || search != null || archive) emptyList()
                        else index.rows(combined, null, false).let { chats -> base.shown(folder, app?.id, appIds).map { folderRow(it, chats, index, it.id in partly) } }
                    }
                    val listed = remember(rows, folderRows, first) { if (folderRows.isEmpty()) rows else if (folder != null) sorted(folderRows) + rows else sorted(rows + folderRows) }
                    // Older chats of the apps, which the library has not listed yet.
                    val older = data?.optBoolean("more_linked") == true && !archive && (app != null || search != null || folder?.id in partly)
                    if (search == null && !archive && folder == null) needs.forEach { item ->
                        if (app == null || app.id == item.app) NeedsYouCard(item, linkedApps.firstOrNull { it.id == item.app })
                    }
                    if (app != null && search == null && !archive && needs.none { it.app == app.id }) links[app.id]?.let { LinkLine(it, linkTime) { aboutLink = app.id } }
                    if (search == null && !archive && hidden.isNotEmpty() && folder == null && app == null && localIds.isEmpty()) {
                        Row(Modifier.fillMaxWidth().clickable { store.archive = true }.padding(horizontal = 16.dp, vertical = 11.dp),
                            verticalAlignment = Alignment.CenterVertically) {
                            Box(Modifier.size(46.dp).background(MaterialTheme.colorScheme.primary, CircleShape),
                                contentAlignment = Alignment.Center) {
                                Icon(painterResource(R.drawable.chats_archive), null, tint = MaterialTheme.colorScheme.onPrimary)
                            }
                            Column(Modifier.padding(start = 16.dp)) {
                                Text("Archived Chats", fontSize = 17.sp, fontWeight = FontWeight.SemiBold)
                                Text(hidden.joinToString(limit = 4) { it.string("title") }, maxLines = 1,
                                    overflow = TextOverflow.Ellipsis, color = MaterialTheme.colorScheme.onSurfaceVariant)
                            }
                        }
                        HorizontalDivider(Modifier.padding(start = 78.dp))
                    }
                    if (rows.isEmpty() && folderRows.isEmpty() && matches.isEmpty() && data != null && !waiting && !history.failed && !history.loading && !older) {
                        val empty = data.optJSONObject("empty")
                        Column(Modifier.fillMaxSize().padding(34.dp), verticalArrangement = Arrangement.Center,
                            horizontalAlignment = Alignment.CenterHorizontally) {
                            Icon(painterResource(R.drawable.msg_contacts), null, Modifier.size(64.dp),
                                tint = MaterialTheme.colorScheme.primary)
                            Spacer(Modifier.height(16.dp))
                            Text(when {
                                search != null -> "No matching chats"
                                archive -> "No archived chats"
                                app != null -> "No chats yet"
                                folder != null -> "No chats in this folder"
                                else -> empty?.string("title")?.takeIf { it.isNotBlank() }?.asLabel() ?: "Start a conversation"
                            }, fontSize = 20.sp, fontWeight = FontWeight.SemiBold, textAlign = TextAlign.Center)
                            if (folder != null) {
                                TextButton({ folders(null) }) { Text("Edit folders") }
                            } else if (!archive && search == null && app == null) {
                                Text(empty?.string("body").orEmpty().asLabel(), color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    textAlign = TextAlign.Center, modifier = Modifier.padding(vertical = 12.dp))
                                Button(onClick = addFriends) { Text("Add friends") }
                            }
                        }
                    } else places.SaveableStateProvider(app?.let { appTab(it.id) } ?: folder?.id ?: "chats") {
                        val keys = remember(listed) { listed.map(::listKey) }
                        // A new list for each order: it stands at its top at once, and no row slides over another.
                        val list = key(ChatOrder.unreadFirst) { rememberChatList(keys, first) }
                        val drag = remember(list) { PinDrag(list) }
                        val pinned = remember(listed, index.pins) { index.pins.filter(keys.toSet()::contains) }
                        LazyColumn(Modifier.fillMaxSize().dragPins(drag, pinned, first == null && search == null && localIds.isEmpty() && library.loaded, { picked = emptySet() },
                            { id, other -> library.update(library.state.movePin(id, other), typing = true) }, library::flush),
                            list, PaddingValues(bottom = if (base != null && !archive) UnderAssistant else UnderPencil)) {
                        items(listed, key = ::listKey) { row ->
                            if (row.string("kind") == "folder") {
                                val key = listKey(row)
                                DialogRow(row, if (drag.key == key) Modifier.held(drag) else Modifier.animateItem(), pinned = key in index.pins, checked = key in localIds,
                                    face = if (localIds.isEmpty()) ({ info("folder:" + row.string("folder_id")) }) else null,
                                    options = { picked = localIds.toggleChat(key) }) {
                                    if (localIds.isEmpty()) store.tab = row.string("folder_id") else picked = localIds.toggleChat(key)
                                }
                                return@items
                            }
                            val id = row.string("conversation_id")
                            val swipes = search == null && localIds.isEmpty() && library.loaded && place == 0 && !incomingRequest(row)
                            val archived = id in index.archived
                            SwipeRow(if (!swipes) null else if (id in index.pins) SwipeChoice(R.drawable.msg_unpin, "Unpin", SwipePin) {
                                library.update(library.state.pin(id))
                            } else SwipeChoice(R.drawable.msg_pin, "Pin to top", SwipePin) { library.update(library.state.pin(id)) },
                                if (!swipes) null else SwipeChoice(if (archived) R.drawable.msg_unarchive else R.drawable.msg_archive,
                                    if (archived) "Unarchive" else "Archive", SwipeArchive, leaves = true) {
                                    library.update(library.state.archive(id))
                                    swiped = id
                                }, if (drag.key == id) Modifier.held(drag) else Modifier.animateItem()) {
                            DialogRow(row, pinned = id in index.pins, marked = id in index.reminders,
                                draft = index.drafts[id],
                                checked = id in localIds, badge = app == null,
                                // A request has nothing to show but itself. While chats are being selected, the picture selects too.
                                face = if (localIds.isNotEmpty() || incomingRequest(row)) null else ({
                                    info(chatRef(row))
                                }),
                                options = if (incomingRequest(row)) null else ({ picked = localIds.toggleChat(id) })) {
                                    when {
                                        localIds.isNotEmpty() -> if (!incomingRequest(row)) picked = localIds.toggleChat(id)
                                        incomingRequest(row) -> {
                                            store.archive = false
                                            history.edit(null)
                                            addFriends()
                                        }
                                        row.string("kind") == "group" -> openGroup(row.string("group_id"), null)
                                        else -> open(id, null)
                                    }
                                }
                            }
                        }
                        if (older) item {
                            TextButton({
                                loadingOlder = true
                                scope.launch {
                                    try { FriendsHost.loadEarlierList() }
                                    catch (cancel: CancellationException) { throw cancel }
                                    catch (_: Exception) { Toast.makeText(context, "Couldn’t load more chats", Toast.LENGTH_SHORT).show() }
                                    finally { loadingOlder = false }
                                }
                            }, Modifier.fillMaxWidth(), enabled = !loadingOlder) { Text("Show more") }
                        }
                        if (matches.isNotEmpty()) item {
                            Text("Messages", Modifier.padding(horizontal = 16.dp, vertical = 10.dp),
                                color = MaterialTheme.colorScheme.primary, fontWeight = FontWeight.Medium)
                        }
                        items(matches) { hit ->
                            val group = hit.string("group_id")
                            val sender = hit.string("sender_label").takeIf { group.isNotEmpty() && it.isNotEmpty() }
                            val excerpt = hit.entries("excerpt").joinToString("") { it.string("text") }
                            val row = JSONObject().put("title", hit.string("conversation_title"))
                                .put("subtitle", if (sender == null) excerpt else "$sender · $excerpt")
                                .put("time_label", hit.string("time_label")).put("avatar", hit.optJSONObject("avatar"))
                            if (app == null) combined?.entries("rows")
                                ?.firstOrNull { isAppRef(it.string("conversation_id")) && it.string("conversation_id") == hit.string("conversation_id") }
                                ?.let { row.put("app", it.optJSONObject("app")).put("group", it.optBoolean("group")) }
                            if (group.isNotEmpty()) row.put("kind", "group")
                            DialogRow(row, face = { info(if (group.isNotEmpty()) "group:$group" else hit.string("conversation_id")) }) {
                                if (group.isNotEmpty()) openGroup(group, hit.string("message_id"))
                                else open(hit.string("conversation_id"), hit.string("message_id"))
                            }
                        }
                        if (history.page.more || history.failed) item { MoreSearchResults(history) }
                    } }
                    } }
                }
            }
        }
        if (active && swiped == null) FolderChangeBar(store, Modifier.align(Alignment.BottomCenter)
            .padding(start = 12.dp, end = 12.dp, bottom = if (archive) 12.dp else if (base != null) UnderAssistant else UnderPencil))
        swiped?.let { id ->
            Snackbar(Modifier.align(Alignment.BottomCenter).padding(start = 12.dp, end = 12.dp, bottom = if (archive) 12.dp else if (base != null) UnderAssistant else UnderPencil),
                action = { TextButton({ swiped = null; library.update(library.state.archive(id)) }) {
                    Text("Undo", color = MaterialTheme.colorScheme.inversePrimary)
                } }) { Text(if (id in index.archived) "Chat archived" else "Chat taken out of the archive") }
        }
        if (!archive && search == null && localIds.isEmpty()) Column(Modifier.align(Alignment.BottomEnd).keepClear(),
            horizontalAlignment = Alignment.CenterHorizontally) {
            if (base != null) AssistantButton { assistant(emptySet()) }
            Box(Modifier.padding(start = 18.dp, end = 18.dp, top = 16.dp, bottom = 18.dp)) {
                FloatingActionButton({ newChat = true }, shape = CircleShape, containerColor = MaterialTheme.colorScheme.primary) {
                    Icon(painterResource(R.drawable.msg_edit), "New message")
                }
                DropdownMenu(expanded = newChat, onDismissRequest = { newChat = false },
                    properties = PopupProperties(focusable = true),
                    modifier = Modifier.widthIn(min = 205.dp)) {
                    MenuAction(R.drawable.msg_contacts, "Contacts") { newChat = false; contacts() }
                    if (base != null) MenuAction(R.drawable.msg_addfolder, "New folder") { newChat = false; folders(emptySet()) }
                    if (groups != null) MenuAction(R.drawable.msg_groups_create, "New group") { newChat = false; newGroup() }
                    MenuAction(R.drawable.msg_addcontact, "Add friends") { newChat = false; addFriends() }
                }
            }
        }
    }
}

/** The tabs as pages side by side: a tap on a tab moves there, and a swipe moves with the finger. */
@Composable
internal fun tabPages(tab: Int, tabs: List<String?>, swiped: (Int) -> Unit): PagerState {
    val count by rememberUpdatedState(tabs.size)
    val choose by rememberUpdatedState(swiped)
    val pager = remember { PagerState(tab) { count } }
    val before = remember { arrayOf(tabs) }
    // An app that came or went is no way to another tab. Before the pages are laid out, so that no other shows in between.
    SideEffect {
        if (before[0] != tabs) pager.requestScrollToPage(tab)
        before[0] = tabs
    }
    LaunchedEffect(pager, tab) {
        if (pager.targetPage != tab) pager.animateScrollToPage(tab, animationSpec = tween(TAB_MS, easing = ease))
    }
    LaunchedEffect(pager) {
        snapshotFlow { if (pager.isScrollInProgress) pager.targetPage else null }.collect { it?.let(choose) }
    }
    return pager
}

/** A list of chats, which move up as messages come. At its top it stays there and shows them. Further down the person
 *  keeps their place, also when they come back from a chat. */
@Composable
private fun rememberChatList(keys: List<String>, unread: Set<String>?): LazyListState {
    val list = rememberLazyListState()
    val place = rememberSaveable(saver = listSaver(
        save = { place: ListPlace -> place.seen().flatMap { listOf(it.key, it.index, it.offset) } },
        restore = { saved -> ListPlace(list, saved.chunked(3) { Seen(it[0] as String, it[1] as Int, it[2] as Int) }) },
    )) { ListPlace(list, emptyList()) }
    // Before the new rows are laid out, so that no other position shows in between.
    SideEffect { place.follow(keys, unread) }
    return list
}

private data class Seen(val key: String, val index: Int, val offset: Int)

private class ListPlace(private val list: LazyListState, private var before: List<Seen>) {
    private var keys: List<String>? = null
    private var unread: Set<String>? = null

    /** The chats on screen, or those that were when the list was last shown. */
    fun seen() = list.layoutInfo.visibleItemsInfo
        .mapNotNull { item -> (item.key as? String)?.let { Seen(it, item.index, item.offset) } }.ifEmpty { before }

    fun follow(next: List<String>, first: Set<String>?) {
        val read = if (first == null) emptySet() else unread.orEmpty() - first
        unread = first
        if (next == keys) return
        val back = keys == null
        val seen = seen()
        before = seen
        keys = next.ifEmpty { null }
        val top = seen.firstOrNull() ?: return
        if (next.isEmpty()) return
        if (top.index == 0) {
            if (next[0] != top.key) list.requestScrollToItem(0)
            return
        }
        // Chats that were read go down by themselves. The others stay where they are.
        if (seen.any { it.key in read }) {
            val stays = seen.firstOrNull { it.key !in read && it.key in next } ?: return
            list.requestScrollToItem(next.indexOf(stays.key), -stays.offset)
            return
        }
        // A chat that moved up itself must not take the list along.
        val still = seen.firstOrNull { next.indexOf(it.key) >= it.index } ?: return
        if (back || still != top) list.requestScrollToItem(next.indexOf(still.key), -still.offset)
    }
}

/** The name of a chat or folder in the list, in the selection and among the pins. */
internal fun listKey(row: JSONObject) =
    if (row.string("kind") == "folder") folderKey(row.string("folder_id")) else row.string("conversation_id")

/** What a tap on the picture opens, for screen readers. */
private fun faceLabel(row: JSONObject) = "${row.string("title")}, " + when {
    row.string("kind") == "folder" -> "folder settings"
    isChannelRef(row.string("conversation_id")) -> "channel info"
    row.string("kind") == "group" || row.optBoolean("group") -> "group info"
    else -> "contact info"
}

/** A folder in the list: its name, the newest message in it and what is unread. [partly]: some of its chats are not listed yet. */
private fun folderRow(folder: ChatFolder, chats: List<JSONObject>, index: ChatIndex, partly: Boolean): JSONObject {
    val inside = chats.filter { !incomingRequest(it) && runCatching { chatRef(it) in folder.all }.getOrDefault(false) }
    val unread = inside.filter { it.optInt("unread_count") > 0 || it.optBoolean("unread") || it.string("conversation_id") in index.reminders }
    val newest = inside.maxByOrNull { it.optLong("timestamp_ms") }
    return JSONObject().put("kind", "folder").put("folder_id", folder.id).put("title", folder.name).put("picture", folder.picture)
        .put("subtitle", newest?.let { chat ->
            // The words of a friend begin with their name already.
            val who = chat.string("title")
            val words = chat.string("subtitle")
            if (words.isBlank()) who else if (words.startsWith("$who: ")) words else "$who: $words"
        } ?: if (partly) "" else "No chats")
        .put("timestamp_ms", newest?.optLong("timestamp_ms") ?: 0L).put("time_label", newest?.string("time_label").orEmpty())
        .put("unread_count", unread.sumOf { it.optInt("unread_count").coerceAtLeast(1) })
        // Grey, without a bell: the chats are muted, not the folder.
        .put("quiet", unread.isNotEmpty() && unread.all { it.optBoolean("muted") })
}

@Composable
internal fun MenuAction(icon: Int, label: String, action: () -> Unit) {
    DropdownMenuItem(text = { Text(label) }, onClick = action,
        leadingIcon = { Icon(painterResource(icon), null, Modifier.size(24.dp)) })
}

@Composable
internal fun ChatOption(icon: Int, label: String, action: () -> Unit) {
    Row(Modifier.fillMaxWidth().clickable(onClick = action).heightIn(min = 50.dp),
        verticalAlignment = Alignment.CenterVertically) {
        Icon(painterResource(icon), null, Modifier.size(24.dp), tint = MaterialTheme.colorScheme.onSurfaceVariant)
        Text(label, Modifier.padding(start = 18.dp), fontSize = 16.sp, color = MaterialTheme.colorScheme.onSurface)
    }
}

@Composable
internal fun DialogRow(row: JSONObject, modifier: Modifier = Modifier, pinned: Boolean = false, marked: Boolean = false,
    draft: Draft? = null, checked: Boolean = false, options: (() -> Unit)? = null, badge: Boolean = true,
    face: (() -> Unit)? = null, open: () -> Unit) {
    val tint = MaterialTheme.colorScheme.primary
    val interaction = if (options == null) Modifier.clickable(onClick = open) else
        Modifier.combinedClickable(onClick = open, onLongClick = options, onLongClickLabel = "Select chat")
    Row(modifier.fillMaxWidth().then(if (checked) Modifier.background(tint.copy(alpha = .12f))
        else if (pinned) Modifier.background(tint.copy(alpha = 0.045f)) else Modifier)
        .then(interaction).padding(start = 12.dp, end = 16.dp, top = 9.dp, bottom = 9.dp),
        verticalAlignment = Alignment.CenterVertically) {
        if (checked) Box(Modifier.size(54.dp).background(tint, CircleShape), Alignment.Center) {
            Icon(painterResource(R.drawable.msg_check_s), "Selected", Modifier.size(28.dp), tint = MaterialTheme.colorScheme.onPrimary)
        } else Box(if (face == null) Modifier else Modifier.clip(CircleShape).combinedClickable(role = Role.Button, onClick = face,
            onLongClick = options, onLongClickLabel = if (options == null) null else "Select chat").semantics { contentDescription = faceLabel(row) }) {
            Box(if (face == null) Modifier else Modifier.clearAndSetSemantics { }) {
                when (row.string("kind")) {
                    "folder" -> FolderPicture(row.string("picture"), 54.dp)
                    else -> ChatAvatar(row, 54.dp, badge)
                }
            }
        }
        Column(Modifier.weight(1f).padding(horizontal = 12.dp)) {
            Text(row.string("title"), fontSize = 17.sp, fontWeight = FontWeight.SemiBold,
                maxLines = 1, overflow = TextOverflow.Ellipsis)
            if (draft != null && row.isNull("waiting")) Row {
                Text("Draft  ", color = MaterialTheme.colorScheme.error, fontSize = 15.sp)
                Text(draft.body.ifBlank { draft.files.firstOrNull()?.let(::fileLabel) ?: if (draft.pending.isNotEmpty()) "Pending message" else "Reply" }, fontSize = 15.sp,
                    maxLines = 1, overflow = TextOverflow.Ellipsis, color = MaterialTheme.colorScheme.onSurfaceVariant)
            } else Text(remember(row) { previewWords(row.string("subtitle")) }, fontSize = 15.sp, color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        Column(horizontalAlignment = Alignment.End) {
            Text(row.string("time_label").asLabel(), color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 13.sp)
            Row(Modifier.padding(top = 4.dp), verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                connection(row.optJSONObject("route"), row.optJSONObject("found"))?.let { RouteIndicator(it) }
                val unread = row.optInt("unread_count")
                val muted = row.optBoolean("muted")
                if (muted) MutedIcon()
                if (unread > 0 && row.optBoolean("mentioned")) Text("@", color = tint, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
                if (unread > 0) Box(Modifier.defaultMinSize(22.dp, 22.dp)
                    .background(if (muted || row.optBoolean("quiet")) MaterialTheme.colorScheme.onSurfaceVariant else tint, CircleShape)
                    .padding(horizontal = 6.dp).semantics {
                        contentDescription = if (unread == 1) "1 unread message" else "$unread unread messages"
                    }, contentAlignment = Alignment.Center) {
                    Text(unread.toString().asLabel(), fontSize = 13.sp, color = MaterialTheme.colorScheme.onPrimary,
                        fontWeight = FontWeight.SemiBold)
                } else if (marked || row.optBoolean("unread")) Box(Modifier.size(12.dp).background(tint, CircleShape)
                    .semantics { contentDescription = "Unread" })
                else if (pinned) Icon(painterResource(R.drawable.list_pin), "Pinned", Modifier.size(16.dp),
                    tint = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
    }
    HorizontalDivider(Modifier.padding(start = 78.dp), thickness = 0.5.dp, color = MaterialTheme.colorScheme.outlineVariant)
}


@Composable
internal fun nearbyInk() = if (LocalAppearance.current.dark) androidx.compose.ui.graphics.Color(0xFF92CEFF)
    else androidx.compose.ui.graphics.Color(0xFF1267A5)


@Composable
private fun MutedIcon() {
    val ink = MaterialTheme.colorScheme.onSurfaceVariant
    Box(Modifier.size(16.dp), contentAlignment = Alignment.Center) {
        Icon(painterResource(R.drawable.msg_notifications), "Muted", Modifier.fillMaxSize(), tint = ink)
        androidx.compose.foundation.Canvas(Modifier.fillMaxSize()) {
            drawLine(ink, androidx.compose.ui.geometry.Offset(size.width * .12f, size.height * .1f),
                androidx.compose.ui.geometry.Offset(size.width * .88f, size.height * .92f), 1.6.dp.toPx())
        }
    }
}
