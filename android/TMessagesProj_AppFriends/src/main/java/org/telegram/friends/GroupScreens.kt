package org.telegram.friends

import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.platform.LocalContext
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import kotlinx.coroutines.delay
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import org.json.JSONArray
import org.json.JSONObject


@Composable
private fun GroupRoster(data: JSONObject, feed: GroupSession, heading: String, modifier: Modifier = Modifier.heightIn(max = 460.dp),
                        padding: PaddingValues = PaddingValues(), above: (@Composable () -> Unit)? = null) {
    val showPerson = LocalShowPerson.current
    val inbox by FriendsHost.list.collectAsState()
    val contacts = remember(inbox) { inbox?.entries("rows")?.associateBy { it.string("conversation_id") }.orEmpty() }
    val guest = distributed(data) && !data.optBoolean("is_creator")
    val first = remember(data) { firstGroupMembers(data) }
    // Dropping the old scope also cancels pending pages after a roster change.
    key(data.string("group_id"), guest, data.optInt("joined_count"), data.optInt("member_count"),
        data.optBoolean("has_more_members"), first.size) {
        val scope = rememberCoroutineScope()
        val extra = remember { mutableStateListOf<JSONObject>() }
        var filter by remember { mutableStateOf("") }
        var more by remember { mutableStateOf(!guest && distributed(data) && data.optBoolean("has_more_members")) }
        var loading by remember { mutableStateOf(false) }
        var failed by remember { mutableStateOf(false) }
        val rows = remember(first, extra.size, filter) {
            val people = first + extra
            people.filter { found(filter, if (it.optBoolean("self")) "You" else it.string("name").ifBlank { "Member" }) }
        }
        suspend fun load() {
            if (loading) return
            loading = true
            try {
                val offset = first.size + extra.size
                val page = feed.members(offset)
                val next = groupPageOffset(page, offset)
                val entries = page.entries("members")
                check(next - offset == entries.size)
                extra.addAll(entries)
                more = page.optBoolean("has_more_members") && entries.isNotEmpty()
                failed = false
            } catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { failed = true }
            finally { loading = false }
        }
        // A search covers everyone, so it loads the members not shown yet.
        LaunchedEffect(filter.isNotBlank(), loading) {
            if (filter.isNotBlank() && more && !failed && !loading) scope.launch { load() }
        }
        LazyColumn(Modifier.fillMaxWidth().then(modifier), contentPadding = padding) {
            above?.let { item { it() } }
            item {
                if (heading.isNotEmpty()) Text(heading, fontSize = 19.sp, fontWeight = FontWeight.SemiBold)
                Text(groupExplanation(data), Modifier.padding(top = 8.dp), fontSize = 15.sp, lineHeight = 20.sp)
                if (guest) Text("Only the creator sees the full list.", Modifier.padding(top = 4.dp),
                    color = MaterialTheme.colorScheme.onSurface.copy(alpha = .78f), fontSize = 14.sp)
                if (data.string("state") == "invited" && groupsOnOneDevice()) Text(GROUP_DEVICE_LIMIT, Modifier.padding(top = 6.dp), fontSize = 14.sp)
                TranslateChat(data.string("group_id"), data.optJSONObject("translate"), Modifier.padding(vertical = 10.dp))
                ListSearch(filter, if (more) maxOf(data.optInt("member_count"), first.size + extra.size) else first.size + extra.size,
                    Modifier.padding(vertical = 6.dp), "Search members") { filter = it }
                if (rows.isEmpty() && filter.isNotBlank() && (!more || failed)) NothingFound()
            }
            items(rows) { member ->
                val row = contacts[member.string("conversation_id")]
                GroupMember(member, row, inbox) {
                    showPerson(PersonRef("group:" + data.string("group_id"), if (member.optBoolean("self")) "you" else member.string("conversation_id"),
                        if (member.optBoolean("self")) "You" else member.string("name").ifBlank { "Member" }, it))
                }
            }
            if (more) item {
                TextButton(enabled = !loading, onClick = { scope.launch { load() } }) { Text(when { loading -> "Loading members…"; failed -> "Retry loading members"; else -> "Load more members" }) }
            }
        }
    }
}

