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
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import app.shenzhen.friends.plugin.FriendsHost
import android.content.Context
import android.widget.Toast
import androidx.compose.ui.platform.LocalContext
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import org.json.JSONObject

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun Inbox(snapshot: JSONObject?, ready: Boolean, library: ChatLibrary,
    addFriends: () -> Unit, accountRequests: () -> Unit, linkDevice: () -> Unit,
    store: FolderStore, folders: (Set<String>?) -> Unit, assistant: (Set<String>) -> Unit,
    groups: GroupFeed?, plugins: PluginStore,
    newGroup: () -> Unit, openGroup: (String, String?, InboxSearchPosition?) -> Unit,
    openFolder: (String, InboxSearchPosition?) -> Unit,
    whatFriendsSee: () -> Unit, notifications: () -> Unit,
    openConnection: (String) -> Unit = {}, info: (String) -> Unit = {}, over: String?, active: Boolean,
    canSwitchTab: () -> Boolean, canUseRows: () -> Boolean,
    nearbyEnabled: Boolean, nearbySelected: Boolean, selectNearby: (Boolean) -> Unit,
    nearbyHeader: @Composable () -> Unit, nearbyRoom: @Composable () -> Unit, open: (String, String?, InboxSearchPosition?) -> Unit) {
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
    // A folder in an app's tab can also hold other chats. They show nowhere else.
    val guests = remember(base, appIds) { appIds.associateWith { id -> base?.chatsUnder(id, appIds).orEmpty().filterNotTo(hashSetOf()) { it.startsWith("${appTab(id)}:") } } }
    val needs = remember(data) { NeedsYou.of(data) }
    val links = remember(data) { LinkState.of(data) }
    val slowLinks = rememberSlowLinks(links)
    var aboutLink by remember { mutableStateOf<String?>(null) }
    var ownCode by remember { mutableStateOf<String?>(null) }
    val inbound = remember(data) { data?.entries("rows")?.count(::incomingRequest) ?: 0 }
    val history = rememberHistorySearch(data?.optJSONObject("footer")?.string("friends_id").orEmpty(),
        HistoryScope(), ready, active = active, tab = app?.id, query = { request ->
            FriendsHost.call("search_messages", request).apply {
                val results = optJSONArray("results") ?: org.json.JSONArray()
                val carriers = plugins.carrierPeers
                val visible = org.json.JSONArray()
                for (i in 0 until results.length()) {
                    val hit = results.optJSONObject(i) ?: continue
                    val chat = hit.string("conversation_id")
                    // An app's tab searches that app and the folders there, and a folder its own chats.
                    val ref = hit.string("group_id").takeIf { it.isNotEmpty() }?.let { "group:$it" } ?: chat
                    if (chat !in carriers && (app == null || chat.startsWith("${appTab(app.id)}:") || ref in guests[app.id].orEmpty()) &&
                        (folder == null || ref in folder.all)) visible.put(hit)
                }
                put("results", visible)
            }
        })
    LaunchedEffect(store.search, active) {
        if (active) store.search?.let {
            store.discardSearchReturn()
            history.edit(it)
            store.search = null
        }
    }
    var restored by remember(history) { mutableStateOf<Pair<Int, InboxSearchPosition>?>(null) }
    LaunchedEffect(store.resumedSearch, active, data != null, history) {
        val resume = store.resumedSearch
        if (active && data != null && resume != null && resume.over == over && resume.under == store.under) {
            history.restore(resume.history)
            restored = history.revision to resume
            store.resumedSearch = null
        }
    }
    val pendingRestore = restored
    val restorePosition = pendingRestore?.takeIf { it.first == history.revision }?.second
    if (pendingRestore != null && restorePosition == null) SideEffect {
        if (restored === pendingRestore) restored = null
    }
    val search = history.input
    val tagHits = matchingTags(search, searchTagNames(ready, active && !search.isNullOrBlank()))
    LocalBar.current?.Hide(search != null)
    val index = library.state
    BackHandler(active && archive && search == null) { store.archive = false }
    BackHandler(active && folder != null && search == null) { store.leave(folder) }
    var newChat by remember { mutableStateOf(false) }
    val combined = remember(data, groups?.data) { inboxWithGroups(data, groups?.data) }
    val activeChats = remember(combined, index) { index.rows(combined, null, false) }
    // What is unread in each app's tab: in chats that notify, and in muted ones. Both from the list, so that they change together.
    val tabsUnread = remember(linkedApps, guests, combined, index) {
        val chats = activeChats.filter { !incomingRequest(it) && it.optInt("unread_count") > 0 }
        linkedApps.associate { item ->
            val (own, others) = chats.partition { it.string("conversation_id").startsWith("${appTab(item.id)}:") }
            val (ownQuiet, ownHeard) = own.partition { it.optBoolean("muted") }
            val (quiet, heard) = others.filter { !isAppRef(it.string("conversation_id")) && chatRef(it) in guests[item.id].orEmpty() }
                .partition { it.optBoolean("muted") }
            fun count(chats: List<JSONObject>) = chats.sumOf { it.optInt("unread_count") }
            item.id to (count(ownHeard) + count(heard) to count(ownQuiet) + count(quiet))
        }
    }
    // The folders come a moment after the chats. Until then the list doesn't show chats that are about to leave it.
    val unread = remember(combined, index, base) {
        val chats = combined?.entries("rows").orEmpty().filter { isUnread(it, index.reminders) }
        // For a folder the same chats that its number counts.
        val refs = activeChats.filter { !incomingRequest(it) && isUnread(it, index.reminders) }
            .mapTo(hashSetOf()) { runCatching { chatRef(it) }.getOrNull() }
        chats.mapTo(hashSetOf(), ::listKey) + base?.items.orEmpty().filter { it.all.any(refs::contains) }.map { folderKey(it.id) }
    }
    if (!ChatOrder.useful) {
        val chatCount = remember(combined) { combined?.entries("rows").orEmpty().size }
        SideEffect { ChatOrder.seen(context, chatCount) }
    }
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
        combined?.entries("rows").orEmpty().any { isAppRef(it.string("conversation_id")) } || base?.items.orEmpty().any { (it.tab ?: IN_CHATS) != IN_CHATS || it.all.any(::isAppRef) }
    }
    // Not for long: better a chat that moves once than a list that stays empty.
    var late by remember(store.account) { mutableStateOf(false) }
    val waiting = !late && search == null && !archive && over == null &&
        (base == null && store.failure == null && store.account.isNotBlank() && "chat.folders" in FriendsHost.helperCapabilities() ||
            linked && !plugins.loaded && "chat.plugins" in FriendsHost.helperCapabilities())
    LaunchedEffect(store.account, waiting, combined != null) {
        if (waiting && combined != null) {
            kotlinx.coroutines.delay(1500)
            late = true
        }
    }
    val lists = remember(combined, search, index, archive, folder, base, waiting, first, appIds, tagHits) { HashMap<String?, List<JSONObject>>() }
    /** The chats of Chats, or of a linked app: while one tab follows the other, both are on screen. */
    fun rowsOf(app: PluginApp?) = lists.getOrPut(app?.id) {
        if (waiting) return@getOrPut emptyList()
        // A chat in a folder shows there only. One of an app stays in its tab unless the folder is in that tab too.
        val sorted = if (search != null || archive) emptySet() else base?.items.orEmpty()
            .filter { app == null || base?.tabOf(it, appIds) == app.id }.flatMapTo(mutableSetOf()) { it.chats }
        val candidates = if (search == null && !archive) activeChats else index.rows(combined, search, archive, tagHits.keys)
        val chats = candidates.filter { row ->
            val ref = row.string("conversation_id")
            when {
                app != null -> if (ref.startsWith("${appTab(app.id)}:")) incomingRequest(row) || ref !in sorted
                    else search != null && !incomingRequest(row) && chatRef(row) in guests[app.id].orEmpty()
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
    val listOwner = LocalLifecycleOwner.current
    val canCatchUp = active && !nearbySelected && missing && !loadingOlder && asked < 20
    LaunchedEffect(canCatchUp, combined, asked, listOwner) {
        if (canCatchUp) listOwner.repeatOnLifecycle(androidx.lifecycle.Lifecycle.State.RESUMED) {
            kotlinx.coroutines.delay(150)
            try { FriendsHost.loadEarlierList() }
            catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { return@repeatOnLifecycle }
            asked++
        }
    }
    val places = androidx.compose.runtime.saveable.rememberSaveableStateHolder()
    var picked by remember(store) { mutableStateOf(emptySet<String>()) }
    val renderedPick = picked
    val selectedRows = remember(renderedPick, rows) {
        if (renderedPick.isEmpty()) emptyList() else rows.filter { it.string("conversation_id") in renderedPick }
    }
    // Folders are among the chats, and are selected in the same way.
    val selectedFolders = if (renderedPick.isEmpty() || archive || search != null) emptyList() else base?.shown(folder, app?.id, appIds).orEmpty().filter { folderKey(it.id) in renderedPick }
    val localIds = selectedRows.mapTo(linkedSetOf()) { it.string("conversation_id") } + selectedFolders.map { folderKey(it.id) }
    // A second input can arrive before Compose redraws the selection controls.
    fun selectionAtInput(): Set<String> {
        val current = picked
        if (current == renderedPick) return localIds
        return localIds.intersect(current) + (current - renderedPick)
    }
    fun toggleSelection(key: String) { picked = selectionAtInput().toggleChat(key) }

    val refs = selectedRows.mapTo(linkedSetOf(), ::chatRef)
    val peek = remember(store) { mutableStateOf<String?>(null) }
    ChatPeek(peek, combined, ready, store.account, active) { row ->
        if (!canUseRows()) return@ChatPeek
        if (row.string("kind") == "group") openGroup(row.string("group_id"), null, null) else open(row.string("conversation_id"), null, null)
    }
    // The chats that are being put into folders, and their name or number. They stay the same while the list behind changes.
    var filing by remember { mutableStateOf<Pair<Set<String>, String>?>(null) }
    var more by remember(localIds) { mutableStateOf(false) }
    BackHandler(localIds.isNotEmpty()) { picked = emptySet() }
    // The chat that a swipe just put into the archive, or took out of it.
    var swiped by remember { mutableStateOf<String?>(null) }
    val into = filing
    if (into != null) FolderChooser(store, into.first, into.second, folder, store.here(appIds), plugins::shows, { filing = null }, { filing = null; folders(into.first) }) { change ->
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
        fun chosen(change: suspend () -> Unit) {
            muting = null
            picked = emptySet()
            mute(change)
        }
        MuteChoices({ muting = null }) { until -> chosen { MuteTimes.mute(id, until) } }
    }
    val batchScope = LocalLifecycleOwner.current.lifecycleScope
    val batchRows = rememberUpdatedState(combined)
    fun currentHush(id: String): Hush? = batchRows.value?.entries("rows")?.firstOrNull {
        it.string("conversation_id") == id && it.has("muted") && inboxBatchChat(id, it)
    }?.let(::Hush)
    var muteBatch by remember(store) { mutableStateOf<Set<String>?>(null) }
    var discardBatch by remember(store) { mutableStateOf<Map<String, Draft>?>(null) }
    muteBatch?.let { ids ->
        MuteChoices({ muteBatch = null }, title = "Mute notifications",
            note = if (ids.size == 1) "Applies to 1 chat." else "Applies to ${ids.size} chats.") { until ->
            muteBatch = null
            picked = emptySet()
            runInboxBatch(batchScope, context, store.account, ids, "mute") { id ->
                if (currentHush(id)?.muted == false) MuteTimes.mute(id, until)
            }
        }
    }
    discardBatch?.let { drafts ->
        val one = drafts.size == 1
        AlertDialog(onDismissRequest = { discardBatch = null },
            title = { Text(if (one) "Discard draft?" else "Discard ${drafts.size} drafts?") },
            text = { Text("Draft text and attachments will be removed. Messages queued to send will be kept.") },
            dismissButton = { TextButton({ discardBatch = null }) { Text("Cancel") } },
            confirmButton = { TextButton({
                discardBatch = null
                val current = library.state
                val unchanged = drafts.filter { (id, draft) -> current.drafts[id] === draft }
                val kept = (current.drafts - unchanged.keys) + unchanged.filterValues { it.pending.isNotEmpty() }
                    .mapValues { (_, draft) -> Draft(pending = draft.pending) }
                library.update(current.copy(drafts = kept))
                picked = emptySet()
                if (unchanged.size < drafts.size) Toast.makeText(context, "Changed drafts were kept.", Toast.LENGTH_SHORT).show()
            }) { Text("Discard", color = MaterialTheme.colorScheme.error) } })
    }
    LaunchedEffect(swiped) {
        if (swiped != null) {
            kotlinx.coroutines.delay(5000)
            swiped = null
        }
    }
    val hidden = remember(combined, index) { index.rows(combined, null, true) }
    val matches = history.hits
    // Global search needs the first linked inbox row for a result's app and group badge.
    val linkedResults = remember(combined, matches.isEmpty()) {
        lazy {
            val byId = HashMap<String, JSONObject>()
            val rows = combined?.optJSONArray("rows")
            if (rows != null) for (i in 0 until rows.length()) {
                val row = rows.optJSONObject(i) ?: continue
                val id = row.string("conversation_id")
                if (isAppRef(id)) byId.putIfAbsent(id, row)
            }
            byId
        }
    }
    val tabs = if (over == null) listOf(null) + linkedApps else listOf(null)
    val hasNearby = nearbyEnabled && over == null
    val nearby = hasNearby && nearbySelected
    val keys = tabs.map { it?.id } + if (hasNearby) listOf("bitchat") else emptyList()
    val tab = if (nearby) tabs.size else tabs.indexOfFirst { it?.id == app?.id }
    val pager = tabPages(tab, keys) { place ->
        // A folder that is open, or just opens, has no tabs beside it.
        if (active && canSwitchTab() && over == null && place in keys.indices) {
            if (place in tabs.indices) store.tab = tabs[place]?.let { appTab(it.id) }
            if (nearby != (place == tabs.size)) selectNearby(!nearby)
        }
    }
    val alert = data?.optJSONObject("removed") ?: data?.optJSONObject("banner")?.takeIf { updateBanner(data) == null }
    val count = data?.optJSONArray("join_requests")?.length() ?: 0
    val pencil = remember { Floating() }
    LaunchedEffect(over, tab, search == null) { pencil.shown = true }
    Box(Modifier.fillMaxSize().nestedScroll(pencil)) {
        Column(Modifier.fillMaxSize()) {
            if (localIds.isNotEmpty()) {
                val allPinned = localIds.all { it in index.pins }
                val allArchived = localIds.all { it in index.archived }
                fun batch(next: ChatIndex) { library.update(next); picked = emptySet() }
                if (selectedFolders.isNotEmpty()) Header(localIds.size.toString(), back = { picked = emptySet() }) {
                    FolderTools(store, library, selectedFolders, localIds, refs, folder, plugins, combined) { picked = emptySet() }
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
                            if (base != null && refs.none { isChannelRef(it) || shut(it) }) MenuAction(R.drawable.msg_bot, "Ask Assistant") { more = false; assistant(refs) }
                            if (selectedRows.size > 1) {
                                if (library.loaded) MenuAction(
                                    if (allArchived) R.drawable.msg_unarchive else R.drawable.msg_archive,
                                    if (allArchived) "Unarchive" else "Archive") {
                                    more = false
                                    batch(library.state.batch(localIds, archive = !allArchived))
                                }
                                InboxBatchMenu(selectedRows, groups, store.account, library, ::currentHush,
                                    close = { more = false },
                                    finish = { more = false; picked = emptySet() },
                                    mute = { ids -> more = false; muteBatch = ids },
                                    discard = { drafts -> more = false; discardBatch = drafts })
                            }
                            selectedRows.singleOrNull()?.let { row ->
                                val id = row.string("conversation_id")
                                val canMute = row.has("muted") && !incomingRequest(row)
                                val isGroup = row.string("kind") == "group"
                                val groupFeed = groups?.takeIf { isGroup && "mesh.relay" in FriendsHost.helperCapabilities() }
                                val canMarkRead = row.optInt("unread_count") > 0 && (if (isGroup) groupFeed != null else canMute)
                                fun finish() { more = false; picked = emptySet() }
                                if (library.loaded) MenuAction(
                                    if (allArchived) R.drawable.msg_unarchive else R.drawable.msg_archive,
                                    if (allArchived) "Unarchive" else "Archive") {
                                    more = false
                                    batch(index.batch(localIds, archive = !allArchived))
                                }
                                if (canMarkRead) {
                                    MenuAction(R.drawable.msg_markread, "Mark as read") {
                                        val account = store.account
                                        if (!inboxBatchAccount(account)) return@MenuAction
                                        val marked = id in library.state.reminders
                                        finish()
                                        scope.launch {
                                            if (!inboxBatchAccount(account)) return@launch
                                            try {
                                                if (groupFeed != null) {
                                                    val group = row.string("group_id")
                                                    if (!groupFeed.markFromInbox(group, row.string("latest_history_id"))) return@launch
                                                    if (id in library.state.reminders) library.update(library.state.remind(id))
                                                    MessageNotifications.withdraw(context, "group:$group")
                                                } else {
                                                    FriendsHost.call("mark_read", JSONObject().put("conversation_id", id))
                                                    if (!inboxBatchAccount(account)) return@launch
                                                    val latest = library.state
                                                    if (marked) library.update(latest.copy(reminders = latest.reminders - id))
                                                }
                                            } catch (cancel: CancellationException) { throw cancel }
                                            catch (_: Exception) {
                                                Toast.makeText(context, "Couldn’t mark as read", Toast.LENGTH_SHORT).show()
                                            }
                                        }
                                        if (groupFeed == null) MessageNotifications.withdraw(context, id)
                                    }
                                } else if (library.loaded && !row.optBoolean("unread")) {
                                    val marked = id in index.reminders
                                    MenuAction(if (marked) R.drawable.msg_markread else R.drawable.msg_markunread,
                                        if (marked) "Mark as read" else "Mark as unread") {
                                        more = false
                                        batch(index.remind(id))
                                    }
                                }
                                if (canMute) {
                                    val hush = remember(row) { Hush(row) }
                                    if (row.optBoolean("muted")) MenuAction(R.drawable.msg_notifications, "Unmute") {
                                        finish()
                                        val around = base?.named(hush.folder)?.name
                                        mute {
                                            MuteTimes.unmute(id)
                                            unmutedNotice(context, around)
                                        }
                                    } else MenuAction(R.drawable.msg_mute, "Mute") {
                                        more = false
                                        muting = id
                                    }
                                    Box(Modifier.padding(horizontal = 12.dp)) { AlwaysOption(id, hush) }
                                }
                                val draft = index.drafts[id]?.takeUnless { it.blank }
                                if (library.loaded && draft != null) MenuAction(R.drawable.msg_delete, "Discard draft") {
                                    more = false
                                    if (library.state.drafts[id] === draft) discardBatch = mapOf(id to draft)
                                }
                            }
                        }
                    }
                }
            } else if (nearby) nearbyHeader() else SearchHeader(history, (app?.name ?: folder?.name)?.let { "Search $it" }) {
                if (folder != null) Header(folder.name, listOfNotNull(base?.path(folder)?.ifEmpty { null }, base?.muteLine(folder)).joinToString(" · "), back = { store.leave(folder) }) {
                    OrderButton()
                    TelegramButton(R.drawable.msg_search, "Search chats") { history.edit("") }
                    if (base != null && folderMutes()) FolderMenu(store, base, folder, combined) { folders(null) }
                    else TelegramButton(R.drawable.msg_edit, "Edit folders") { folders(null) }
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
                }
            }
            if (search == null && !archive && folder == null && localIds.isEmpty()) {
                if (linkedApps.isNotEmpty() || hasNearby) {
                    PrimaryScrollableTabRow(tab, Modifier.keepClear(), edgePadding = 4.dp, containerColor = MaterialTheme.colorScheme.surface) {
                        Tab(tab == 0, {
                            if (canSwitchTab()) {
                                store.tab = null
                                if (nearby) selectNearby(false)
                            }
                        }, text = { Text("Chats") }, selectedContentColor = nearbyInk())
                        linkedApps.forEach { item ->
                            val link = links[item.id].takeIf { needs.none { need -> need.app == item.id } }
                            // From another tab the green dot has nothing to explain, so there it is a part of the tab.
                            val about = if (link == null || app?.id != item.id && link.shown == LinkState.Shown.OK) null else ({
                                if (canSwitchTab()) {
                                    if (nearby) selectNearby(false)
                                    if (app?.id != item.id) store.openApp(item.id)
                                    aboutLink = item.id
                                }
                            })
                            Tab(!nearby && app?.id == item.id, {
                                if (canSwitchTab()) {
                                    if (nearby) selectNearby(false)
                                    store.openApp(item.id)
                                    if (item.contactCode.isNotEmpty()) codeHint(context)
                                }
                            }, (if (item.contactCode.isEmpty()) Modifier else Modifier.held { ownCode = item.id }).then(if (about == null) Modifier else Modifier.semantics {
                                customActions = listOf(CustomAccessibilityAction("About the connection") { about(); true })
                            }),
                                selectedContentColor = nearbyInk(), text = {
                                Row(Modifier.widthIn(max = 200.dp), verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                                    AppIcon(item.source, item.name, 20.dp, icon = item.icon.ifBlank { icons[item.id].orEmpty() })
                                    LinkDot(links[item.id], needs.any { it.app == item.id }, about)
                                    Text(item.name, Modifier.weight(1f, fill = false), maxLines = 1, overflow = TextOverflow.Ellipsis)
                                    tabsUnread[item.id]?.let { (heard, quiet) -> UnreadBadges(heard, quiet) }
                                }
                            })
                        }
                        if (hasNearby) Tab(nearby, { if (canSwitchTab() && !nearby) selectNearby(true) },
                            text = {
                                Row(Modifier.widthIn(max = 200.dp), verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                                    BundledPlugin.BITCHAT.Mark(20.dp)
                                    Text(BundledPlugin.BITCHAT.title, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                }
                            }, selectedContentColor = nearbyInk())
                    }
                }
                val connecting = plugins.pending
                if (!nearby && connecting.isNotEmpty()) {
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
            ownCode?.let { id ->
                val of = linkedApps.firstOrNull { it.id == id }?.takeIf { it.contactCode.isNotEmpty() }
                if (of != null) AppCode(of) { ownCode = null } else SideEffect { ownCode = null }
            }
            aboutLink?.let { id ->
                val about = linkedApps.firstOrNull { it.id == id }
                val link = links[id]
                if (about != null && link != null && needs.none { it.app == id }) LinkSheet(about, about.icon.ifBlank { icons[id].orEmpty() }, link) { aboutLink = null }
                else SideEffect { aboutLink = null }
            }
            Box(Modifier.weight(1f)) {
                Column(Modifier.fillMaxSize()) {
                    if (!nearby) {
                    UpdateNotice()
                    if (alert != null || count > 0) {
                        TextButton(onClick = accountRequests) {
                            Text(alert?.string("text")?.ifBlank { alert.string("title") } ?: "Device requests ($count)")
                        }
                    }
                    if (groups?.failure == true) TextButton(onClick = { groups.revision++ }) { Text("Retry loading groups") }
                    val question = presenceQuestion(data)
                    if (question != null && search == null && !archive && folder == null && app == null && localIds.isEmpty()) PresenceQuestion(question, whatFriendsSee)
                    if (question == null && search == null && !archive && folder == null && app == null && localIds.isEmpty()) LateMessages(notifications)
                    library.warning?.let { Text(it, Modifier.padding(12.dp), color = MaterialTheme.colorScheme.error) }
                    }
                    HorizontalPager(pager, Modifier.weight(1f), key = { keys.getOrNull(it) ?: "chats:$it" },
                        userScrollEnabled = keys.size > 1 && search == null && localIds.isEmpty()) { place ->
                    if (hasNearby && place == tabs.size) {
                        if (nearby) nearbyRoom()
                        else Box(Modifier.fillMaxSize().clearAndSetSemantics {}, contentAlignment = Alignment.Center) {
                            // A partial swipe must not expose room history, drafts or the nickname.
                            Text(BundledPlugin.BITCHAT.summary, color = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                        return@HorizontalPager
                    }
                    Column(Modifier.fillMaxSize()) {
                    val app = tabs.getOrNull(place)
                    val rows = rowsOf(app)
                    val folderRows = remember(base, combined, index, app?.id, folder, search, archive, waiting, appIds) {
                        if (base == null || combined == null || waiting || archive) emptyList()
                        else (if (search != null) base.matching(search, folder, app?.id, appIds) else base.shown(folder, app?.id, appIds))
                            .map { folderRow(it, activeChats, index, it.id in partly) }
                    }
                    // A search shows the folders above the chats, in the person's own order.
                    val listed = remember(rows, folderRows, first, search != null) { if (folderRows.isEmpty()) rows else if (search != null) folderRows + rows else if (folder != null) sorted(folderRows) + rows else sorted(rows + folderRows) }
                    // Older chats of the apps, which the library has not listed yet.
                    val moreOlder = data?.optBoolean("more_linked") == true && !archive && (app != null || search != null || folder?.id in partly)
                    if (search == null && !archive && folder == null) needs.forEach { item ->
                        if (app == null || app.id == item.app) NeedsYouCard(item, linkedApps.firstOrNull { it.id == item.app })
                    }
                    if (app != null && search == null && !archive && needs.none { it.app == app.id }) links[app.id]?.takeIf { it.shown != LinkState.Shown.STARTING || app.id in slowLinks }
                        ?.let { LinkLine(it) { aboutLink = app.id } }
                    val older = if (app != null && search == null && !archive && folder == null) rememberOlder(app.id) else null
                    older?.let { OlderCard(it) }
                    if (search == null && !archive && hidden.isNotEmpty() && folder == null && app == null && localIds.isEmpty()) {
                        ArchiveRow(hidden.joinToString(limit = 4) { it.string("title") }) { store.archive = true }
                    }
                    if (rows.isEmpty() && folderRows.isEmpty() && matches.isEmpty() && data != null && !waiting && !history.failed && !history.loading && !moreOlder) if (older?.loading == true) GettingContacts(older, Modifier.fillMaxSize()) else {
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
                                if (data.optJSONObject("join")?.optJSONObject("action")?.string("action") == "open_join") {
                                    Text("Already use SZ Chat on another device?", Modifier.padding(top = 28.dp), color = MaterialTheme.colorScheme.onSurfaceVariant, textAlign = TextAlign.Center)
                                    TextButton(linkDevice) { Text("Link it") }
                                }
                            }
                        }
                    } else places.SaveableStateProvider(app?.let { appTab(it.id) } ?: folder?.id ?: "chats") {
                        val keys = remember(listed) { listed.map(::listKey) }
                        fun canDispatchRow() = place == tab && canUseRows()
                        val searchKeys = if (search == null) keys else remember(keys, matches, moreOlder, history.page.more, history.failed) {
                            buildList {
                                addAll(keys)
                                if (moreOlder) add("search:older")
                                if (matches.isNotEmpty()) add("search:messages")
                                matches.mapTo(this, ::searchHitKey)
                                if (history.page.more || history.failed) add("search:more")
                            }
                        }
                        val resume = restorePosition.takeIf { place == tab }
                        // A new list for each order: it stands at its top at once, and no row slides over another.
                        val list = key(ChatOrder.unreadFirst) {
                            rememberChatList(searchKeys, first, search, resume, resume == null || !history.loading) {
                                if (restored === pendingRestore) restored = null
                            }
                        }
                        fun returnToSearch(): InboxSearchPosition? = history.returnState()?.let { saved ->
                            val at = list.firstVisibleItemIndex
                            val key = list.layoutInfo.visibleItemsInfo.firstOrNull { it.index == at }?.key as? String
                            InboxSearchPosition(over, store.under, saved, key, at, list.firstVisibleItemScrollOffset, appIds.toSet())
                        }
                        val drag = remember(list) { PinDrag(list) }
                        val pinned = remember(listed, index.pins) { index.pins.filter(keys.toSet()::contains) }
                        fun Modifier.moves(id: String) = pinMoves(id, if (first == null && search == null) pinned else emptyList()) { from, to ->
                            if (canDispatchRow()) library.update(library.state.movePin(from, to))
                        }
                        LazyColumn(Modifier.fillMaxSize().dragPins(drag, pinned, active && place == tab && first == null && search == null && library.loaded, {
                            val before = picked
                            val begin: () -> Boolean = {
                                if (canDispatchRow()) {
                                    picked = before
                                    peek.value == null
                                } else false
                            }
                            begin
                        }, { id, other ->
                            if (canDispatchRow()) library.update(library.state.movePin(id, other), typing = true)
                        }, library::flush),
                            list, PaddingValues(bottom = if (base != null && !archive) UnderAssistant + barSpace else if (LocalBar.current == null) 90.dp else barSpace)) {
                        items(listed, key = ::listKey) { row ->
                            if (row.string("kind") == "folder") {
                                val key = listKey(row)
                                DialogRow(row, (if (drag.key == key) Modifier.held(drag) else Modifier.animateItem()).moves(key), pinned = key in index.pins, checked = key in localIds,
                                    face = if (localIds.isEmpty()) ({
                                        if (canDispatchRow()) {
                                            if (selectionAtInput().isEmpty()) info("folder:" + row.string("folder_id"))
                                            else if (search == null) toggleSelection(key)
                                        }
                                    }) else null,
                                    // What can be done with a folder depends on the one it is in. A search shows them from anywhere.
                                    options = if (search != null) null else ({ if (canDispatchRow()) toggleSelection(key) })) {
                                    if (!canDispatchRow()) return@DialogRow
                                    if (selectionAtInput().isEmpty()) {
                                        openFolder(row.string("folder_id"), returnToSearch())
                                    } else if (search == null) toggleSelection(key)
                                }
                                return@items
                            }
                            val id = row.string("conversation_id")
                            // One in a linked app has nothing to pin, archive or select either, in both directions.
                            val request = incomingRequest(row) || isAppRequest(id)
                            val swipes = search == null && localIds.isEmpty() && library.loaded && place == 0 && !request
                            val archived = id in index.archived
                            SwipeRow(if (!swipes) null else if (id in index.pins) SwipeChoice(R.drawable.msg_unpin, "Unpin", SwipePin) {
                                if (canDispatchRow()) library.update(library.state.pin(id))
                            } else SwipeChoice(R.drawable.msg_pin, "Pin to top", SwipePin) {
                                if (canDispatchRow()) library.update(library.state.pin(id))
                            },
                                if (!swipes) null else SwipeChoice(if (archived) R.drawable.msg_unarchive else R.drawable.msg_archive,
                                    if (archived) "Unarchive" else "Archive", SwipeArchive, leaves = true) {
                                    if (canDispatchRow()) {
                                        library.update(library.state.archive(id))
                                        swiped = id
                                    }
                                }, if (drag.key == id) Modifier.held(drag) else Modifier.animateItem()) {
                            DialogRow(row, Modifier.moves(id), pinned = id in index.pins, marked = id in index.reminders,
                                draft = index.drafts[id],
                                tagMatch = if (request || tagHits.isEmpty()) null else tagHits[chatRef(row)]?.takeUnless {
                                    found(search.orEmpty(), row.string("title")) || foundWritten(search.orEmpty(), row.string("subtitle")) ||
                                        foundWritten(search.orEmpty(), index.drafts[id]?.text.orEmpty())
                                },
                                checked = id in localIds, badge = app == null,
                                // A request has nothing to show but itself. While chats are being selected, the picture selects too.
                                face = if (localIds.isNotEmpty() || request) null else ({
                                    if (canDispatchRow()) {
                                        if (selectionAtInput().isEmpty()) info(chatRef(row)) else toggleSelection(id)
                                    }
                                }),
                                peek = if (canPeek(row)) ({
                                    if (canDispatchRow()) {
                                        if (selectionAtInput().isEmpty()) peek.value = id else if (!request) toggleSelection(id)
                                    }
                                }) else null,
                                options = if (request) null else ({ if (canDispatchRow()) toggleSelection(id) })) {
                                    if (!canDispatchRow()) return@DialogRow
                                    when {
                                        selectionAtInput().isNotEmpty() -> if (!request) toggleSelection(id)
                                        incomingRequest(row) -> {
                                            addFriends()
                                            store.archive = false
                                            history.edit(null)
                                        }
                                        row.string("kind") == "group" -> openGroup(row.string("group_id"), null, returnToSearch())
                                        else -> open(id, null, returnToSearch())
                                    }
                                }
                            }
                        }
                        if (moreOlder) item(key = "search:older") {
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
                        if (matches.isNotEmpty()) item(key = "search:messages") {
                            Text("Messages", Modifier.padding(horizontal = 16.dp, vertical = 10.dp),
                                color = MaterialTheme.colorScheme.primary, fontWeight = FontWeight.Medium)
                        }
                        items(matches, key = ::searchHitKey) { hit ->
                            val group = hit.string("group_id")
                            val sender = hit.string("sender_label").takeIf { group.isNotEmpty() && it.isNotEmpty() }
                            val excerpt = veiled(hit.entries("excerpt").joinToString("") { it.string("text") })
                            val row = JSONObject().put("title", hit.string("conversation_title"))
                                .put("subtitle", if (sender == null) excerpt else "$sender · $excerpt")
                                .put("found", history.input.orEmpty()).put("found_after", if (sender == null) 0 else sender.length + 3)
                                .put("time_label", hit.string("time_label")).put("avatar", hit.optJSONObject("avatar"))
                            val foundId = hit.string("conversation_id")
                            if (app == null && isAppRef(foundId)) linkedResults.value[foundId]
                                ?.let { row.put("app", it.optJSONObject("app")).put("group", it.optBoolean("group")) }
                            if (group.isNotEmpty()) row.put("kind", "group")
                            val ref = if (group.isNotEmpty()) "group:$group" else hit.string("conversation_id")
                            DialogRow(row, face = if (localIds.isEmpty()) ({
                                if (canDispatchRow() && selectionAtInput().isEmpty()) info(ref)
                            }) else null) {
                                if (canDispatchRow() && selectionAtInput().isEmpty()) {
                                    val origin = returnToSearch()
                                    if (group.isNotEmpty()) openGroup(group, hit.string("message_id"), origin)
                                    else open(ref, hit.string("message_id"), origin)
                                }
                            }
                        }
                        if (history.page.more || history.failed) item(key = "search:more") { MoreSearchResults(history) }
                    } }
                    } }
                }
            }
        }
        if (nearby) return@Box
        if (active && swiped == null) FolderChangeBar(store, Modifier.align(Alignment.BottomCenter)
            .padding(start = 12.dp, end = 12.dp, bottom = if (archive) 12.dp else if (base != null) UnderAssistant + barSpace else maxOf(90.dp, barSpace)))
        swiped?.let { id ->
            Snackbar(Modifier.align(Alignment.BottomCenter).padding(start = 12.dp, end = 12.dp, bottom = if (archive) 12.dp else if (base != null) UnderAssistant + barSpace else maxOf(90.dp, barSpace)),
                action = { TextButton({
                    if (canUseRows()) {
                        swiped = null
                        library.update(library.state.archive(id))
                    }
                }) {
                    Text("Undo", color = MaterialTheme.colorScheme.inversePrimary)
                } }) { Text(if (id in index.archived) "Chat archived" else "Chat taken out of the archive") }
        }
        if (!archive && search == null && localIds.isEmpty()) Column(Modifier.align(Alignment.BottomEnd).keepClear().padding(end = Sizes.pencilEnd, bottom = Sizes.pencilBottom + if (LocalBar.current == null) 0.dp else Sizes.tabs + Sizes.tabsGap),
            Arrangement.spacedBy(16.dp), Alignment.CenterHorizontally) {
            if (base != null) AssistantButton(pencil.shown) { assistant(emptySet()) }
            Box {
                PencilButton(pencil.shown) { newChat = true }
                DropdownMenu(expanded = newChat, onDismissRequest = { newChat = false },
                    properties = PopupProperties(focusable = true),
                    modifier = Modifier.widthIn(min = 205.dp)) {
                    if (base != null) MenuAction(R.drawable.folder_new, "New folder") { newChat = false; folders(emptySet()) }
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
    val selection by rememberUpdatedState(tab to tabs)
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
    LaunchedEffect(pager, tab, tabs) {
        // A drag may predict a new target and then return to the selected page.
        // Rebinding the tabs or an explicit choice starts a fresh observation.
        snapshotFlow { if (pager.isScrollInProgress) null else pager.settledPage }.drop(1).collect { place ->
            if (place != null && selection == (tab to tabs) && place != tab && place in tabs.indices) choose(place)
        }
    }
    return pager
}

/** A list of chats, which move up as messages come. At its top it stays there and shows them. Further down the person
 *  keeps their place, also when they come back from a chat. */
@Composable
private fun rememberChatList(keys: List<String>, unread: Set<String>?, search: String?,
    resumed: InboxSearchPosition?, resultsReady: Boolean, resumedAt: () -> Unit): LazyListState {
    val list = rememberLazyListState()
    val place = rememberSaveable(saver = listSaver(
        save = { place: ListPlace -> place.saveable().flatMap { listOf(it.key, it.index, it.offset) } },
        restore = { saved -> ListPlace(list, saved.chunked(3) { Seen(it[0] as String, it[1] as Int, it[2] as Int) }) },
    )) { ListPlace(list, emptyList()) }
    val moved = remember(resumed, list) { mutableStateOf(false) }
    if (resumed != null) LaunchedEffect(resumed, list) {
        snapshotFlow { list.isScrollInProgress }.first { it }
        moved.value = true
    }
    // Before the new rows are laid out. A scroll during Back's reload takes over from the saved anchor.
    SideEffect {
        val anchor = resumed == null || (!moved.value && !list.isScrollInProgress)
        if (resumed != null && resultsReady && keys.isNotEmpty()) {
            place.restore(keys, unread, resumed, anchor)
            resumedAt()
        } else place.follow(keys, unread, search, anchor)
    }
    return list
}

private data class Seen(val key: String, val index: Int, val offset: Int)

private class ListPlace(private val list: LazyListState, private var before: List<Seen>) {
    private var keys: List<String>? = null
    private var unread: Set<String>? = null
    private var search: String? = null

    /** The chats on screen, or those that were when the list was last shown. */
    fun seen() = list.layoutInfo.visibleItemsInfo
        .mapNotNull { item -> (item.key as? String)?.let { Seen(it, item.index, item.offset) } }.ifEmpty { before }

    fun saveable() = if (search == null) seen() else emptyList()

    fun restore(next: List<String>, first: Set<String>?, resumed: InboxSearchPosition, anchor: Boolean) {
        if (anchor) {
            val index = resumed.key?.let(next::indexOf)?.takeIf { it >= 0 } ?: resumed.index.coerceIn(next.indices)
            list.requestScrollToItem(index, resumed.offset)
        }
        keys = next
        unread = first
        search = resumed.history.query
    }

    fun follow(next: List<String>, first: Set<String>?, words: String?, anchor: Boolean) {
        val typed = words != search && !words.isNullOrBlank()
        search = words
        val read = if (first == null) emptySet() else unread.orEmpty() - first
        unread = first
        // What a search finds begins at its top, also when only the messages below are others.
        if (typed) {
            before = seen()
            keys = next.ifEmpty { null }
            if (anchor) list.requestScrollToItem(0)
            return
        }
        if (next == keys) return
        val back = keys == null
        val seen = seen()
        before = seen
        keys = next.ifEmpty { null }
        if (!anchor) return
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

private fun searchHitKey(hit: JSONObject): String {
    val chat = hit.string("conversation_id")
    return "search:hit:${chat.length}:$chat:${hit.string("message_id")}"
}

/** The name of a chat or folder in the list, in the selection and among the pins. */
internal fun listKey(row: JSONObject) =
    if (row.string("kind") == "folder") folderKey(row.string("folder_id")) else row.string("conversation_id")

/** What a tap on the picture opens, for screen readers. */
internal fun faceLabel(row: JSONObject) = "${row.string("title")}, " + when {
    row.string("kind") == "folder" -> "folder settings"
    isChannelRef(row.string("conversation_id")) -> "channel info"
    row.string("kind") == "group" || row.optBoolean("group") -> "group info"
    else -> "contact info"
}

/** A folder in the list: its name, the newest message in it and what is unread. [partly]: some of its chats are not listed yet. */
private fun folderRow(folder: ChatFolder, chats: List<JSONObject>, index: ChatIndex, partly: Boolean): JSONObject {
    val inside = chats.filter { !incomingRequest(it) && runCatching { chatRef(it) in folder.all }.getOrDefault(false) }
    val unread = inside.filter { it.optInt("unread_count") > 0 || it.optBoolean("unread") || it.string("conversation_id") in index.reminders }
    val (quiet, heard) = unread.partition { it.optBoolean("muted") }
    fun count(chats: List<JSONObject>) = chats.sumOf { it.optInt("unread_count").coerceAtLeast(1) }
    val newest = inside.maxByOrNull { it.optLong("timestamp_ms") }
    return JSONObject().put("kind", "folder").put("folder_id", folder.id).put("title", folder.name).put("picture", folder.picture)
        .put("subtitle", newest?.let { chat ->
            // The words of a friend begin with their name already.
            val who = chat.string("title")
            val words = chat.string("subtitle")
            if (words.isBlank()) who else if (words.startsWith("$who: ")) words else "$who: $words"
        } ?: if (partly) "" else "No chats")
        .put("timestamp_ms", newest?.optLong("timestamp_ms") ?: 0L).put("time_label", newest?.string("time_label").orEmpty())
        // The bell is for the folder. The numbers go by its chats: one of them may notify all the same.
        .put("unread_count", count(heard)).put("quiet_count", count(quiet)).put("muted", folder.quiet)
}

private fun inboxBatchAccount(account: String) = account.isNotBlank() &&
    FriendsHost.list.value?.optJSONObject("footer")?.string("friends_id") == account

/** Confirmed operations can finish after the overflow and the selection have closed. */
private fun runInboxBatch(scope: CoroutineScope, context: Context, account: String, ids: Set<String>,
                          action: String, change: suspend (String) -> Unit) {
    scope.launch {
        var failed = 0
        for (id in ids) {
            if (!inboxBatchAccount(account)) return@launch
            try { change(id) }
            catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { failed++ }
        }
        if (failed > 0 && inboxBatchAccount(account)) {
            val count = if (failed == 1) "1 chat" else "$failed chats"
            Toast.makeText(context, "Couldn’t $action $count.", Toast.LENGTH_LONG).show()
        }
    }
}

private fun inboxBatchChat(id: String, row: JSONObject) = id.isNotBlank() && !isAppRequest(id) &&
    row.string("request_direction").isBlank() && !incomingRequest(row)

private fun batchLabel(label: String, count: Int) = "$label ($count)"

@Composable
private fun InboxBatchMenu(rows: List<JSONObject>, groups: GroupFeed?, account: String, library: ChatLibrary,
                           currentHush: (String) -> Hush?, close: () -> Unit, finish: () -> Unit, mute: (Set<String>) -> Unit,
                           discard: (Map<String, Draft>) -> Unit) {
    val context = LocalContext.current
    val scope = LocalLifecycleOwner.current.lifecycleScope
    val index = library.state
    val groupFeed = groups?.takeIf { "mesh.relay" in FriendsHost.helperCapabilities() }
    val chats = rows.associateBy { it.string("conversation_id") }.filter { (id, row) -> inboxBatchChat(id, row) }
    val mutables = chats.filterValues { it.has("muted") }.mapValues { (_, row) -> Hush(row) }
    val unread = chats.filter { (id, row) ->
        row.optInt("unread_count") > 0 && if (row.string("kind") == "group") {
            groupFeed != null && row.string("latest_history_id").isNotBlank()
        } else id in mutables
    }
    val reminders = if (library.loaded) chats.filter { (id, row) ->
        id in index.reminders && (!row.optBoolean("unread") || id in unread)
    }.keys else emptySet()
    val markRead = unread.keys + reminders
    if (markRead.isNotEmpty()) {
        MenuAction(R.drawable.msg_markread, batchLabel("Mark as read", markRead.size)) {
            finish()
            val current = library.state
            library.update(current.copy(reminders = current.reminders - (reminders - unread.keys)))
            runInboxBatch(scope, context, account, unread.keys, "mark as read in") { id ->
                val row = unread.getValue(id)
                val target = chatRef(row)
                if (row.string("kind") == "group") {
                    val group = row.string("group_id")
                    if (groupFeed?.markFromInbox(group, row.string("latest_history_id")) != true) return@runInboxBatch
                } else {
                    FriendsHost.call("mark_read", JSONObject().put("conversation_id", id))
                }
                if (inboxBatchAccount(account)) {
                    val latest = library.state
                    if (id in reminders) library.update(latest.copy(reminders = latest.reminders - id))
                    MessageNotifications.withdraw(context, target)
                }
            }
        }
    } else if (library.loaded) {
        val markUnread = chats.filterValues { !it.optBoolean("unread") && it.optInt("unread_count") == 0 }.keys
        if (markUnread.isNotEmpty()) MenuAction(R.drawable.msg_markunread, batchLabel("Mark as unread", markUnread.size)) {
            finish()
            val current = library.state
            library.update(current.copy(reminders = current.reminders + markUnread))
        }
    }
    val heard = mutables.filterValues { !it.muted }.keys
    if (heard.isNotEmpty()) MenuAction(R.drawable.msg_mute, batchLabel("Mute", heard.size)) { mute(heard) }
    val quiet = mutables.filterValues { it.muted }.keys
    if (quiet.isNotEmpty()) MenuAction(R.drawable.msg_notifications, batchLabel("Unmute", quiet.size)) {
        finish()
        runInboxBatch(scope, context, account, quiet, "unmute") { id ->
            if (currentHush(id)?.muted == true) MuteTimes.unmute(id)
        }
    }

    val folderName = LocalFolderName.current
    val folderAround = LocalFolderAround.current
    fun canChooseFolder(id: String, hush: Hush) = !hush.muted && !hush.itself && folderMutes() &&
        (if (hush.folder != null) folderName(hush.folder) != null else notifiesAhead() && folderAround(id) != null)
    fun setFolderNotifications(ids: Set<String>, always: Boolean) {
        finish()
        runInboxBatch(scope, context, account, ids, "change notifications in") { id ->
            val hush = currentHush(id)
            if (hush != null && canChooseFolder(id, hush) && hush.always != always) MuteTimes.always(id, always)
        }
    }
    val folderChoices = mutables.filter { (id, hush) -> canChooseFolder(id, hush) }
    val always = folderChoices.filterValues { !it.always }.keys
    val follow = folderChoices.filterValues { it.always }.keys
    if (always.isNotEmpty()) MenuAction(R.drawable.msg_notifications, batchLabel("Always notify", always.size)) {
        setFolderNotifications(always, true)
    }
    if (follow.isNotEmpty()) MenuAction(R.drawable.msg_mute, batchLabel("Use folder notifications", follow.size)) {
        setFolderNotifications(follow, false)
    }

    if (library.loaded) {
        val drafts = index.drafts.filter { (id, draft) -> id in chats && !draft.blank }
        if (drafts.isNotEmpty()) MenuAction(R.drawable.msg_delete, batchLabel("Discard drafts", drafts.size)) {
            val current = library.state.drafts.filter { (id, draft) -> drafts[id] === draft }
            if (current.isNotEmpty()) discard(current) else close()
        }
    }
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
internal fun nearbyInk() = if (LocalAppearance.current.dark) androidx.compose.ui.graphics.Color(0xFF92CEFF)
    else androidx.compose.ui.graphics.Color(0xFF1267A5)
