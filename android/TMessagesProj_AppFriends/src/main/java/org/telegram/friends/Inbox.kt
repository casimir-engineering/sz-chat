package org.telegram.friends

import androidx.activity.compose.BackHandler
import androidx.compose.animation.*
import androidx.compose.animation.core.tween
import androidx.compose.ui.window.PopupProperties
import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.window.SecureFlagPolicy
import androidx.compose.ui.window.DialogProperties
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.shenzhen.friends.plugin.FriendsAvatar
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
    groups: GroupFeed?, plugins: PluginStore, openPlugin: (String) -> Unit,
    newGroup: () -> Unit, openGroup: (String, String?) -> Unit, open: (String, String?) -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val data = snapshot.takeIf { ready }
    var nearby by store::nearby
    BackHandler(nearby) { nearby = false }
    val inbound = remember(data) { data?.entries("rows")?.count(::incomingRequest) ?: 0 }
    val history = rememberHistorySearch(data?.optJSONObject("footer")?.string("friends_id").orEmpty(),
        HistoryScope(), ready, query = { request ->
            FriendsHost.call("search_messages", request).apply {
                val results = optJSONArray("results") ?: org.json.JSONArray()
                val carriers = plugins.apps.filter { it.linked }.mapTo(hashSetOf()) { it.peerId }
                val visible = org.json.JSONArray()
                for (i in 0 until results.length()) {
                    val hit = results.optJSONObject(i) ?: continue
                    if (hit.string("conversation_id") !in carriers) visible.put(hit)
                }
                put("results", visible)
            }
        })
    LaunchedEffect(store.search) {
        store.search?.let { history.edit(it); store.search = null }
    }
    val search = history.input
    val index = library.state
    var archive by store::archive
    BackHandler(archive && search == null) { archive = false }
    var selected by remember { mutableStateOf<String?>(null) }
    var newChat by remember { mutableStateOf(false) }
    val combined = remember(data, groups?.data) { inboxWithGroups(data, groups?.data) }
    val base = store.state
    val folder = base?.named(store.tab).takeUnless { search != null || archive }
    val rows = remember(combined, search, index, archive, folder) {
        index.rows(combined, search, archive).filter { folder == null || chatRef(it) in folder.chats }
    }
    var picked by remember(store) { mutableStateOf(emptySet<String>()) }
    val selectedRows = remember(picked, rows) { rows.filter { it.string("conversation_id") in picked } }
    val localIds = selectedRows.mapTo(linkedSetOf()) { it.string("conversation_id") }
    val refs = selectedRows.mapTo(linkedSetOf(), ::chatRef)
    var showFolders by remember { mutableStateOf(false) }
    BackHandler(localIds.isNotEmpty()) { picked = emptySet() }
    if (showFolders && refs.isNotEmpty()) FolderSheet(store, refs,
        { showFolders = false }, { showFolders = false; picked = emptySet() }) {
        showFolders = false
        folders(refs)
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
            properties = DialogProperties(securePolicy = SecureFlagPolicy.SecureOn),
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
    val alert = data?.optJSONObject("removed") ?: data?.optJSONObject("banner")
    val count = data?.optJSONArray("join_requests")?.length() ?: 0
    Box(Modifier.fillMaxSize()) {
        Column(Modifier.fillMaxSize()) {
            if (localIds.isNotEmpty()) {
                val allPinned = localIds.all { it in index.pins }
                val allArchived = localIds.all { it in index.archived }
                fun batch(next: ChatIndex) { library.update(next); picked = emptySet() }
                Header(localIds.size.toString(), back = { picked = emptySet() }) {
                    if (base != null) {
                        TelegramButton(R.drawable.msg_addfolder, "Add to folder") { showFolders = true }
                        TelegramButton(R.drawable.msg_bot, "Ask Assistant") { assistant(refs) }
                    }
                    if (localIds.size == 1) {
                        TelegramButton(R.drawable.msg_settings, "Chat options") { selected = localIds.first() }
                    } else {
                        TelegramButton(if (allPinned) R.drawable.msg_unpin else R.drawable.msg_pin,
                            if (allPinned) "Unpin" else "Pin to top", enabled = library.loaded) {
                            batch(index.batch(localIds, pin = !allPinned))
                        }
                    }
                    TelegramButton(if (allArchived) R.drawable.msg_unarchive else R.drawable.msg_archive,
                        if (allArchived) "Unarchive" else "Archive", enabled = library.loaded) {
                        batch(index.batch(localIds, archive = !allArchived))
                    }
                }
            } else SearchHeader(history) {
                Header(if (archive) "Archived Chats" else "SZ Chat", back = if (archive) ({ archive = false }) else null) {
                    if (!nearby) TelegramButton(R.drawable.msg_search, "Search chats") { history.edit("") }
                    TelegramButton(R.drawable.msg_addcontact, "Add friends", onClick = addFriends)
                    TelegramButton(R.drawable.msg_settings, "Settings", onClick = settings)
                }
            }
            if (search == null && !archive && localIds.isEmpty()) {
                val items = base?.items.orEmpty()
                if (items.isEmpty()) InboxTabs(nearby, inbound) { nearby = it }
                else {
                    val tab = if (nearby) 1 else items.indexOfFirst { it.id == folder?.id }.let { if (it < 0) 0 else it + 2 }
                    PrimaryScrollableTabRow(tab, edgePadding = 4.dp, containerColor = MaterialTheme.colorScheme.surface) {
                        Tab(tab == 0, { nearby = false; store.tab = null }, text = { Text("Chats") }, selectedContentColor = nearbyInk())
                        Tab(nearby, { nearby = true }, text = { Text(if (inbound > 0) "Nearby · $inbound" else "Nearby") },
                            selectedContentColor = nearbyInk())
                        items.forEach { item ->
                            Tab(!nearby && folder?.id == item.id, { nearby = false; store.tab = item.id },
                                selectedContentColor = nearbyInk(), text = {
                                Text(item.name, Modifier.widthIn(max = 180.dp), maxLines = 1, overflow = TextOverflow.Ellipsis)
                            })
                        }
                    }
                }
                val linkedApps = plugins.apps.filter { it.linked }
                if (!nearby && linkedApps.isNotEmpty()) {
                    androidx.compose.foundation.lazy.LazyRow(
                        Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 5.dp),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        items(linkedApps, key = { "app:${it.id}" }) { app ->
                            SuggestionChip(onClick = { openPlugin(app.id) }, label = {
                                Text(if (app.unread > 0) "${app.name} · ${app.unread}" else app.name,
                                    maxLines = 1, overflow = TextOverflow.Ellipsis)
                            })
                        }
                    }
                }
            }
            AnimatedContent(nearby, modifier = Modifier.weight(1f), transitionSpec = {
                val direction = if (targetState) 1 else -1
                ((slideInHorizontally(tween(185)) { direction * it / 6 } + fadeIn(tween(145))) togetherWith
                    (slideOutHorizontally(tween(160)) { -direction * it / 6 } + fadeOut(tween(110)))).using(null)
            }, label = "Chats and nearby") { showNearby ->
                if (showNearby) Nearby(data) { open(it, null) } else Column(Modifier.fillMaxSize()) {
                    if (alert != null || count > 0) {
                        TextButton(onClick = accountRequests) {
                            Text(alert?.string("text")?.ifBlank { alert.string("title") } ?: "Device requests ($count)")
                        }
                    }
                    if (groups?.failure == true) TextButton(onClick = { groups.revision++ }) { Text("Retry loading groups") }
                    library.warning?.let { Text(it, Modifier.padding(12.dp), color = MaterialTheme.colorScheme.error) }
                    if (search == null && !archive && hidden.isNotEmpty() && folder == null && localIds.isEmpty()) {
                        Row(Modifier.fillMaxWidth().clickable { archive = true }.padding(horizontal = 16.dp, vertical = 11.dp),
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
                    if (rows.isEmpty() && matches.isEmpty() && data != null && !history.failed && !history.loading) {
                        val empty = data.optJSONObject("empty")
                        Column(Modifier.fillMaxSize().padding(34.dp), verticalArrangement = Arrangement.Center,
                            horizontalAlignment = Alignment.CenterHorizontally) {
                            Icon(painterResource(R.drawable.msg_contacts), null, Modifier.size(64.dp),
                                tint = MaterialTheme.colorScheme.primary)
                            Spacer(Modifier.height(16.dp))
                            Text(when {
                                search != null -> "No matching chats"
                                archive -> "No archived chats"
                                folder != null -> "No chats in this folder"
                                else -> empty?.string("title")?.takeIf { it.isNotBlank() } ?: "Start a conversation"
                            }, fontSize = 20.sp, fontWeight = FontWeight.SemiBold, textAlign = TextAlign.Center)
                            if (folder != null) {
                                TextButton({ folders(null) }) { Text("Edit folders") }
                            } else if (!archive && search == null) {
                                Text(empty?.string("body").orEmpty(), color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    textAlign = TextAlign.Center, modifier = Modifier.padding(vertical = 12.dp))
                                Button(onClick = { nearby = true }) { Text("Find people nearby") }
                            }
                        }
                    } else LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 90.dp)) {
                        items(rows, key = { it.string("conversation_id") }) { row ->
                            val id = row.string("conversation_id")
                            DialogRow(row, pinned = id in index.pins, marked = id in index.reminders,
                                draft = index.drafts[id], modifier = Modifier.animateItem(),
                                checked = id in localIds,
                                options = if (incomingRequest(row)) null else ({ picked = localIds.toggleChat(id) })) {
                                    when {
                                        localIds.isNotEmpty() -> if (!incomingRequest(row)) picked = localIds.toggleChat(id)
                                        incomingRequest(row) -> {
                                            archive = false
                                            history.edit(null)
                                            nearby = true
                                        }
                                        row.string("kind") == "group" -> openGroup(row.string("group_id"), null)
                                        else -> open(id, null)
                                    }
                                }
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
                            if (group.isNotEmpty()) row.put("kind", "group")
                            DialogRow(row) {
                                if (group.isNotEmpty()) openGroup(group, hit.string("message_id"))
                                else open(hit.string("conversation_id"), hit.string("message_id"))
                            }
                        }
                        if (history.page.more || history.failed) item { MoreSearchResults(history) }
                    }
                }
            }
        }
        if (!archive && !nearby && search == null && localIds.isEmpty()) Box(Modifier.align(Alignment.BottomEnd).padding(18.dp)) {
            FloatingActionButton({ newChat = true }, shape = CircleShape, containerColor = MaterialTheme.colorScheme.primary) {
                Icon(painterResource(R.drawable.msg_edit), "New message")
            }
            DropdownMenu(expanded = newChat, onDismissRequest = { newChat = false },
                properties = PopupProperties(focusable = true, securePolicy = SecureFlagPolicy.SecureOn),
                modifier = Modifier.widthIn(min = 205.dp), shape = MaterialTheme.shapes.large,
                containerColor = MaterialTheme.colorScheme.surface) {
                if (base != null) {
                    MenuAction(R.drawable.msg_bot, "Assistant") { newChat = false; assistant(emptySet()) }
                    MenuAction(R.drawable.msg_addfolder, "New folder") { newChat = false; folders(emptySet()) }
                }
                if (groups != null) MenuAction(R.drawable.msg_groups_create, "New group") { newChat = false; newGroup() }
                MenuAction(R.drawable.msg_location, "Nearby") { newChat = false; nearby = true }
                MenuAction(R.drawable.msg_addcontact, "Add friends") { newChat = false; addFriends() }
            }
        }
    }
}

