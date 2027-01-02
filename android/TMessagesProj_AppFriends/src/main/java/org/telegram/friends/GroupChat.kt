package org.telegram.friends

import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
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
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import app.shenzhen.friends.plugin.FriendsHost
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
    var notice by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(notice) {
        if (notice != null) {
            delay(2200)
            notice = null
        }
    }
    val account = (feed as? GroupFeed)?.account.orEmpty()
    val change = Changes.of(account, id)
    val composerFocus = remember(id, account) { ComposerFocus() }
    var pending by remember { mutableStateOf<PendingAction?>(null) }
    var picked by remember(id) { mutableStateOf(emptySet<String>()) }
    val context = LocalContext.current
    var busy by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    val showPerson = LocalShowPerson.current
    val list = rememberLazyListState()
    var sent by remember(id) { mutableIntStateOf(0) }
    var quiet by remember(id) { mutableStateOf<String?>(null) }
    val mark = remember(id) { JumpMark() }
    val jump: (String) -> Unit = remember(id, feed) { { item ->
        if (item == quiet) quiet = null
        if (item == feed?.data?.string("highlight_item_id")) mark.again() else feed?.seek(item)
    } }
    val messages = remember(data) { data?.let(::groupBubbles).orEmpty() }
    val items = remember(messages, quiet, mark.over) { withAlbums(unmarked(unmarked(messages, quiet), mark.over)) }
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
    LoadLater(list, remember(history) { history.filterNot(::aboutPeople) }, later) { quiet = it; feed?.seek(it) }
    if (place.ready) place.Follow(list, history, later, (feed as? GroupFeed)?.depth)
    val features = remember(data) { data?.optJSONArray("features")?.let { data.strings("features").toSet() }.orEmpty() }
    val sendable = remember(data) { groupSendable(data) }
    val reactions = remember(id, data) { reactionsIn("group:$id", data) }
    val chosen = remember(picked, messages) { messages.asReversed().filter { it.string("kind") in setOf("message", "transfer") && it.string("item_id") in picked } }
    val files = rememberFileActions({ forward = listOf(it) }) { error = it }
    val stickers = rememberStickerActions(id) { error = it }
    files.sticker = { stickers.making(it, context) }
    VoiceStops(id) { messages }
    BackHandler(picked.isNotEmpty()) { picked = emptySet() }
    val note = data?.string("files_note").orEmpty()
    val composer = remember(note) { JSONObject().put("placeholder", "Message").put("enabled", true)
        .put("max_text_bytes", GROUP_BYTES).put("send_label", "Send to group").put("files_note", note) }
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
    fun transfer(command: MessageCommand, failure: String) {
        scope.launch {
            error = null
            try { FriendsHost.call(command.name, command.arguments()) }
            catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { error = failure }
        }
    }
    val again = rememberRetry { error = it }
    val available = feed?.searchable == true && data?.string("state") in setOf("active", "unavailable")
    val search = rememberHistorySearch((feed as? GroupFeed)?.account.orEmpty(), HistoryScope(group = id),
        available, extended = available, query = { checkNotNull(feed).search(it) }, jump = jump)
    val found = rememberFound(search)
    val pins = rememberPins((feed as? GroupFeed)?.account.orEmpty(), "group:$id")
    pins.Follow(list, history, data?.string("highlight_item_id").orEmpty())
    mark.Follow(list, history, data?.string("highlight_item_id").orEmpty())
    val places = remember(history) { placesOf(history) }
    val unsent = remember(history) { notSentRuns(history) }
    val quotes = remember(messages, available) {
        if (!available) null else QuotedMessages(HistoryScope(group = id), messages, more, "", extended = true) { checkNotNull(feed).search(it) }
    }
    var away by remember(id) { mutableStateOf(false) }
    TranslateVisible(id, list, history, data?.optJSONObject("translate"))
    val target = groupReadTarget(data, newestIn(history.firstOrNull { !aboutPeople(it) && it.string("kind") != "day" }, data?.string("latest_history_id").orEmpty()))
    val focused = LocalWindowInfo.current.isWindowFocused
    val owner = LocalLifecycleOwner.current
    val first = history.firstOrNull()?.string("item_id")
    val visible by remember(list, first) {
        derivedStateOf {
            !list.isScrollInProgress && (first == null || list.layoutInfo.visibleItemsInfo.any {
                it.index == 0 && it.key == first && it.offset + it.size > 0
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
    val over = remember { OverChat() }
    ChatPage(over) {
        // Where nothing can be written any more, the reason stands in place of the field.
        val ended = groupNotice(summary)?.takeIf { !send && (groupOver(summary) || summary?.string("notice").orEmpty().isNotBlank()) }
        OverChatTop(over) {
        if (chosen.isNotEmpty()) ChatHeader(chosen.size.toString(), back = { picked = emptySet() }) {
            TelegramButton(R.drawable.msg_copy, "Copy") {
                copyPrivateText(context, "Messages", chosen.map { plainWords(copyText(it)) }.filter { it.isNotBlank() }.joinToString("\n"))
                picked = emptySet()
            }
            val taken = chosen.mapNotNull(::forwarded)
            if (taken.size == chosen.size) TelegramButton(R.drawable.msg_forward, "Forward") { forward = taken }
            TranslateChosen(id, chosen, data?.optJSONObject("translate")) { picked = emptySet() }
        } else SearchHeader(search) {
            // The members and everything else about the group are behind its picture and name.
            ChatHeader(title, summary?.let(::groupSummary).orEmpty(), home, onTitleClick = info.takeIf { data != null }, face = { HeaderFace(face) }) {
                SearchAndTranslate(id, data?.optJSONObject("translate"), available, draft.value.pending.isEmpty(), groupCall(id, feed)) {
                    composerFocus.cancel()
                    search.edit("")
                }
            }
        }
        if (ended == null) groupNotice(summary)?.let { ChatNote(it) }
        PinnedLine(pins, messages.takeIf { data != null }, jump)
        TranslateBar(id, data?.optJSONObject("translate"))
        }
        Box(Modifier.fillMaxWidth().weight(1f)) {
            when {
                feed == null -> Text("Group unavailable", Modifier.align(Alignment.Center).onPhoto())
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
                    LazyColumn(Modifier.fillMaxSize().behind(over), state = list, reverseLayout = true,
                        contentPadding = over.padding(4.dp, 10.dp), verticalArrangement = Arrangement.spacedBy(2.dp, Alignment.Bottom)) {
                        items(history, key = { it.string("item_id") }) { row ->
                            if (isNewLine(row)) { NewMessagesLine(); return@items }
                            val under: (@Composable () -> Unit)? = unsent[row.string("item_id")]?.let { { NotSentLine(it, again, chosen.isEmpty()) } }
                            AlbumOr(row, places[row.string("item_id")] ?: Place.ALONE, Modifier.animateItem(null, tween(160), null),
                                { showPerson(PersonRef("group:$id", it.string("sender_id"), it.string("sender"), null)) }, jump, quotes?.let { it::find }, under,
                                useQuote = { picked.isEmpty() }) { item, inAlbum ->
                            MessageBubble(item, info, true, send && change == null, inAlbum = inAlbum, under = under,
                                onFile = files.tap(item) { messages.asReversed() },
                                onQuote = jump,
                                findQuote = quotes?.let { it::find },
                                found = found,
                                onInfo = messageInfoAction(HistoryScope(group = id), item),
                                onReply = {
                                    draft.value = draft.value.replyingTo(it)
                                    composerFocus.reply(draft)
                                },
                                onSender = item.string("sender_id").takeIf { it.isNotBlank() }?.let { member ->
                                    ({ showPerson(PersonRef("group:$id", member, item.string("sender"), null)) })
                                },
                                onForward = { forward = listOf(it) },
                                quoteInYours = remember(item, history) { translatedQuote(item, history) },
                                chatTranslated = data?.optJSONObject("translate")?.optBoolean("on") == true,
                                extra = translateChoices(id, item, data?.optJSONObject("translate")) + pins.choices(item) + stickers.choices(item) + files.choices(item),
                                onTranslate = { Translation.once(id, item.string("item_id")) },
                                choices = reactions,
                                onReact = if ("react" !in features || item.string("history_id").isBlank() || !canReactTo(item)) null else { emoji, local ->
                                    change("react", item.string("history_id"), JSONObject().put("emoji", emoji).apply { if (local) put("local", true) }, "Couldn’t react. Try again.")
                                },
                                onSelect = {
                                    val key = item.string("item_id")
                                    picked = if (key in picked) picked - key else picked + key
                                },
                                selected = if (chosen.isEmpty()) null else item.string("item_id") in picked,
                                onAction = { action ->
                                    val command = messageCommand(item, action)
                                    if (ranOut(item, action)) error = tooLate(action.string("action"))
                                    else if (action.string("action") == "edit_message") {
                                        search.edit(null)
                                        Changes.begin(account, id, item)
                                        Changes.of(account, id)?.let { editing ->
                                            composerFocus.show { Changes.of(account, id) === editing }
                                        }
                                    }
                                    else if (action.string("action") in setOf("open", "open_file")) files.open(item, messages.asReversed())
                                    // Only gets what the person tapped.
                                    else if (command?.name == "accept_offer") transfer(command, "Couldn’t download this. Try again.")
                                    else if (command?.name == "retry_item") again.send(listOf(item))
                                    else if (command != null) pending =
                                        PendingAction(item.string("item_id"), command, action.optJSONObject("confirm"))
                                },
                                place = places[item.string("item_id")] ?: Place.ALONE,
                                modifier = Modifier.animateItem(null, tween(160), null))
                        } }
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
            if (search.list) SearchList(search, over)
            stickers.Note(Modifier.align(Alignment.BottomCenter).padding(12.dp))
            notice?.let {
                Snackbar(Modifier.align(Alignment.BottomCenter).padding(12.dp)) { Text(it) }
            }
        }
        OverChatColumn(over) {
            error?.let { Text(it, Modifier.fillMaxWidth().background(MaterialTheme.colorScheme.surface).padding(12.dp), color = MaterialTheme.colorScheme.error) }
            if (!search.visible) UpdateNotice()
            if (!search.visible && send && feed != null) Composer(id, draft, composer, {
                place.show()
                sent++
            }, composerFocus, feed, sendable, page = history, translate = data?.optJSONObject("translate"), change = change, show = jump) { error = it }
            else if (!search.visible) ended?.let { ChatNote(it, Modifier.keepClear()) }
        if (invited) Row(Modifier.fillMaxWidth().keepClear().padding(Sizes.fieldSide).floating(RoundedCornerShape(Sizes.capsuleCorner)).padding(horizontal = 10.dp, vertical = 4.dp),
            horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            OutlinedButton(onClick = { decline = true }, modifier = Modifier.weight(1f), enabled = !busy) { Text("Decline") }
            Button(onClick = { perform { feed.answer(true) } }, modifier = Modifier.weight(1f), enabled = !busy) { Text("Join group") }
        }
        if (search.visible) SearchControls(search)
        }
    }
    if (decline && invited) AlertDialog(onDismissRequest = { decline = false }, title = { Text("Decline group invitation?") }, text = { Text(if (distributed(data)) "You won’t join this group." else "The group can’t start unless everyone joins.") },
        confirmButton = { TextButton(onClick = { decline = false; perform { feed.answer(false) } }) { Text("Decline") } },
        dismissButton = { TextButton(onClick = { decline = false }) { Text("Cancel") } })
    pending?.let { operation ->
        ActionConfirmation(operation, { pending = null }) {
            pending = null
            if (!operation.stillOffered(JSONObject().put("items", JSONArray(messages))))
                error = if (operation.command.name == "recall_message") "This message can no longer be deleted for everyone." else "This action is no longer available."
            else if (operation.command.field == "transfer_id") transfer(operation.command, "Couldn’t do this. Try again.")
            else change(operation.command.name, operation.itemId, JSONObject(), "Couldn’t delete this message. Try again.")
        }
    }
    forward?.let { message ->
        ForwardDialog(message, { forward = null }) { name ->
            forward = null
            picked = emptySet()
            notice = "Forwarded to $name"
        }
    }
}
