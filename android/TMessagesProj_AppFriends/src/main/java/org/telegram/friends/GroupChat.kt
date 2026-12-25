package org.telegram.friends

import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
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
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import org.json.JSONArray
import org.json.JSONObject

@Composable
internal fun GroupConversation(id: String, highlight: String?, groups: GroupFeed?, draft: MutableState<Draft>, loaded: Boolean, info: () -> Unit, home: () -> Unit) {
    val feed = groups(groups != null, groups?.account.orEmpty(), id, highlight)
    val data = feed?.data
    val summary = data ?: groups?.data?.entries("groups")?.firstOrNull { it.string("group_id") == id }
    GroupContent(id, feed, summary, draft, loaded, info, home)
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
    var quiet by remember(id) { mutableStateOf<String?>(null) }
    val items = remember(data, quiet) { unmarked(data?.let(::groupBubbles).orEmpty(), quiet) }
    // Unread until the newest message was on screen. Who comes back from the group's own pages finds their place again.
    var came by androidx.compose.runtime.saveable.rememberSaveable(id) { mutableStateOf(false) }
    val unread = remember(id, summary == null) {
        if (came || !data?.string("highlight_item_id").isNullOrEmpty()) 0 else summary?.optInt("unread_count") ?: 0
    }
    if (summary != null) SideEffect { came = true }
    val place = rememberChatPlace(id, unread, 200)
    val more = data?.optBoolean("has_earlier") == true
    val later = data?.optBoolean("has_later") == true
    val history = remember(items, place, place.ready, sent > 0) { place.rows(items, more, sent == 0) }
    val earlier = rememberEarlier(list, history, more, if (later || place.ready) 0 else place.missing(items)) { checkNotNull(feed).earlier() }
    LoadLater(list, history, later) { quiet = it; feed?.seek(it) }
    if (place.ready) place.Follow(list, history, later, (feed as? GroupFeed)?.depth)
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
    val places = remember(history) { placesOf(history) }
    var away by remember(id) { mutableStateOf(false) }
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
                copyPrivateText(context, "Messages", chosen.map { plainWords(copyText(it)) }.filter { it.isNotBlank() }.joinToString("\n"))
                picked = emptySet()
            }
            TelegramButton(R.drawable.msg_forward, "Forward") { forward = chosen.mapNotNull(::forwarded) }
            TranslateChosen(id, chosen, data?.optJSONObject("translate")) { picked = emptySet() }
        } else SearchHeader(search) {
            // The members and everything else about the group are behind its picture and name.
            Header(title, summary?.let(::groupSummary).orEmpty(), home, onTitleClick = info.takeIf { data != null }, face = { HeaderFace(face) }) {
                if (available) TelegramButton(R.drawable.msg_search, "Search messages",
                    enabled = draft.value.pending.isEmpty()) { search.edit("") }
                TranslateButton(id, data?.optJSONObject("translate"))
                GroupCallButton(id, feed)
            }
        }
        groupNotice(summary)?.let {
            Text(it, Modifier.padding(horizontal = 16.dp, vertical = 10.dp), color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        TranslateBar(id, data?.optJSONObject("translate"))
        Box(Modifier.fillMaxWidth().weight(1f).background(chatBackdrop())) {
            ChatPattern()
            when {
                feed == null -> Text("Group unavailable", Modifier.align(Alignment.Center))
                feed.failure -> Button(onClick = { feed.revision++ }, Modifier.align(Alignment.Center)) { Text("Retry") }
                data == null -> Unit
                !place.ready -> Unit
                history.isEmpty() -> Column(Modifier.align(Alignment.Center).padding(16.dp)) {
                    Surface(shape = MaterialTheme.shapes.large, color = MaterialTheme.colorScheme.surface.copy(alpha = .94f)) {
                        Box(Modifier.padding(18.dp)) {
                            GroupRoster(data, feed, if (send) "Start the conversation" else groupState(data))
                        }
                    }
                }
                else -> {
                    BoxWithConstraints(Modifier.fillMaxSize()) {
                    away = followMessages(list, history, sent, data.string("highlight_item_id"), quiet, maxHeight)
                    LazyColumn(Modifier.fillMaxSize(), state = list, reverseLayout = true,
                        contentPadding = PaddingValues(horizontal = 4.dp, vertical = 10.dp), verticalArrangement = Arrangement.spacedBy(2.dp, Alignment.Bottom)) {
                        items(history, key = { it.string("item_id") }) { item ->
                            if (isNewLine(item)) { NewMessagesLine(); return@items }
                            MessageBubble(item, info, true, send,
                                onInfo = messageInfoAction(HistoryScope(group = id), item),
                                onReply = { draft.value = draft.value.replyingTo(it) },
                                onSender = item.string("sender_id").takeIf { it.isNotBlank() }?.let { member ->
                                    ({ showPerson(PersonRef("group:$id", member, item.string("sender"), null)) })
                                },
                                onForward = { forward = listOf(it) },
                                quoteInYours = remember(item, history) { translatedQuote(item, history) },
                                extra = translateChoices(id, item, data?.optJSONObject("translate")),
                                onTranslate = { Translation.once(id, item.string("item_id")) },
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
                                place = places[item.string("item_id")] ?: Place.ALONE,
                                modifier = Modifier.animateItem(null, tween(160), null))
                        }
                        if (more) item { EarlierRow(earlier) }
                    }
                    }
                    DayAtTop(list, history)
                    if (away || later) NewestMessages(place.count) {
                        if (later) feed.seek(null)
                        scope.launch { list.animateScrollToItem(0) }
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
        else if (send && feed != null) Composer(id, draft, composer, { sent++ }, feed, page = history) { error = it }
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