@Composable
private fun MenuAction(icon: Int, label: String, action: () -> Unit) {
    DropdownMenuItem(text = { Text(label) }, onClick = action,
        leadingIcon = { Icon(painterResource(icon), null, Modifier.size(24.dp)) })
}

@Composable
private fun ChatOption(icon: Int, label: String, action: () -> Unit) {
    Row(Modifier.fillMaxWidth().clickable(onClick = action).heightIn(min = 50.dp),
        verticalAlignment = Alignment.CenterVertically) {
        Icon(painterResource(icon), null, Modifier.size(24.dp), tint = MaterialTheme.colorScheme.onSurfaceVariant)
        Text(label, Modifier.padding(start = 18.dp), fontSize = 16.sp, color = MaterialTheme.colorScheme.onSurface)
    }
}

@Composable
internal fun DialogRow(row: JSONObject, modifier: Modifier = Modifier, pinned: Boolean = false, marked: Boolean = false,
    draft: Draft? = null, checked: Boolean = false, options: (() -> Unit)? = null, open: () -> Unit) {
    val tint = MaterialTheme.colorScheme.primary
    val interaction = if (options == null) Modifier.clickable(onClick = open) else
        Modifier.combinedClickable(onClick = open, onLongClick = options, onLongClickLabel = "Select chat")
    Row(modifier.fillMaxWidth().then(if (checked) Modifier.background(tint.copy(alpha = .12f))
        else if (pinned) Modifier.background(tint.copy(alpha = 0.045f)) else Modifier)
        .then(interaction).padding(start = 12.dp, end = 16.dp, top = 9.dp, bottom = 9.dp),
        verticalAlignment = Alignment.CenterVertically) {
        if (checked) Box(Modifier.size(54.dp).background(tint, CircleShape), Alignment.Center) {
            Icon(painterResource(R.drawable.msg_check_s), "Selected", Modifier.size(28.dp), tint = MaterialTheme.colorScheme.onPrimary)
        } else if (row.string("kind") == "group") {
            Box(Modifier.size(54.dp).background(MaterialTheme.colorScheme.primaryContainer, CircleShape), Alignment.Center) {
                Icon(painterResource(R.drawable.msg_groups), "Group", Modifier.size(29.dp),
                    tint = MaterialTheme.colorScheme.onPrimaryContainer)
            }
        } else FriendsAvatar(row.optJSONObject("avatar"), 54.dp)
        Column(Modifier.weight(1f).padding(horizontal = 12.dp)) {
            Text(row.string("title"), fontSize = 17.sp, fontWeight = FontWeight.SemiBold,
                maxLines = 1, overflow = TextOverflow.Ellipsis)
            if (draft != null && row.isNull("waiting")) Row {
                Text("Draft  ", color = MaterialTheme.colorScheme.error, fontSize = 15.sp)
                Text(draft.body.ifBlank { draft.files.firstOrNull()?.name ?: if (draft.pending.isNotEmpty()) "Pending message" else "Reply" }, fontSize = 15.sp,
                    maxLines = 1, overflow = TextOverflow.Ellipsis, color = MaterialTheme.colorScheme.onSurfaceVariant)
            } else Text(row.string("subtitle"), fontSize = 15.sp, color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        Column(horizontalAlignment = Alignment.End) {
            Text(row.string("time_label"), color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 13.sp)
            Row(Modifier.padding(top = 4.dp), verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                connection(row.optJSONObject("route"), row.optJSONObject("found"))?.let { RouteIndicator(it) }
                val unread = row.optInt("unread_count")
                if (unread > 0) Box(Modifier.defaultMinSize(22.dp, 22.dp).background(tint, CircleShape)
                    .padding(horizontal = 6.dp).semantics {
                        contentDescription = if (unread == 1) "1 unread message" else "$unread unread messages"
                    }, contentAlignment = Alignment.Center) {
                    Text(unread.toString(), fontSize = 13.sp, color = MaterialTheme.colorScheme.onPrimary,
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


@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun InboxTabs(nearby: Boolean, inbound: Int, choose: (Boolean) -> Unit) {
    PrimaryTabRow(selectedTabIndex = if (nearby) 1 else 0, containerColor = MaterialTheme.colorScheme.surface) {
        Tab(!nearby, { choose(false) }, selectedContentColor = nearbyInk(),
            unselectedContentColor = MaterialTheme.colorScheme.onSurface.copy(alpha = .72f), text = { Text("Chats") })
        Tab(nearby, { choose(true) }, selectedContentColor = nearbyInk(),
            unselectedContentColor = MaterialTheme.colorScheme.onSurface.copy(alpha = .72f),
            text = { Text(if (inbound > 0) "Nearby · $inbound" else "Nearby") })
    }
}


@Composable
internal fun nearbyInk() = if (LocalAppearance.current.dark) androidx.compose.ui.graphics.Color(0xFF92CEFF)
    else androidx.compose.ui.graphics.Color(0xFF1267A5)
