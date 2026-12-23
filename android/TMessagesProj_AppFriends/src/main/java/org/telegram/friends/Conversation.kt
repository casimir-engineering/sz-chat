package org.telegram.friends

import android.text.InputType
import android.view.Gravity
import android.widget.EditText
import androidx.compose.animation.core.tween
import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.widget.doAfterTextChanged
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import org.json.JSONObject
import org.telegram.ui.Components.EditTextSuggestionsFix

@Composable
fun Conversation(id: String, highlight: String?, draft: MutableState<Draft>, ready: Boolean, preview: (String) -> Unit, home: () -> Unit, more: (JSONObject?) -> Unit) {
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
    var forward by remember(id, ownerId, ready) { mutableStateOf<String?>(null) }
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
    LaunchedEffect(id, ready, owner, ownerId, anchor) {
        if (ready) owner.repeatOnLifecycle(Lifecycle.State.RESUMED) {
            try {
                val requested = anchor
                watchChat(id, requested) { sub, data ->
                    if (anchor != requested) return@watchChat
                    subscription = sub
                    snapshot = data
                    recentChats.keep(ownerId, data, FriendsHost.ready.value, FriendsHost.list.value)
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
    val route = header?.optJSONObject("route")
    val request = data?.optJSONObject("request")
    val composer = data?.optJSONObject("composer")
    pending?.let { operation ->
        ActionConfirmation(operation, { pending = null }) {
            if (pending == operation) {
                pending = null
                scope.launch {
                    try {
                        check(operation.stillOffered(snapshot)) { "This action is no longer available." }
                        FriendsHost.call(operation.command.name, operation.command.arguments())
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
    forward?.let { message ->
        ForwardDialog(id, message, { forward = null }) { name ->
            forward = null
            notice = "Forwarded to $name"
        }
    }
    Column(Modifier.fillMaxSize()) {
        SearchHeader(search) {
            Header(header?.string("title") ?: "Chat",
                data?.optJSONObject("header")?.string("subtitle").orEmpty().ifBlank { route?.string("label").orEmpty() },
                home, connection(route, firstRow?.optJSONObject("found")),
                onTitleClick = if (ready && header != null) ({ more(request) }) else null) {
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
                    LazyColumn(Modifier.fillMaxSize(), state = list, reverseLayout = true,
                        contentPadding = PaddingValues(10.dp), verticalArrangement = Arrangement.spacedBy(4.dp, Alignment.Bottom)) {
                        items(history, key = { it.string("item_id") }) { item ->
                            MessageBubble(
                                item, { advancedItem = item.string("item_id") }, data != null, composer?.optBoolean("enabled") == true,
                                modifier = Modifier.animateItem(fadeInSpec = null, placementSpec = tween(160), fadeOutSpec = null),
                                onInfo = if (data != null) messageInfoAction(HistoryScope(direct = id), item) else null,
                                onReply = { draft.value = draft.value.replyingTo(it) },
                                onForward = { forward = it },
                                onAction = { action ->
                                    val command = messageCommand(item, action)
                                    when {
                                        command != null && needsConfirmation(action) ->
                                            pending = PendingAction(item.string("item_id"), command)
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
                    if (away || display.optBoolean("has_later")) SmallFloatingActionButton(
                        onClick = {
                            if (display.optBoolean("has_later")) anchor = null
                            scope.launch { list.animateScrollToItem(0) }
                        },
                        modifier = Modifier.align(Alignment.BottomEnd).padding(8.dp),
                        shape = androidx.compose.foundation.shape.CircleShape,
                        containerColor = MaterialTheme.colorScheme.surface,
                    ) {
                        Icon(painterResource(R.drawable.msg_arrow_back), "Newest messages",
                            Modifier.size(24.dp).rotate(-90f), tint = MaterialTheme.colorScheme.primary)
                    }
                }
            }
            if (search.list) SearchList(search)
            notice?.let {
                Snackbar(Modifier.align(Alignment.BottomCenter).padding(12.dp)) { Text(it) }
            }
        }
        error?.let { Text(it, Modifier.padding(12.dp), color = MaterialTheme.colorScheme.error) }
        if (search.visible) SearchControls(search)
        else if (composer?.optBoolean("visible") == true) Composer(id, draft, composer, {
            anchor = null
            sent++
        }) { error = it }
    }
}

@Composable
internal fun Composer(id: String, draftState: MutableState<Draft>, state: JSONObject, onSent: () -> Unit, group: GroupSession? = null, report: (String?) -> Unit) {
    var draft by draftState
    var picking by remember(id) { mutableStateOf(false) }
    var sending by remember(id) { mutableStateOf(false) }
    val enabled by rememberUpdatedState(state.optBoolean("enabled"))
    val submitted by rememberUpdatedState(onSent)
    val paused = !sending && draft.pending.isNotEmpty()
    val scope = rememberCoroutineScope()
    val colors = MaterialTheme.colorScheme
    val bytes = remember(draft.text) { draft.text.toByteArray().size }
    val overLimit = bytes > state.optInt("max_text_bytes", 32768)
    var editor by remember { mutableStateOf<EditText?>(null) }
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
                    if (group != null) group.send(message) else message.send(id)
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
        if (!enabled || picking || draft.empty || (!sending && draft.pending.isNotEmpty()) ||
            draft.text.toByteArray().size > state.optInt("max_text_bytes", 32768)) return
        draft = draft.submit()
        // Clear synchronously: text typed before the next composition belongs
        // to the next message, even on a slow send.
        editor?.replaceBody("")
        drain()
    }
    if (paused) {
        val first = draft.pending.first()
        Row(Modifier.fillMaxWidth().padding(start = 12.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(first.body.ifBlank { first.files.firstOrNull()?.name ?: "Pending message" },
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
    if (overLimit) Text("Message is too long.", Modifier.padding(8.dp), color = colors.error)
    if (draft.files.isNotEmpty()) Row(Modifier.horizontalScroll(rememberScrollState()).padding(8.dp)) {
        draft.files.forEach { file ->
            InputChip(selected = true, enabled = enabled, onClick = { draft = draft.withFiles(draft.files - file) },
                label = { Text(file.name + "  ×") })
        }
    }
    Row(Modifier.fillMaxWidth().padding(horizontal = 4.dp, vertical = 5.dp), verticalAlignment = Alignment.CenterVertically) {
        if (group != null) Spacer(Modifier.width(12.dp)) else TelegramButton(R.drawable.input_attach, "Attach files", colors.onSurfaceVariant,
            enabled && !picking) {
            if (!picking) {
                picking = true
                report(null)
                scope.launch {
                    try {
                        val files = attachments()
                        if (draft.files.size + files.size > 20) report("Attach up to 20 files at once.")
                        else if (files.isNotEmpty()) draft = draft.withFiles(draft.files + files)
                    } catch (e: CancellationException) { throw e }
                    catch (e: Exception) { failure(e) }
                    finally { picking = false }
                }
            }
        }
        MessageEditor(draftState, state.string("placeholder"), enabled) { editor = it }
        if (draft.empty && group == null) VoiceRecorder(enabled && !picking && !sending && !paused,
            { file -> draft = draft.withFiles(listOf(file)) }, report)
        else TelegramButton(R.drawable.msg_send, state.string("send_label").ifBlank { "Send" },
            enabled = enabled && !picking && !paused && !overLimit && !draft.empty, sendOnRelease = true, onClick = ::submit)
    }
}

@Composable
internal fun RowScope.MessageEditor(draftState: MutableState<Draft>, placeholder: String, enabled: Boolean,
                                    memoryOnly: Boolean = false, editor: (EditText) -> Unit = {}) {
    var draft by draftState
    val colors = MaterialTheme.colorScheme
    val messageSize = LocalAppearance.current.textSize.sp
    AndroidView(factory = { context ->
        EditText(context).apply {
            background = null
            if (memoryOnly) {
                isSaveEnabled = false
                importantForAutofill = android.view.View.IMPORTANT_FOR_AUTOFILL_NO
                if (android.os.Build.VERSION.SDK_INT >= 30) importantForContentCapture = android.view.View.IMPORTANT_FOR_CONTENT_CAPTURE_NO
            }
            gravity = Gravity.CENTER_VERTICAL
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_CAP_SENTENCES or InputType.TYPE_TEXT_FLAG_MULTI_LINE
            imeOptions = imeOptions or android.view.inputmethod.EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING or
                android.view.inputmethod.EditorInfo.IME_FLAG_NO_EXTRACT_UI or android.view.inputmethod.EditorInfo.IME_FLAG_NO_FULLSCREEN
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
        it.setTextColor(colors.onSurface.toArgb())
        it.setHintTextColor(colors.onSurfaceVariant.toArgb())
        editor(it)
        if (it.text.toString() != draft.body) it.replaceBody(draft.body)
    }, modifier = Modifier.weight(1f).heightIn(min = 48.dp))
}

private fun EditText.replaceBody(value: String) {
    beginBatchEdit()
    try {
        clearComposingText()
        text.replace(0, length(), value)
        setSelection(length())
    } finally { endBatchEdit() }
}