@Composable
private fun RenameGroup(old: String, close: () -> Unit, save: suspend (String) -> Unit) {
    val scope = rememberCoroutineScope()
    var value by remember { mutableStateOf(old) }
    var busy by remember { mutableStateOf(false) }
    var failed by remember { mutableStateOf(false) }
    val valid = validGroupTitle(value)
    AlertDialog(onDismissRequest = { if (!busy) close() }, title = { Text("Rename group") },
        text = {
            Column {
                OutlinedTextField(value, { value = it.take(250) }, Modifier.fillMaxWidth(), label = { Text("Group name") },
                    singleLine = true, enabled = !busy, isError = value.isNotEmpty() && !valid)
                if (failed) Text("Couldn’t rename the group. Try again.", Modifier.padding(top = 8.dp), color = MaterialTheme.colorScheme.error)
            }
        },
        dismissButton = { TextButton(onClick = close, enabled = !busy) { Text("Cancel") } },
        confirmButton = { TextButton(enabled = valid && !busy && value.trim() != old, onClick = {
            busy = true
            failed = false
            scope.launch {
                try { save(value.trim()); close() }
                catch (cancel: CancellationException) { throw cancel }
                catch (_: Exception) { failed = true }
                finally { busy = false }
            }
        }) { Text("Save") } })
}

