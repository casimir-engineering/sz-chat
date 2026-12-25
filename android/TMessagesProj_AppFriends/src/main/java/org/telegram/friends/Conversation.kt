package org.telegram.friends

import android.text.InputType
import android.view.Gravity
import android.widget.EditText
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
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.widget.doAfterTextChanged
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject
import org.telegram.ui.Components.EditTextSuggestionsFix

@Composable
internal fun Conversation(id: String, highlight: String?, draft: MutableState<Draft>, ready: Boolean, preview: (String) -> Unit, home: () -> Unit,
                 answer: (FeedbackContact) -> Unit = {}, more: (JSONObject?) -> Unit) {
    val inbox by FriendsHost.list.collectAsState()
    val ownerId = inbox?.optJSONObject("footer")?.string("friends_id").orEmpty()
    var anchor by remember(id, ownerId, highlight) { mutableStateOf(highlight) }
    val search = rememberHistorySearch(ownerId, HistoryScope(direct = id), ready) { anchor = it }
    val firstRow = remember(id, inbox) {
        inbox?.entries("rows")?.firstOrNull { it.string("conversation_id") == id }
    }
    var snapshot by remember(id, ownerId, ready) { mutableStateOf<JSONObject?>(null) }
    val cached = remember(id, ownerId, ready, inbox) {
        if (ready && snapshot == null && anchor == null) recentChats.get(id, ready, inbox) else null
    }
    var pending by remember(id, ownerId, ready) { mutableStateOf<PendingAction?>(null) }
    var advancedItem by remember(id, ownerId, ready) { mutableStateOf<String?>(null) }
    var forward by remember(id, ownerId, ready) { mutableStateOf<List<Forwarded>?>(null) }
    var editing by remember(id, ownerId, ready) { mutableStateOf<JSONObject?>(null) }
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
    // A message found or quoted may be done already.
    LaunchedEffect(anchor) { if (anchor != null) channel?.openOnly = false }
    LaunchedEffect(id, ready, owner, ownerId, anchor, openOnly) {
        if (ready) owner.repeatOnLifecycle(Lifecycle.State.RESUMED) {
            try {
                val requested = anchor
                watchChat(id, requested, openOnly) { sub, data ->
                    if (anchor != requested || (channel?.openOnly == true) != openOnly) return@watchChat
                    subscription = sub
                    snapshot = data
                    if (!openOnly) recentChats.keep(ownerId, data, FriendsHost.ready.value, FriendsHost.list.value)
                }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                if (anchor != null) {
                    anchor = null
                    notice = "Message unavailable"
                } else error = e.message ?: "Couldn’t load this conversation."
            }
        }
    }
    val data = snapshot.takeIf { ready }
    val display = data ?: cached
    val header = data?.optJSONObject("header") ?: firstRow.takeIf { ready }
    // The row of the list is there at once, and has the same picture. A chat that isn't in the list brings its own.
    val face = remember(id, firstRow, header, data) {
        if (header == null) null else firstRow ?: JSONObject().put("conversation_id", id)
            .putOpt("avatar", header.optJSONObject("avatar")).putOpt("app", data?.optJSONObject("app"))
            .put("group", data?.optBoolean("group") == true)
    }
    val route = header?.optJSONObject("route")
    val request = data?.optJSONObject("request")
    val composer = remember(data) {
        data?.optJSONObject("composer")?.let { if (channel == null) it else JSONObject(it.toString()).put("max_characters", CHANNEL_CHARACTERS) }
    }
    // The chat says what can be done in it. Writing, files and quotes always work in the person's own chats.
    val linked = isLinkedRef(id)
    val features = remember(data) { data?.optJSONArray("features")?.let { data.strings("features").toSet() }.orEmpty() }
    val showPerson = LocalShowPerson.current
    val tapCard = rememberCardTaps(id) { error = it }
    VoiceStops(id)
    fun can(feature: String) = feature in features || !linked && feature == "quote"
    val chosen = remember(picked, data) { data?.entries("items").orEmpty().filter { it.string("item_id") in picked } }
    BackHandler(picked.isNotEmpty()) { picked = emptySet() }
    fun run(kind: String, fields: JSONObject, failure: String) {
        scope.launch {
            try { FriendsHost.call(kind, fields.put("conversation_id", id)) }
            catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { error = failure }
        }
    }
    editing?.let { item ->
        EditMessage(copyText(item), composer?.optInt("max_text_bytes", 32768) ?: 32768,
            if (channel == null) Int.MAX_VALUE else CHANNEL_CHARACTERS, { editing = null }) { text ->
            FriendsHost.call("edit_message", JSONObject().put("conversation_id", id).put("item_id", item.string("item_id")).put("text", text))
        }
    }
    deleting?.let { items ->
        DeleteHere(items.size, { deleting = null }) {
            picked = emptySet()
            for (item in items) run("delete_message_here", JSONObject().put("item_id", item),
                if (items.size == 1) "Couldn’t delete this message. Try again." else "Couldn’t delete every message. Try again.")
        }
    }
    pending?.let { operation ->
        ActionConfirmation(operation, { pending = null }) {
            if (pending == operation) {
                pending = null
                scope.launch {
                    try {
                        check(operation.stillOffered(snapshot)) { "This action is no longer available." }
                        FriendsHost.call(operation.command.name, operation.command.arguments().apply {
                            if (operation.command.name == "recall_message") put("conversation_id", id)
                        })
                    } catch (e: CancellationException) {
                        throw e
                    } catch (e: Exception) {
                        error = e.message ?: "Couldn’t perform that action."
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
        ForwardDialog(id, messages, { forward = null }) { name ->
            forward = null
            picked = emptySet()
            notice = "Forwarded to $name"
        }
    }
    channel?.Dialogs()
    Column(Modifier.fillMaxSize()) {
        if (chosen.isNotEmpty()) Header(chosen.size.toString(), back = { picked = emptySet() }) {
            val words = chosen.map(::copyText).filter { it.isNotBlank() }
            val messages = chosen.mapNotNull(::forwarded)
            if (words.isNotEmpty()) TelegramButton(R.drawable.msg_copy, "Copy") {
                copyPrivateText(context, "Messages", words.joinToString("\n"))
                picked = emptySet()
            }
            if (messages.size == chosen.size) TelegramButton(R.drawable.msg_forward, "Forward") { forward = messages }
            if (chosen.all(::canDeleteHere)) TelegramButton(R.drawable.msg_delete, "Delete") { deleting = picked }
        } else SearchHeader(search) {
            Header(header?.string("title") ?: "Chat",
                display?.optInt("member_count")?.takeIf { linked && it > 0 && display.optBoolean("group") }?.let(::peopleLabel)
                    ?: data?.optJSONObject("header")?.string("subtitle").orEmpty().ifBlank { route?.string("label").orEmpty() }
                        // How a friend is connected takes a moment to find out. Its place is kept, so that the name doesn't move.
                        .ifBlank { if (linked || request != null) "" else "\u200B" },
                home, connection(route, firstRow?.optJSONObject("found")),
                onTitleClick = if (ready && header != null) ({ more(request) }) else null,
                face = { HeaderFace(face) }) {
                if (channel != null && ready) FilterChip(openOnly, {
                    anchor = null
                    channel.openOnly = !openOnly
                    sent++
                }, { Text("Open") }, Modifier.padding(horizontal = 4.dp))
                if (ready && request == null) TelegramButton(R.drawable.msg_search, "Search messages",
                    enabled = draft.value.pending.isEmpty()) { search.edit("") }
                if (ready) DirectCallButton(firstRow)
            }
        }
        Box(Modifier.fillMaxWidth().weight(1f).background(chatBackdrop())) {
            ChatPattern()
            when {
                request != null -> Button(onClick = { more(request) }, modifier = Modifier.align(Alignment.Center)) {
                    Text(request.string("title").ifBlank { "Review friend request" })
                }
                display != null -> {
                    val history = remember(display) { display.entries("items").asReversed() }
                    val list = androidx.compose.foundation.lazy.rememberLazyListState()
                    val target = display.string("highlight_item_id")
                    val away = followMessages(list, history, sent, target)
                    TranslateVisible(id, list, history, data?.optJSONObject("translate"))
                    LazyColumn(Modifier.fillMaxSize(), state = list, reverseLayout = true,
                        contentPadding = PaddingValues(10.dp), verticalArrangement = Arrangement.spacedBy(4.dp, Alignment.Bottom)) {
                        items(history, key = { it.string("item_id") }) { item ->
                            MessageBubble(
                                item, { advancedItem = item.string("item_id") }, data != null, composer?.optBoolean("enabled") == true && can("quote"),
                                modifier = Modifier.animateItem(fadeInSpec = null, placementSpec = tween(160), fadeOutSpec = null),
                                onInfo = if (data != null && !linked) messageInfoAction(HistoryScope(direct = id), item) else null,
                                onReply = { draft.value = draft.value.replyingTo(it, item.string("item_id")) },
                                onForward = { forward = listOf(it) },
                                extra = tooLongToTranslate(item, data?.optJSONObject("translate")) + if (data == null) emptyList() else channel?.choices(item).orEmpty(),
                                footer = channel?.footer(item, answer),
                                chat = if (linked || data == null) "" else id,
                                onTranslate = { Translation.retry(id, item.string("item_id")) },
                                onQuote = { anchor = it },
                                onSender = item.string("sender_id").takeIf { isAppRef(id) && it.isNotBlank() }?.let { member ->
                                    ({ showPerson(PersonRef(id, member, item.string("sender"), item.optJSONObject("sender_avatar"))) })
                                },
                                onCard = if (data == null) null else ({ tapCard(item, it) }),
                                onReact = if (!can("react") || data == null) null else { emoji ->
                                    run("react", JSONObject().put("item_id", item.string("item_id")).put("emoji", emoji), "Couldn’t react. Try again.")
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
                                        action.string("action") == "edit_message" -> editing = item
                                        // Only fetches what the person tapped.
                                        linked && command?.name == "accept_offer" -> scope.launch {
                                            try { FriendsHost.call(command.name, command.arguments()) }
                                            catch (cancel: CancellationException) { throw cancel }
                                            catch (_: Exception) { error = "Couldn’t download this. Try again." }
                                        }
                                        command != null && needsConfirmation(action) ->
                                            pending = PendingAction(item.string("item_id"), command, action.optJSONObject("confirm"))
                                        action.string("action") in setOf("open", "open_file") ->
                                            runCatching { privatePreview(item, action, preview) }
                                                .onFailure { error = it.message ?: "Couldn’t preview this file." }
                                        else -> advancedItem = item.string("item_id")
                                    }
                                },
                            )
                        }
                        if (data?.optBoolean("has_earlier") == true) item {
                            TextButton(onClick = {
                                scope.launch {
                                    runCatching { FriendsHost.call("load_earlier", JSONObject().put("subscription", subscription)) }
                                        .onFailure { error = "Couldn’t load earlier messages." }
                                }
                            }) { Text("Show earlier messages") }
                        }
                    }
                    channel?.run { EmptyState(display) }
                    if (away || display.optBoolean("has_later")) NewestMessages {
                        if (display.optBoolean("has_later")) anchor = null
                        scope.launch { list.animateScrollToItem(0) }
                    }
                }
            }
            if (search.list) SearchList(search)
            notice?.let {
                Snackbar(Modifier.align(Alignment.BottomCenter).padding(12.dp)) { Text(it) }
            }
        }
        error?.let { Text(it, Modifier.padding(12.dp), color = MaterialTheme.colorScheme.error) }
        if (!search.visible) channel?.AnswerNote(remember(data, draft.value.quoted) {
            draft.value.quoted?.let { quoted -> data?.entries("items")?.firstOrNull { it.string("item_id") == quoted } }
        }, answer)
        if (search.visible) SearchControls(search)
        else if (composer?.optBoolean("visible") == true) Composer(id, draft, composer, {
            anchor = null
            sent++
        }, features = features.takeIf { linked }) { error = it }
    }
}

@Composable
internal fun BoxScope.NewestMessages(show: () -> Unit) {
    SmallFloatingActionButton(
        onClick = show,
        modifier = Modifier.align(Alignment.BottomEnd).keepClear().padding(8.dp),
        shape = androidx.compose.foundation.shape.CircleShape,
        containerColor = MaterialTheme.colorScheme.surface,
    ) {
        Icon(painterResource(R.drawable.msg_arrow_back), "Newest messages",
            Modifier.size(24.dp).rotate(-90f), tint = MaterialTheme.colorScheme.primary)
    }
}

@Composable
internal fun Composer(id: String, draftState: MutableState<Draft>, state: JSONObject, onSent: () -> Unit, group: GroupSession? = null,
                      features: Set<String>? = null, most: Int = 20, deliver: (suspend (Draft) -> Unit)? = null, report: (String?) -> Unit) {
    var draft by draftState
    var picking by remember(id) { mutableStateOf(false) }
    var sending by remember(id) { mutableStateOf(false) }
    val enabled by rememberUpdatedState(state.optBoolean("enabled"))
    val submitted by rememberUpdatedState(onSent)
    val paused = !sending && draft.pending.isNotEmpty()
    val scope = rememberCoroutineScope()
    val colors = MaterialTheme.colorScheme
    fun tooLong(draft: Draft) = if (state.has("max_characters"))
        draft.body.codePointCount(0, draft.body.length) > state.optInt("max_characters")
        else draft.text.toByteArray().size > state.optInt("max_text_bytes", 32768)
    val overLimit = remember(draft.text) { tooLong(draft) }
    var editor by remember { mutableStateOf<EditText?>(null) }
    val attaches = features == null || "photo" in features || "file" in features
    // Pictures being read that were pasted or came from the keyboard. Send waits for them.
    var reading by remember(id) { mutableIntStateOf(0) }
    LaunchedEffect(draft.reply?.quote) {
        if (draft.reply != null) {
            editor?.let { field ->
                field.requestFocus()
                field.context.getSystemService(android.view.inputmethod.InputMethodManager::class.java)
                    ?.showSoftInput(field, android.view.inputmethod.InputMethodManager.SHOW_IMPLICIT)
            }
        }
    }
    fun failure(e: Exception) {
        report(if (group != null) groupFailure(e, !distributed(group.data), sending = true) else e.message ?: "Couldn’t send. Please try again.")
    }

    // Only the first tap starts a drain. Keep the editor and input connection
    // alive while helper replies arrive, and never clear a later edit.
    fun drain() {
        if (sending || !enabled) return
        sending = true
        report(null)
        scope.launch {
            try {
                while (enabled) {
                    val message = draft.pending.firstOrNull() ?: break
                    if (deliver != null) deliver(message) else if (group != null) group.send(message) else message.send(id)
                    draft = draft.accepted(message)
                    submitted()
                }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                draft = draft.recover()
                failure(e)
            } finally {
                sending = false
            }
        }
    }
    fun submit() {
        if (!enabled || picking || reading > 0 || draft.empty || (!sending && draft.pending.isNotEmpty()) ||
            tooLong(draft)) return
        draft = draft.submit()
        // Clear synchronously: text typed before the next composition belongs
        // to the next message, even on a slow send.
        editor?.replaceBody("")
        drain()
    }
    val context = androidx.compose.ui.platform.LocalContext.current
    fun take(given: GivenPictures) {
        report(null)
        val much = when {
            group != null || !attaches -> "Photos can’t be sent in this chat."
            draft.files.size + given.uris.size <= most -> null
            most == 1 -> "Send one photo at a time."
            else -> "Attach up to 20 files at once."
        }
        if (much != null) return report(much)
        reading++
        scope.launch {
            try {
                val files = withContext(Dispatchers.IO) { keepPictures(context.applicationContext, given) }
                draft = draft.withFiles(draft.files + files)
            } catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { report("Couldn’t read this picture.") }
            finally { reading-- }
        }
    }
    if (paused) {
        val first = draft.pending.first()
        Row(Modifier.fillMaxWidth().padding(start = 12.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(first.body.ifBlank { first.files.firstOrNull()?.let(::fileLabel) ?: "Pending message" },
                Modifier.weight(1f), maxLines = 1, overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis)
            TextButton(onClick = {
                draft = draft.accepted(first).recover()
                report(null)
            }) { Text("Discard") }
            TextButton(onClick = ::drain, enabled = enabled) { Text(if (draft.pending.size > 1) "Retry all" else "Retry") }
        }
    }
    state.string("note").takeIf { it.isNotBlank() }?.let { Text(it, Modifier.padding(10.dp), fontSize = 13.sp) }
    draft.reply?.let { reply ->
        Row(Modifier.fillMaxWidth().padding(start = 12.dp, top = 5.dp, end = 4.dp),
            verticalAlignment = Alignment.CenterVertically) {
            Icon(painterResource(R.drawable.input_reply), "Replying to", Modifier.size(26.dp), tint = colors.primary)
            Box(Modifier.weight(1f).padding(horizontal = 10.dp)) { QuotedText(reply.quote, limit = 2) }
            TelegramButton(R.drawable.msg_cancel, "Dismiss reply", colors.onSurfaceVariant, enabled) {
                draft = draft.replyingTo(null)
            }
        }
    }
    if (features != null && "mention" in features) MentionChoices(id, draft.body) { draft = draft.withBody(it) }
    if (overLimit) Text("Message is too long.", Modifier.padding(8.dp), color = colors.error)
    val voice = rememberVoiceInput(id, draftState, group == null && (features == null || "voice" in features), enabled && !picking && reading == 0 && !paused,
        report, ::submit)
    if (draft.files.isNotEmpty() && !voice.holds) Row(Modifier.horizontalScroll(rememberScrollState()).padding(8.dp), verticalAlignment = Alignment.CenterVertically) {
        draft.files.forEach { file ->
            val shown = if (isPicture(file)) rememberPicture(file.path, 256) else null
            val remove = { draft = draft.withFiles(draft.files - file) }
            if (shown != null) Row(Modifier.padding(end = 6.dp).clip(androidx.compose.foundation.shape.RoundedCornerShape(8.dp))
                .background(colors.secondaryContainer).clickable(enabled, onClick = remove).semantics { contentDescription = "Remove photo" },
                verticalAlignment = Alignment.CenterVertically) {
                Image(shown, null, Modifier.size(52.dp), contentScale = androidx.compose.ui.layout.ContentScale.Crop)
                Text("×", Modifier.padding(horizontal = 12.dp), color = colors.onSecondaryContainer, fontSize = 22.sp)
            } else InputChip(selected = true, enabled = enabled, onClick = remove,
                modifier = Modifier.padding(end = 6.dp).semantics { contentDescription = "Remove ${fileLabel(file)}" },
                label = { Text(fileLabel(file) + "  ×") })
        }
    }
    VoiceRow(voice) { Row(Modifier.fillMaxWidth().keepClear().padding(horizontal = 4.dp, vertical = 5.dp), verticalAlignment = Alignment.CenterVertically) {
        Row(Modifier.weight(1f).underVoice(voice), verticalAlignment = Alignment.CenterVertically) {
        if (group != null || !attaches) Spacer(Modifier.width(12.dp)) else TelegramButton(R.drawable.input_attach, "Attach files", colors.onSurfaceVariant,
            enabled && !picking) {
            if (!picking) {
                picking = true
                report(null)
                scope.launch {
                    try {
                        val files = attachments()
                        if (features != null && "file" !in features && files.any { !isPicture(it) }) report("Only photos can be sent here.")
                        else if (draft.files.size + files.size > most) report(if (most == 1) "Send one photo at a time." else "Attach up to 20 files at once.")
                        else if (files.isNotEmpty()) draft = draft.withFiles(draft.files + files)
                    } catch (e: CancellationException) { throw e }
                    catch (e: Exception) { failure(e) }
                    finally { picking = false }
                }
            }
        }
        MessageEditor(draftState, state.string("placeholder"), enabled, take = ::take) { editor = it }
        }
        val sends = enabled && !picking && reading == 0 && !paused && !overLimit && !draft.empty && !voice.busy
        VoiceOrSend(voice, draft.empty, sends) {
            TelegramButton(R.drawable.send_plane_24, state.string("send_label").ifBlank { "Send" }, androidx.compose.ui.graphics.Color.White, sends, sendOnRelease = true, onClick = voice::sendDraft)
        }
    } }
}

internal fun isPicture(file: java.io.File) = file.extension.lowercase() in setOf("jpg", "jpeg", "png", "webp", "heic", "gif")

private val mention = Regex("""(?:^|\s)@([^\s@]{0,40})$""")

/** The members whose name begins like what is written after @. */
@Composable
private fun MentionChoices(id: String, body: String, choose: (String) -> Unit) {
    val typed = mention.find(body)?.groupValues?.get(1) ?: return
    val members = remember(id) { ChatMembers(id) }
    LaunchedEffect(members) { while (members.more && !members.failed) members.load() }
    val matches = remember(members.people, typed) {
        members.people.filter { !it.optBoolean("self") && found(typed, it.string("name")) }.take(30)
    }
    LazyColumn(Modifier.fillMaxWidth().heightIn(max = 190.dp)) {
        items(matches, key = { it.string("id") }) { person ->
            val name = person.string("name")
            Row(Modifier.fillMaxWidth().clickable { choose(body.dropLast(typed.length) + name + " ") }
                .padding(horizontal = 16.dp, vertical = 7.dp), verticalAlignment = Alignment.CenterVertically) {
                FriendsAvatar(person.optJSONObject("avatar") ?: remember(name) { initialsAvatar(name) }, 32.dp)
                Text(name, Modifier.padding(start = 12.dp), maxLines = 1, overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis)
            }
        }
    }
}

@Composable
internal fun RowScope.MessageEditor(draftState: MutableState<Draft>, placeholder: String, enabled: Boolean,
                                    memoryOnly: Boolean = false, take: ((GivenPictures) -> Unit)? = null, editor: (EditText) -> Unit = {}) {
    var draft by draftState
    val colors = MaterialTheme.colorScheme
    val messageSize = LocalAppearance.current.textSize.sp
    val forget = KeyboardPrivacy.of(androidx.compose.ui.platform.LocalContext.current).on
    AndroidView(factory = { context ->
        MessageField(context).apply {
            background = null
            if (memoryOnly) {
                isSaveEnabled = false
                importantForAutofill = android.view.View.IMPORTANT_FOR_AUTOFILL_NO
                if (android.os.Build.VERSION.SDK_INT >= 30) importantForContentCapture = android.view.View.IMPORTANT_FOR_CONTENT_CAPTURE_NO
            }
            gravity = Gravity.CENTER_VERTICAL
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_CAP_SENTENCES or InputType.TYPE_TEXT_FLAG_MULTI_LINE
            imeOptions = imeOptions or android.view.inputmethod.EditorInfo.IME_FLAG_NO_EXTRACT_UI or android.view.inputmethod.EditorInfo.IME_FLAG_NO_FULLSCREEN
            setTextClassifier(android.view.textclassifier.TextClassifier.NO_OP)
            maxLines = 6
            addTextChangedListener(EditTextSuggestionsFix())
            doAfterTextChanged {
                val text = it.toString()
                if (text != draft.body) draft = draft.withBody(text)
            }
        }
    }, update = {
        it.textSize = messageSize.value
        if (it.hint != placeholder) it.hint = placeholder
        if (it.isEnabled != enabled) it.isEnabled = enabled
        it.take = take
        it.forgetful(forget)
        it.setTextColor(colors.onSurface.toArgb())
        it.setHintTextColor(colors.onSurfaceVariant.toArgb())
        editor(it)
        if (it.text.toString() != draft.body) it.replaceBody(draft.body)
    }, modifier = Modifier.weight(1f).heightIn(min = 48.dp), shown = { draft.body.isEmpty() && isLabel(placeholder) })
}

private fun EditText.replaceBody(value: String) {
    beginBatchEdit()
    try {
        clearComposingText()
        text.replace(0, length(), value)
        setSelection(length())
    } finally { endBatchEdit() }
}
