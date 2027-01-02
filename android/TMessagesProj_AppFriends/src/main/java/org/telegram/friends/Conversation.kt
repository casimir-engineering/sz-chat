package org.telegram.friends

import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.tween
import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import org.json.JSONObject

@Composable
internal fun Conversation(id: String, highlight: String?, draft: MutableState<Draft>, ready: Boolean, home: () -> Unit,
                 answer: (FeedbackContact) -> Unit = {}, more: (JSONObject?) -> Unit) {
    val inbox by FriendsHost.list.collectAsState()
    val ownerId = inbox?.optJSONObject("footer")?.string("friends_id").orEmpty()
    var anchor by remember(id, ownerId, highlight) { mutableStateOf(highlight) }
    var quiet by remember(id, ownerId) { mutableStateOf<String?>(null) }
    var going by remember(id, ownerId, highlight) { mutableStateOf<Jump?>(null) }
    val depth = rememberChatDepth(id)
    val mark = remember(id, ownerId) { JumpMark() }
    val jump: (String) -> Unit = remember(id, ownerId, highlight) { { item ->
        if (item == quiet) quiet = null
        if (item == anchor) mark.again() else {
            going = going?.let { Jump(item, it.from, it.pages) } ?: Jump(item, anchor, depth.loaded)
            anchor = item
        }
    } }
    val search = rememberHistorySearch(ownerId, HistoryScope(direct = id), ready, jump = jump)
    val found = rememberFound(search)
    val pins = rememberPins(ownerId, id)
    val firstRow = remember(id, inbox) {
        val rows = inbox?.optJSONArray("rows") ?: return@remember null
        (0 until rows.length()).firstNotNullOfOrNull { index ->
            rows.optJSONObject(index)?.takeIf { it.string("conversation_id") == id }
        }
    }
    // Opening the chat marks it read, so this is what the list says before.
    val place = rememberChatPlace(id, if (highlight != null) 0 else firstRow?.optInt("unread_count") ?: 0)
    var snapshot by remember(id, ownerId, ready) { mutableStateOf<JSONObject?>(null) }
    // A preview can finish after opening while the inbox row is still the same.
    val readAtEntry = remember(id, ownerId) { firstRow?.optInt("unread_count") == 0 }
    val previewRevision = if (ready && readAtEntry && isLinkedRef(id) &&
        !depth.waiting && snapshot == null && anchor == null
    ) recentChats.revisions.collectAsState().value else 0L
    val cached = remember(id, ownerId, ready, inbox, previewRevision) {
        if (ready && !depth.waiting && snapshot == null && anchor == null) recentChats.get(id, ready, inbox) else null
    }
    var pending by remember(id, ownerId, ready) { mutableStateOf<PendingAction?>(null) }
    var advancedItem by remember(id, ownerId, ready) { mutableStateOf<String?>(null) }
    var forward by remember(id, ownerId, ready) { mutableStateOf<List<Forwarded>?>(null) }
    val change = Changes.of(ownerId, id)
    val composerFocus = remember(id, ownerId) { ComposerFocus() }
    var deleting by remember(id, ownerId, ready) { mutableStateOf<Set<String>?>(null) }
    var picked by remember(id, ownerId, ready) { mutableStateOf(emptySet<String>()) }
    var notice by remember { mutableStateOf<String?>(null) }
    var sent by remember { mutableIntStateOf(0) }
    LaunchedEffect(notice) {
        if (notice != null) {
            kotlinx.coroutines.delay(2200)
            notice = null
        }
    }
    var subscription by remember { mutableStateOf("") }
    var error by remember { mutableStateOf<String?>(null) }
    val owner = LocalLifecycleOwner.current
    val scope = rememberCoroutineScope()
    val context = androidx.compose.ui.platform.LocalContext.current
    val channel = rememberChannel(id) { error = it }
    val openOnly = channel?.openOnly == true
    // What was loaded belongs to one window of the chat.
    var depthOf by remember(id, ownerId) { mutableStateOf(highlight) }
    // A message found or quoted may be done already.
    LaunchedEffect(anchor) { if (anchor != null) channel?.openOnly = false }
    // The message was deleted here meanwhile. The chat stays where it is, with what was loaded.
    fun stay() {
        val was = going ?: return
        going = null
        depthOf = was.from
        depth.back(was.pages)
        anchor = was.from
        notice = "Message unavailable"
    }
    LaunchedEffect(id, ready, owner, ownerId, anchor, openOnly) {
        if (ready) owner.repeatOnLifecycle(Lifecycle.State.RESUMED) {
            try {
                val requested = anchor
                if (requested != depthOf) { depthOf = requested; depth.reset() }
                depth.begin()
                var last: JSONObject? = null
                watchChat(id, requested, openOnly) { sub, data ->
                    if (anchor != requested || (channel?.openOnly == true) != openOnly) return@watchChat
                    if (subscription != sub) {
                        subscription = sub
                        launch { depth.again({ FriendsHost.call("load_earlier", JSONObject().put("subscription", sub)) }) { last?.let { snapshot = it } } }
                    }
                    if (requested != null && going?.to == requested && data.string("highlight_item_id").isEmpty()) {
                        stay()
                        return@watchChat
                    }
                    going = null
                    last = data
                    if (!depth.accept(data.optJSONArray("items"), data.optBoolean("has_earlier"))) return@watchChat
                    snapshot = data
                    if (!openOnly) recentChats.keep(this, ownerId, data)
                }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                if (going != null && going?.to == anchor) stay()
                else if (anchor != null) {
                    anchor = null
                    notice = "Message unavailable"
                } else error = e.message ?: "Couldn’t load this conversation."
            }
        }
    }
    val data = snapshot.takeIf { ready }
    val display = data ?: cached
    // Share one authoritative page per snapshot. Preview rows are for display only.
    val liveRows = remember(data) { data?.entries("items") }
    val header = data?.optJSONObject("header") ?: firstRow.takeIf { ready }
    val translate = remember(data) { chatTranslate(data) }
    // The row of the list is there at once, and has the same picture. A chat that isn't in the list brings its own.
    val face = remember(id, firstRow, header, data) {
        if (header == null) null else firstRow ?: JSONObject().put("conversation_id", id)
            .putOpt("avatar", header.optJSONObject("avatar")).putOpt("app", data?.optJSONObject("app"))
            .put("group", data?.optBoolean("group") == true)
    }
    val route = header?.optJSONObject("route")
    val here = presenceLine(data ?: firstRow, route)
    val request = data?.optJSONObject("request")
    // The copy goes as soon as the chat's row changes, but somebody may be writing by then. So the field stays until the chat is here.
    val kept = remember(id, ownerId, ready) { arrayOfNulls<JSONObject>(1) }
    if (cached != null) kept[0] = cached
    // A late tail may supply the field without deciding which unread row to show.
    if (!readAtEntry && ready && isLinkedRef(id) && !depth.waiting &&
        data == null && anchor == null && kept[0] == null
    ) {
        val revision by recentChats.revisions.collectAsState()
        kept[0] = remember(id, ownerId, inbox, revision) { recentChats.get(id, ready, inbox) }
    }
    val writing = data ?: kept[0]
    val composer = remember(writing) {
        writing?.optJSONObject("composer")?.let { if (channel == null) it else JSONObject(it.toString()).put("max_characters", CHANNEL_CHARACTERS) }
    }
    // The chat says what can be done in it. Writing, files and quotes always work in the person's own chats.
    val linked = isLinkedRef(id)
    val features = remember(writing) { writing?.optJSONArray("features")?.let { writing.strings("features").toSet() }.orEmpty() }
    val reactions = remember(id, data) { reactionsIn(id, data) }
    val showPerson = LocalShowPerson.current
    val compare = LocalCompare.current
    val (tapCard, linkError) = rememberCardTaps(id, ownerId, liveRows.orEmpty(),
        linkReady = { notice = "Link is ready. Tap the card to open it." }) { error = it }
    val files = rememberFileActions({ forward = listOf(it) }) { error = it }
    val stickers = rememberStickerActions(id) { error = it }
    files.sticker = { stickers.making(it, context) }
    VoiceStops(id) { liveRows.orEmpty() }
    fun can(feature: String) = feature in features || !linked && feature == "quote"
    val chosen = remember(picked, liveRows) {
        if (picked.isEmpty()) emptyList() else liveRows.orEmpty().filter { it.string("item_id") in picked }
    }
    val draftQueueEmpty by remember(draft) {
        derivedStateOf(structuralEqualityPolicy()) { draft.value.pending.isEmpty() }
    }
    BackHandler(picked.isNotEmpty()) { picked = emptySet() }
    fun run(kind: String, fields: JSONObject, failure: String) {
        scope.launch {
            try { FriendsHost.call(kind, fields.put("conversation_id", id)) }
            catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { error = failure }
        }
    }
    deleting?.let { items ->
        DeleteHere(items.size, afterDeleting(data?.entries("items").orEmpty().filter { it.string("item_id") in items }), { deleting = null }) {
            picked = emptySet()
            for (item in items) run("delete_message_here", JSONObject().put("item_id", item),
                if (items.size == 1) "Couldn’t delete this message. Try again." else "Couldn’t delete every message. Try again.")
        }
    }
    val again = rememberRetry { error = it }
    pending?.let { operation ->
        ActionConfirmation(operation, { pending = null }) {
            if (pending == operation) {
                pending = null
                val late = tooLate(operation.command.name)
                scope.launch {
                    try {
                        check(operation.stillOffered(snapshot)) { if (operation.command.name in forAWhile) late else "This action is no longer available." }
                        FriendsHost.call(operation.command.name, operation.command.arguments().apply {
                            if (operation.command.name == "recall_message") put("conversation_id", id)
                        })
                    } catch (e: CancellationException) {
                        throw e
                    } catch (e: Exception) {
                        error = if (operation.command.name in forAWhile && (e as? app.shenzhen.friends.plugin.FriendsException)?.code == "stale") late
                            else e.message ?: "Couldn’t perform that action."
                    }
                }
            }
        }
    }
    advancedItem?.let { itemId ->
        val item = data?.entries("items")?.singleOrNull { it.string("item_id") == itemId }
        if (item != null) TransferOptions(item, { advancedItem = null }) { kind, fields ->
            advancedItem = null
            scope.launch {
                try {
                    FriendsHost.call(kind, fields)
                } catch (failure: CancellationException) {
                    throw failure
                } catch (failure: Exception) {
                    error = failure.message ?: "Couldn’t perform that action."
                }
            }
        }
    }
    forward?.let { messages ->
        ForwardDialog(messages, { forward = null }) { name ->
            forward = null
            picked = emptySet()
            notice = "Forwarded to $name"
        }
    }
    channel?.Dialogs()
    val over = remember { OverChat() }
    ChatPage(over) {
        OverChatTop(over) {
        if (chosen.isNotEmpty()) ChatHeader(chosen.size.toString(), back = { picked = emptySet() }) {
            val words = chosen.map { plainWords(copyText(it)) }.filter { it.isNotBlank() }
            val messages = chosen.mapNotNull(::forwarded)
            if (words.isNotEmpty()) TelegramButton(R.drawable.msg_copy, "Copy") {
                copyPrivateText(context, "Messages", words.joinToString("\n"))
                picked = emptySet()
            }
            if (messages.size == chosen.size) TelegramButton(R.drawable.msg_forward, "Forward") { forward = messages }
            TranslateChosen(id, chosen, translate) { picked = emptySet() }
            if (chosen.all(::canDeleteHere)) TelegramButton(R.drawable.msg_delete, "Delete") { deleting = picked }
        } else SearchHeader(search) {
            val waits = isAppRef(id) && LinkState.of(inbox)[id.removePrefix("app:").substringBefore(':')]?.waits == true
            ChatHeader(header?.string("title") ?: "Chat",
                if (waits) "Waiting for connection…" else display?.optInt("member_count")?.takeIf { linked && it > 0 && display.optBoolean("group") }?.let(::peopleLabel)
                    ?: data?.optJSONObject("header")?.string("subtitle").orEmpty().ifBlank { route?.string("label").orEmpty() }
                        // How a friend is connected takes a moment to find out. Its place is kept, so that the name doesn't move.
                        .ifBlank { if (linked || request != null) "" else "\u200B" },
                home, if (waits) null else connection(route, firstRow?.optJSONObject("found")),
                status = if (waits || here == null) null else ({ PresenceLine(here) }),
                onTitleClick = if (ready && header != null) ({ more(request) }) else null,
                face = { HeaderFace(face) }) {
                if (channel != null && ready) FilterChip(openOnly, {
                    anchor = null
                    channel.openOnly = !openOnly
                    sent++
                }, { Text("Open") }, Modifier.padding(horizontal = 4.dp))
                SearchAndTranslate(id, translate, ready && request == null, draftQueueEmpty,
                    if (ready) directCall(firstRow) else null) { composerFocus.cancel(); search.edit("") }
            }
        }
        PinnedLine(pins, liveRows, jump)
        TranslateBar(id, translate)
        }
        Box(Modifier.fillMaxWidth().weight(1f)) {
            if (linked && ready && request == null && error == null && !search.visible &&
                (display == null || !place.ready)
            ) {
                Text("Loading messages…", Modifier.align(Alignment.Center).background(
                    MaterialTheme.colorScheme.surface, MaterialTheme.shapes.medium
                ).padding(horizontal = 12.dp, vertical = 6.dp), style = MaterialTheme.typography.bodyMedium)
            }
            when {
                request != null -> Button(onClick = { more(request) }, modifier = Modifier.align(Alignment.Center)) {
                    Text(request.string("title").ifBlank { "Review friend request" })
                }
                display != null -> {
                    val items = remember(display, quiet, mark.over) { withAlbums(unmarked(unmarked((liveRows ?: display.entries("items")).asReversed(), quiet), mark.over)) }
                    val more = data?.optBoolean("has_earlier") == true
                    val later = display.optBoolean("has_later")
                    val history = remember(items, place, place.ready, sent > 0) { place.rows(items, more || data == null, sent == 0) }
                    val list = androidx.compose.foundation.lazy.rememberLazyListState()
                    val target = display.string("highlight_item_id")
                    val places = remember(history) { placesOf(history) }
                    val unsent = remember(history) { notSentRuns(history) }
                    val quotes = remember(data) { data?.let {
                        val capabilities = FriendsHost.helperCapabilities()
                        val quoteOriginal = isAppRef(id) && "chats.quote_original" in capabilities
                        val group = it.optBoolean("group")
                        QuotedMessages(HistoryScope(direct = id), liveRows.orEmpty().asReversed(), more, if (group) "" else header?.string("title").orEmpty(),
                            "groups.search" in capabilities, linkedGroup = group && isAppRef(id), quoteOriginal = quoteOriginal) { query ->
                            FriendsHost.call("search_messages", query)
                        }
                    } }
                    val quoteUnavailable: (() -> Unit)? = if (isAppRef(id)) ({ notice = "Message unavailable" }) else null
                    val earlier = rememberEarlier(list, history, more, if (later || place.ready) 0 else place.missing(items)) {
                        depth.page { FriendsHost.call("load_earlier", JSONObject().put("subscription", subscription)) }
                    }
                    if (!place.ready) return@Box
                    LoadLater(list, history, later) { if (going == null) { quiet = it; anchor = it } }
                    TranslateVisible(id, list, history, translate)
                    place.Follow(list, history, later, depth)
                    pins.Follow(list, history, target)
                    mark.Follow(list, history, target)
                    if (data != null && !linked && channel == null) TellSeen(id, list, history, search.list || forward != null)
                    var away by remember { mutableStateOf(false) }
                    BoxWithConstraints(Modifier.fillMaxSize()) {
                    away = followMessages(list, history, sent, target, quiet, maxHeight)
                    LazyColumn(Modifier.fillMaxSize().behind(over), state = list, reverseLayout = true,
                        contentPadding = over.padding(4.dp, 10.dp), verticalArrangement = Arrangement.spacedBy(2.dp, Alignment.Bottom)) {
                        items(history, key = { it.string("item_id") }) { row ->
                            if (isNewLine(row)) { NewMessagesLine(); return@items }
                            val under: (@Composable () -> Unit)? = unsent[row.string("item_id")]?.let { { NotSentLine(it, again, chosen.isEmpty()) } }
                            AlbumOr(row, places[row.string("item_id")] ?: Place.ALONE,
                            Modifier.animateItem(fadeInSpec = null, placementSpec = tween(160), fadeOutSpec = null),
                            if (isAppRef(id)) ({ showPerson(PersonRef(id, it.string("sender_id"), it.string("sender"), it.optJSONObject("sender_avatar"))) }) else null, jump, quotes?.let { it::find }, under, quoteUnavailable,
                                useQuote = { picked.isEmpty() }) { item, inAlbum ->
                            MessageBubble(
                                item, { advancedItem = item.string("item_id") }, data != null, change == null && composer?.optBoolean("enabled") == true && can("quote"),
                                modifier = Modifier.animateItem(fadeInSpec = null, placementSpec = tween(160), fadeOutSpec = null),
                                inAlbum = inAlbum, under = under,
                                onInfo = if (data != null && !linked) messageInfoAction(HistoryScope(direct = id), item) else null,
                                onReply = {
                                    draft.value = draft.value.replyingTo(it, item.string("item_id"))
                                    composerFocus.reply(draft)
                                },
                                onForward = { forward = listOf(it) },
                                extra = translateChoices(id, item, translate) + if (data == null) emptyList() else pins.choices(item) + stickers.choices(item) + files.choices(item) + channel?.choices(item).orEmpty(),
                                footer = channel?.footer(item, answer),
                                place = places[item.string("item_id")] ?: Place.ALONE,
                                onFile = if (data == null) null else files.tap(item) { liveRows.orEmpty() },
                                openPicture = if (data == null || inAlbum) null else ({ source ->
                                    files.open(item, liveRows.orEmpty(), source)
                                }),
                                chat = if (linked) "" else id,
                                oneTap = linked,
                                onTranslate = { Translation.once(id, item.string("item_id")) },
                                onQuote = jump,
                                findQuote = quotes?.let { it::find },
                                quoteUnavailable = quoteUnavailable,
                                found = found,
                                quoteInYours = remember(item, history) { translatedQuote(item, history) },
                                chatTranslated = shownTranslated(display?.optJSONObject("translate")),
                                onSender = item.string("sender_id").takeIf { isAppRef(id) && it.isNotBlank() }?.let { member ->
                                    ({ showPerson(PersonRef(id, member, item.string("sender"), item.optJSONObject("sender_avatar"))) })
                                },
                                onCard = if (data == null) null else ({ tapCard(item, it) }),
                                choices = reactions,
                                onReact = if (!can("react") || data == null || !canReactTo(item)) null else { emoji, local ->
                                    run("react", JSONObject().put("item_id", item.string("item_id")).put("emoji", emoji).apply { if (local) put("local", true) }, "Couldn’t react. Try again.")
                                },
                                onDelete = if (data == null || !canDeleteHere(item)) null else ({ deleting = setOf(item.string("item_id")) }),
                                onSelect = if (data == null) null else ({
                                    val key = item.string("item_id")
                                    picked = if (key in picked) picked - key else picked + key
                                }),
                                selected = if (chosen.isEmpty()) null else item.string("item_id") in picked,
                                onAction = { action ->
                                    val command = messageCommand(item, action)
                                    when {
                                        ranOut(item, action) -> error = tooLate(action.string("action"))
                                        action.string("action") == "edit_message" -> {
                                            search.edit(null)
                                            Changes.begin(ownerId, id, item)
                                            Changes.of(ownerId, id)?.let { editing ->
                                                composerFocus.show { Changes.of(ownerId, id) === editing }
                                            }
                                        }
                                        action.string("action") == "load_item" -> scope.launch {
                                            try { FriendsHost.call("load_item", JSONObject().put("conversation_id", id).put("item_id", item.string("item_id"))) }
                                            catch (cancel: CancellationException) { throw cancel }
                                            catch (failure: Exception) { error = (failure as? app.shenzhen.friends.plugin.FriendsException)?.message ?: "Couldn’t load this. Try again." }
                                        }
                                        // Only fetches what the person tapped.
                                        (linked || item.optJSONObject("get") != null) && command?.name == "accept_offer" -> scope.launch {
                                            try { FriendsHost.call(command.name, command.arguments()) }
                                            catch (cancel: CancellationException) { throw cancel }
                                            catch (_: Exception) { error = "Couldn’t download this. Try again." }
                                        }
                                        command?.name == "fetch_from_friend" || command?.name == "fetch_from_device" -> scope.launch {
                                            try { FriendsHost.call(command.name, command.arguments()) }
                                            catch (cancel: CancellationException) { throw cancel }
                                            catch (failure: Exception) { error = (failure as? app.shenzhen.friends.plugin.FriendsException)?.message ?:
                                                if (command.name == "fetch_from_device") "Couldn’t download this. Try again." else "Couldn’t get this file again. Try again." }
                                        }
                                        command?.name == "retry_item" -> again.send(listOf(item))
                                        command != null && needsConfirmation(action) ->
                                            pending = PendingAction(item.string("item_id"), command, action.optJSONObject("confirm"))
                                        action.string("action") in setOf("open", "open_file") ->
                                            files.open(item, liveRows.orEmpty())
                                        else -> advancedItem = item.string("item_id")
                                    }
                                },
                            )
                        } }
                        if (more) item { EarlierRow(earlier) }
                    }
                    }
                    DayAtTop(list, history)
                    channel?.run { EmptyState(display) }
                    if (linked && channel == null && data != null && !later && history.isEmpty()) NothingHereYet(id, data?.optJSONObject("app")?.string("name").orEmpty())
                    if (away || later) NewestMessages(place.count) {
                        if (later) anchor = null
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
            (error ?: linkError)?.let {
                Text(it, Modifier.fillMaxWidth().background(MaterialTheme.colorScheme.surface).padding(12.dp), color = MaterialTheme.colorScheme.error)
            }
            Column(Modifier.fillMaxWidth().background(MaterialTheme.colorScheme.surface)) {
                if (!search.visible && change == null && channel != null) {
                    val quoteId by remember(draft) {
                        derivedStateOf(structuralEqualityPolicy()) { draft.value.quoted }
                    }
                    val quoted = remember(liveRows, quoteId) {
                        quoteId?.let { id -> liveRows?.firstOrNull { it.string("item_id") == id } }
                    }
                    channel.AnswerNote(quoted, answer)
                }
                if (!search.visible) {
                    NeedsYouLine(id)
                    CompareLine(data?.optJSONObject("compare_waiting")) { compare(id, header?.string("title").orEmpty()) }
                }
            }
            if (!search.visible) UpdateNotice(data)
            if (!search.visible && composer != null && (change != null || composer.optBoolean("visible"))) Composer(id, draft, composer, {
                anchor = null
                // This send returns to the tail, so it no longer needs the first unread position.
                if (channel == null) place.show()
                sent++
            }, composerFocus, features = features.takeIf { linked }, page = liveRows.orEmpty(),
                translate = translate, change = change, show = jump) { error = it }
            if (search.visible) SearchControls(search)
        }
    }
}

/** In a [chat] of the linked app [name] that has brought no message so far. */
@Composable
private fun BoxScope.NothingHereYet(chat: String, name: String) {
    val older = rememberOlder(chat.split(':').getOrNull(1))?.takeIf { it.canStart && it.ways.isNotEmpty() }
    val bring = LocalBringOlder.current
    Surface(Modifier.align(Alignment.Center).padding(24.dp).widthIn(max = 320.dp), shape = MaterialTheme.shapes.large,
        color = MaterialTheme.colorScheme.surface.copy(alpha = .94f)) {
        Column(Modifier.padding(18.dp), Arrangement.spacedBy(4.dp), Alignment.CenterHorizontally) {
            Text("No messages here yet", fontSize = 16.sp, fontWeight = FontWeight.Medium)
            if (older != null) {
                Text("New messages appear here. If your phone has older ones, you can bring them.", fontSize = 14.sp, lineHeight = 19.sp,
                    textAlign = TextAlign.Center, color = MaterialTheme.colorScheme.onSurfaceVariant)
                TextButton({ bring(older.app, chat) }) { Text("Bring older messages") }
            } else Text(if (name.isBlank()) "New messages appear here. Older ones may not be here yet."
                else "New messages appear here. Older ones may not be here yet: look for them in $name.",
                fontSize = 14.sp, lineHeight = 19.sp, textAlign = TextAlign.Center, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}