@Composable
private fun GroupMember(member: JSONObject, row: JSONObject?, inbox: JSONObject?, open: (JSONObject?) -> Unit) {
    val self = member.optBoolean("self")
    val name = if (self) "You" else member.string("name").ifBlank { "Member" }
    val avatar = if (self) inbox?.optJSONObject("footer")?.optJSONObject("avatar") else row?.optJSONObject("avatar")
    Row(Modifier.fillMaxWidth().clickable(onClickLabel = "Show profile") { open(avatar) }.padding(vertical = 7.dp), verticalAlignment = Alignment.CenterVertically) {
        FriendsAvatar(avatar ?: remember(name) { initialsAvatar(name) }, 40.dp)
        Column(Modifier.weight(1f).padding(start = 12.dp)) {
            Text(name, maxLines = 2,
                fontWeight = FontWeight.Medium, overflow = TextOverflow.Ellipsis)
            Text(when {
                member.optBoolean("creator") -> "Creator"
                member.optBoolean("declined") -> "Declined"
                member.optBoolean("joined") -> "Joined"
                member.optBoolean("needs_update") -> "Needs to update SZ Chat first"
                else -> "Invited"
            }, fontSize = 13.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

@Composable
internal fun GroupConversation(id: String, highlight: String?, groups: GroupFeed?, draft: MutableState<Draft>, loaded: Boolean, info: () -> Unit, home: () -> Unit) {
    val feed = groups(groups != null, groups?.account.orEmpty(), id, highlight)
    val data = feed?.data
    val summary = data ?: groups?.data?.entries("groups")?.firstOrNull { it.string("group_id") == id }
    GroupContent(id, feed, summary, draft, loaded, info, home)
}

/** The page behind a group's name and picture. */
@Composable
internal fun GroupInfo(id: String, groups: GroupFeed?, back: () -> Unit, message: () -> Unit) {
    val feed = groups(groups != null, groups?.account.orEmpty(), id)
    val data = feed?.data
    val summary = data ?: groups?.data?.entries("groups")?.firstOrNull { it.string("group_id") == id }
    val title = summary?.string("title").orEmpty().ifBlank { "Group" }
    var renaming by remember { mutableStateOf(false) }
    var changing by remember { mutableStateOf(false) }
    val face = summary?.optJSONObject("avatar")
    val picture: @Composable (Dp) -> Unit = { size ->
        ChatAvatar(remember(face?.toString()) { JSONObject().put("kind", "group").putOpt("avatar", face) }, size)
    }
    val top: @Composable () -> Unit = {
        Column(Modifier.fillMaxWidth().padding(vertical = 28.dp), Arrangement.spacedBy(8.dp), Alignment.CenterHorizontally) {
            if (feed != null && "picture" in feed.changeable) PictureButton(true, { changing = true }, 36.dp) { picture(132.dp) } else picture(132.dp)
            Text(title, fontSize = 26.sp, lineHeight = 32.sp, fontWeight = FontWeight.SemiBold, textAlign = TextAlign.Center)
            summary?.let { Text(groupSummary(it), color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 14.sp) }
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                TextButton(message) { Text("Message") }
                if (feed != null && "rename" in feed.changeable) TextButton({ renaming = true }) { Text("Rename group") }
            }
        }
    }
    Column(Modifier.fillMaxSize()) {
        Header("Group info", back = back)
        if (data != null) GroupRoster(data, feed, "", Modifier.weight(1f), PaddingValues(start = 20.dp, end = 20.dp, bottom = 20.dp), top)
        else {
            top()
            if (feed?.failure == true) Button({ feed.revision++ }, Modifier.align(Alignment.CenterHorizontally)) { Text("Retry") }
        }
    }
    if (feed != null) {
        if (renaming) RenameGroup(title, { renaming = false }) { feed.changeGroup(JSONObject().put("title", it)) }
        if (changing) PictureSheet(title, face != null, { changing = false }, {
            feed.changeGroup(JSONObject().put("picture", it ?: JSONObject().put("kind", "none")))
        }, picture)
    }
}

@Composable
internal fun GroupContent(id: String, feed: GroupSession?, summary: JSONObject?, draft: MutableState<Draft>,
                          loaded: Boolean, info: () -> Unit = {}, home: () -> Unit) {
    val data = feed?.data
    val invited = data?.string("state") == "invited"
    val send = loaded && canSendGroup(data)
    val title = summary?.string("title").orEmpty().ifBlank { "Group" }
    val picture = summary?.optJSONObject("avatar")?.toString()
    val face = remember(summary == null, picture) {
        if (summary == null) null else JSONObject().put("kind", "group").putOpt("avatar", summary.optJSONObject("avatar"))
    }
    var decline by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var forward by remember { mutableStateOf<List<Forwarded>?>(null) }
    var editing by remember { mutableStateOf<JSONObject?>(null) }
    var pending by remember { mutableStateOf<PendingAction?>(null) }
    var picked by remember(id) { mutableStateOf(emptySet<String>()) }
    val context = LocalContext.current
    var busy by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    val showPerson = LocalShowPerson.current
    val list = rememberLazyListState()
    var sent by remember(id) { mutableIntStateOf(0) }
    val history = remember(data) { data?.let(::groupBubbles).orEmpty() }
    val features = remember(data) { data?.optJSONArray("features")?.let { data.strings("features").toSet() }.orEmpty() }
    val chosen = remember(picked, history) { history.asReversed().filter { it.string("kind") == "message" && it.string("item_id") in picked } }
    BackHandler(picked.isNotEmpty()) { picked = emptySet() }
    val composer = remember { JSONObject().put("placeholder", "Message").put("enabled", true)
        .put("max_text_bytes", GROUP_BYTES).put("send_label", "Send to group") }
    fun perform(block: suspend () -> Unit) {
        if (busy) return
        busy = true
        error = null
        scope.launch {
            try { block() }
            catch (cancel: CancellationException) { throw cancel }
            catch (e: Exception) { error = groupFailure(e, !distributed(data)) }
            finally { busy = false }
        }
    }
    fun change(kind: String, item: String, fields: JSONObject, failure: String) {
        scope.launch {
            error = null
            try { checkNotNull(feed).change(kind, item, fields) }
            catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { error = failure }
        }
    }
    val available = feed?.searchable == true && data?.string("state") in setOf("active", "unavailable")
    val search = rememberHistorySearch((feed as? GroupFeed)?.account.orEmpty(), HistoryScope(group = id),
        available, extended = available, query = { checkNotNull(feed).search(it) }) { feed?.seek(it) }
    val away = followMessages(list, history, sent, data?.string("highlight_item_id").orEmpty())
    TranslateVisible(id, list, history, data?.optJSONObject("translate"))
    val target = groupReadTarget(data, history.firstOrNull())
    val focused = LocalWindowInfo.current.isWindowFocused
    val owner = LocalLifecycleOwner.current
    val first = history.firstOrNull()?.string("item_id")
    val visible by remember(list, first) {
        derivedStateOf {
            !list.isScrollInProgress && (first == null || list.layoutInfo.visibleItemsInfo.any {
                it.index == 0 && it.key == first
            })
        }
    }
    val atLatest = visible && focused && !search.list && forward == null &&
        data?.optBoolean("has_later") == false
    if (atLatest && feed is GroupFeed) {
        LaunchedEffect(owner, feed) {
            owner.repeatOnLifecycle(Lifecycle.State.RESUMED) {
                MessageNotifications.focus(context, "group:$id")
            }
        }
    }
    if (target != null && feed != null && atLatest) {
        LaunchedEffect(owner, feed, target) {
            owner.repeatOnLifecycle(Lifecycle.State.RESUMED) {
                delay(220) // Let the opening transition or search jump settle.
                try { feed.markRead(target) }
                catch (cancel: CancellationException) { throw cancel }
                catch (_: Exception) { /* Keep unread until a later visit. */ }
            }
        }
    }
    Column(Modifier.fillMaxSize()) {
        if (chosen.isNotEmpty()) Header(chosen.size.toString(), back = { picked = emptySet() }) {
            TelegramButton(R.drawable.msg_copy, "Copy") {
                copyPrivateText(context, "Messages", chosen.map(::copyText).filter { it.isNotBlank() }.joinToString("\n"))
                picked = emptySet()
            }
            TelegramButton(R.drawable.msg_forward, "Forward") { forward = chosen.mapNotNull(::forwarded) }
        } else SearchHeader(search) {
            // The members and everything else about the group are behind its picture and name.
            Header(title, summary?.let(::groupSummary).orEmpty(), home, onTitleClick = info.takeIf { data != null }, face = { HeaderFace(face) }) {
                if (available) TelegramButton(R.drawable.msg_search, "Search messages",
                    enabled = draft.value.pending.isEmpty()) { search.edit("") }
                GroupCallButton(id, feed)
            }
        }
        groupNotice(summary)?.let {
            Text(it, Modifier.padding(horizontal = 16.dp, vertical = 10.dp), color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        Box(Modifier.fillMaxWidth().weight(1f).background(chatBackdrop())) {
            ChatPattern()
            when {
                feed == null -> Text("Group unavailable", Modifier.align(Alignment.Center))
                feed.failure -> Button(onClick = { feed.revision++ }, Modifier.align(Alignment.Center)) { Text("Retry") }
                data == null -> Unit
                history.isEmpty() -> Column(Modifier.align(Alignment.Center).padding(16.dp)) {
                    Surface(shape = MaterialTheme.shapes.large, color = MaterialTheme.colorScheme.surface.copy(alpha = .94f)) {
                        Box(Modifier.padding(18.dp)) {
                            GroupRoster(data, feed, if (send) "Start the conversation" else groupState(data))
                        }
                    }
                }
                else -> {
                    LazyColumn(Modifier.fillMaxSize(), state = list, reverseLayout = true,
                        contentPadding = PaddingValues(10.dp), verticalArrangement = Arrangement.spacedBy(4.dp, Alignment.Bottom)) {
                        items(history, key = { it.string("item_id") }) { item ->
                            MessageBubble(item, info, true, send,
                                onInfo = messageInfoAction(HistoryScope(group = id), item),
                                onReply = { draft.value = draft.value.replyingTo(it) },
                                onSender = item.string("sender_id").takeIf { it.isNotBlank() }?.let { member ->
                                    ({ showPerson(PersonRef("group:$id", member, item.string("sender"), null)) })
                                },
                                onForward = { forward = listOf(it) },
                                extra = tooLongToTranslate(item, data?.optJSONObject("translate")),
                                onTranslate = { Translation.retry(id, item.string("item_id")) },
                                onReact = if ("react" !in features || item.string("history_id").isBlank()) null else { emoji ->
                                    change("react", item.string("item_id"), JSONObject().put("emoji", emoji), "Couldn’t react. Try again.")
                                },
                                onSelect = {
                                    val key = item.string("item_id")
                                    picked = if (key in picked) picked - key else picked + key
                                },
                                selected = if (chosen.isEmpty()) null else item.string("item_id") in picked,
                                onAction = { action ->
                                    val command = messageCommand(item, action)
                                    if (action.string("action") == "edit_message") editing = item
                                    else if (command != null) pending =
                                        PendingAction(item.string("item_id"), command, action.optJSONObject("confirm"))
                                },
                                modifier = Modifier.animateItem(null, tween(160), null))
                        }
                        if (data.optBoolean("has_earlier")) item {
                            TextButton(onClick = { perform { feed.earlier() } }, enabled = !busy) { Text("Show earlier messages") }
                        }
                    }
                    if (away || data.optBoolean("has_later")) SmallFloatingActionButton({
                        if (data.optBoolean("has_later")) feed.seek(null)
                        scope.launch { list.animateScrollToItem(0) }
                    },
                        Modifier.align(Alignment.BottomEnd).keepClear().padding(8.dp), shape = CircleShape,
                        containerColor = MaterialTheme.colorScheme.surface) {
                        Icon(painterResource(R.drawable.msg_arrow_back), "Newest messages", Modifier.size(24.dp).rotate(-90f))
                    }
                }
            }
            if (search.list) SearchList(search)
        }
        error?.let { Text(it, Modifier.padding(12.dp), color = MaterialTheme.colorScheme.error) }
        if (invited) Row(Modifier.fillMaxWidth().keepClear().padding(10.dp), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            OutlinedButton(onClick = { decline = true }, modifier = Modifier.weight(1f), enabled = !busy) { Text("Decline") }
            Button(onClick = { perform { feed.answer(true) } }, modifier = Modifier.weight(1f), enabled = !busy) { Text("Join group") }
        }
        if (search.visible) SearchControls(search)
        else if (send && feed != null) Composer(id, draft, composer, { sent++ }, feed) { error = it }
    }
    if (decline && invited) AlertDialog(onDismissRequest = { decline = false }, title = { Text("Decline group invitation?") }, text = { Text(if (distributed(data)) "You won’t join this group." else "The group can’t start unless everyone joins.") },
        confirmButton = { TextButton(onClick = { decline = false; perform { feed.answer(false) } }) { Text("Decline") } },
        dismissButton = { TextButton(onClick = { decline = false }) { Text("Cancel") } })
    editing?.let { item ->
        EditMessage(copyText(item), GROUP_BYTES, close = { editing = null }) { text ->
            checkNotNull(feed).change("edit_message", item.string("item_id"), JSONObject().put("text", text))
        }
    }
    pending?.let { operation ->
        ActionConfirmation(operation, { pending = null }) {
            pending = null
            if (operation.stillOffered(JSONObject().put("items", JSONArray(history))))
                change(operation.command.name, operation.itemId, JSONObject(), "Couldn’t delete this message. Try again.")
            else error = "This message can no longer be deleted for everyone."
        }
    }
    forward?.let { message ->
        ForwardDialog(groupKey(id), message, { forward = null }) { forward = null; picked = emptySet() }
    }
}
