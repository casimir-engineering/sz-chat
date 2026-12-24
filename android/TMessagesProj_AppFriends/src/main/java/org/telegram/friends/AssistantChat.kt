package org.telegram.friends

import android.text.InputType
import android.view.View
import android.view.inputmethod.EditorInfo
import android.widget.EditText
import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.core.tween
import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.widget.doAfterTextChanged
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.launch
import org.json.JSONObject

/** Takes an OpenRouter key: no suggestions, no autofill, nothing saved with the screen. */
@Composable
internal fun SecretField(secret: String, change: (String) -> Unit) {
    val colors = MaterialTheme.colorScheme
    val changed by rememberUpdatedState(change)
    AndroidView(factory = { context ->
        EditText(context).apply {
            isSaveEnabled = false
            isSaveFromParentEnabled = false
            importantForAutofill = View.IMPORTANT_FOR_AUTOFILL_NO
            if (android.os.Build.VERSION.SDK_INT >= 30) importantForContentCapture = View.IMPORTANT_FOR_CONTENT_CAPTURE_NO
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD
            imeOptions = EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING or EditorInfo.IME_FLAG_NO_EXTRACT_UI
            setTextClassifier(android.view.textclassifier.TextClassifier.NO_OP)
            setSingleLine(true)
            hint = "OpenRouter API key"
            setText(secret)
            setSelection(secret.length)
            doAfterTextChanged { changed(it.toString()) }
        }
    }, update = {
        it.setTextColor(colors.onSurface.toArgb())
        it.setHintTextColor(colors.onSurfaceVariant.toArgb())
    }, modifier = Modifier.fillMaxWidth().heightIn(min = 54.dp))
}

@Composable
private fun AssistantSettings(session: AssistantSession, agent: Agent, agents: () -> Unit, close: () -> Unit) {
    var secret by remember { mutableStateOf(session.secret) }
    val colors = MaterialTheme.colorScheme
    AlertDialog(onDismissRequest = close, title = { Text("Assistant settings") }, text = {
        Column(Modifier.verticalScroll(rememberScrollState())) {
            Text(agent.name, color = colors.primary, fontWeight = FontWeight.SemiBold)
            Text(agent.model, color = colors.onSurfaceVariant)
            TextButton(agents) { Text("Manage agents and models") }
            Text("Your key stays in memory for this session. Requests may use paid credits.",
                Modifier.padding(vertical = 8.dp), color = colors.onSurfaceVariant)
            SecretField(secret) { secret = it }
            if (session.secret.isNotEmpty()) TextButton({ session.secret = ""; close() }) { Text("Forget key") }
            if (session.turns.isNotEmpty()) TextButton({ session.clear(); close() }) { Text("Clear assistant chat") }
        }
    }, confirmButton = {
        TextButton({ session.secret = secret.trim(); close() },
            enabled = validSecret(secret.trim())) { Text("Save") }
    }, dismissButton = { TextButton(close) { Text("Cancel") } })
}

@Composable
private fun ConfirmQuestion(question: Question, cancel: () -> Unit, send: () -> Unit) {
    val members = remember(question) { question.chats.mapIndexed { index, chat -> chat.ref to (index + 1) }.toMap() }
    AlertDialog(onDismissRequest = cancel, title = { Text("Send to OpenRouter?") },
        text = {
            LazyColumn(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                item {
                    Text("${question.agent.name} · ${question.model}", color = MaterialTheme.colorScheme.primary)
                    if (question.agent.grant.granted) Text("Until revoked · ${question.agent.grant.summary()}")
                    if (question.once.granted) Text("Once · ${question.once.summary()}")
                    Text("OpenRouter and the model provider will receive this request.", Modifier.padding(vertical = 6.dp))
                    Text(question.prompt, fontWeight = FontWeight.Medium)
                }
                if (question.history.isNotEmpty()) item { Text("Previous messages", color = MaterialTheme.colorScheme.primary) }
                items(question.history) { Text(it.text) }
                itemsIndexed(question.chats) { index, chat ->
                    Column {
                        Text("Chat ${index + 1}", color = MaterialTheme.colorScheme.primary)
                        if (chat.title.isNotEmpty()) Text(chat.title, fontWeight = FontWeight.Medium)
                        chat.excerpt?.let { Text(it) }
                    }
                }
                if (question.shareFolders) items(question.base.items) { folder ->
                    val selected = folder.chats.mapNotNull(members::get)
                    Text("Folder · ${folder.name}" + if (selected.isEmpty()) "" else " · Chats ${selected.joinToString()}")
                }
                if (question.chats.isEmpty() && !question.shareFolders && question.history.isEmpty()) item {
                    Text("No chats, folders or earlier messages attached.", color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
        }, confirmButton = { TextButton(send) { Text("Send") } },
        dismissButton = { TextButton(cancel) { Text("Cancel") } })
}

@Composable
private fun ReviewCard(proposal: Proposal, enabled: Boolean, apply: () -> Unit, cancel: () -> Unit) {
    Surface(shape = bubbleShape(false), color = MaterialTheme.colorScheme.surfaceVariant, modifier = Modifier.widthIn(max = 330.dp)) {
        Column(Modifier.padding(horizontal = 12.dp, vertical = 8.dp)) {
            Text("Needs your input", fontWeight = FontWeight.SemiBold, color = MaterialTheme.colorScheme.primary)
            proposal.review.forEachIndexed { index, line ->
                if (index != 0) HorizontalDivider(thickness = .5.dp)
                Text(line, Modifier.padding(vertical = 7.dp), fontSize = 15.sp)
            }
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
                TextButton(cancel, enabled = enabled) { Text("Dismiss") }
                Button(apply, enabled = enabled) { Text("Apply") }
            }
        }
    }
}

@Composable
internal fun AssistantChat(session: AssistantSession, store: FolderStore, library: ChatLibrary,
                           directory: Map<String, JSONObject>, groups: Boolean, back: () -> Unit, navigate: (Control) -> Unit) {
    val scope = rememberCoroutineScope()
    val profile = session.active
    if (profile == null) {
        Column {
            Header("Assistant", back = back)
            session.failure?.let { TextButton({ scope.launch { session.load() } }) { Text("Retry loading agents") } }
        }
        return
    }
    key(profile.id, profile.version) {
        AgentConversation(session, profile, store, library, directory, groups, back, navigate)
    }
}

@Composable
private fun AgentConversation(session: AssistantSession, profile: Agent, store: FolderStore, library: ChatLibrary,
                              directory: Map<String, JSONObject>, groups: Boolean, back: () -> Unit, navigate: (Control) -> Unit) {
    val scope = rememberCoroutineScope()
    val style = LocalAppearance.current
    val app = androidx.compose.ui.platform.LocalContext.current.applicationContext
    val colors = MaterialTheme.colorScheme
    val base = store.state
    val canUndo = base?.canUndo == true || library.state.assistantEdits.isNotEmpty()
    var settings by remember { mutableStateOf(false) }
    var context by remember { mutableStateOf(session.initial.isNotEmpty()) }
    var agents by remember { mutableStateOf(false) }
    fun closePicker() { context = false; session.initial = emptySet() }
    var question by remember { mutableStateOf<Question?>(null) }
    var thinking by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    var undo by remember { mutableStateOf(false) }
    val tools = assistantTools(BuildConfig.UPDATE_ENABLED, "mesh.relay" in FriendsHost.helperCapabilities(), groups)
    val prompt = session.draft.value.body.trim()
    val enabled = base != null && !store.busy && !session.saving && !thinking && !busy
    val status = when {
        thinking -> "Thinking…"
        busy -> "Applying…"
        session.proposal != null -> "Needs your input"
        else -> "OpenRouter"
    }
    fun preview() {
        if (!enabled || prompt.isBlank() || session.proposal != null) return
        if (session.secret.isEmpty()) { settings = true; return }
        if (prompt.codePointCount(0, prompt.length) > 8000) {
            session.notice = "Use up to 8,000 characters."
            return
        }
        val chats = try { sharedChats(directory, base, profile.grant, session.once) }
            catch (failure: ModelFailure) { session.notice = failure.reason; return }
        val next = Question(base, prompt, profile, session.once, chats,
            if (session.history) session.turns.takeLast(12) else emptyList(), tools)
        if (next.containsCredential(session.secret)) {
            session.notice = "Remove the API key from your message or attached context."
            return
        }
        question = next
    }
    fun submit(request: Question) {
        if (!enabled || thinking || question !== request || request.base != base || request.agent != session.active) return
        val key = session.secret
        question = null
        thinking = true
        session.notice = null
        session.draft.value = Draft()
        session.turns += Turn(true, request.prompt)
        session.clearContext()
        session.generation = scope.launch {
            try {
                val answer = askAssistant(store.account, request, directory) { body ->
                    check(session.active == profile)
                    openRouter(key, body)
                }
                if (session.active != profile) return@launch
                if (answer.reply.isNotBlank()) session.turns += Turn(false, answer.reply)
                session.proposal = answer.takeIf { it.review.isNotEmpty() }
            } catch (_: TimeoutCancellationException) {
                session.notice = "Request timed out. No changes applied."
            } catch (cancel: CancellationException) {
                throw cancel
            } catch (failure: Exception) {
                session.notice = (failure as? ModelFailure)?.reason ?: "Couldn’t get a valid reply. No changes applied."
                if (session.draft.value.empty) session.draft.value = Draft(request.prompt)
            } finally { thinking = false }
        }
    }
    fun commit(plan: Proposal?, reversing: Boolean) {
        if (!enabled || busy || session.proposal != plan && !reversing) return
        if (!library.allowsAssistantEdits) { session.notice = "Unlock local chat storage to keep Undo available."; return }
        if (plan != null && (plan.agent != session.active || plan.base.revision != base.revision ||
                plan.controls.any { item -> item.chats.any { it !in directory } || item.tool !in tools })) {
            session.notice = "Chats or folders changed. Request a new plan."
            return
        }
        val before = LocalControls(library.state, DeviceOptions.read(style, app))
        val next = try { if (reversing) before.undo() else before.apply(requireNotNull(plan).controls) }
            catch (_: Exception) { session.notice = "An existing draft would be replaced. No changes applied."; return }
        busy = true
        scope.launch {
            try {
                val ok = when {
                    reversing && base.canUndo -> store.undo(base)
                    plan != null -> store.approve(plan)
                    else -> true
                }
                if (!ok) { session.notice = store.failure ?: "Check your folders before retrying."; return@launch }
                if (before != LocalControls(library.state, DeviceOptions.read(style, app))) {
                    session.notice = "Local settings changed. Check folders before continuing."
                    return@launch
                }
                library.update(next.chats)
                next.look.install(style, app)
                session.proposal = null
                session.notice = if (reversing) "Assistant changes undone." else "Applied."
                plan?.destination?.let(navigate)
            } finally { busy = false }
        }
    }
    if (agents) AgentPicker(session) { agents = false }
    if (settings) AssistantSettings(session, profile, { settings = false; agents = true }) { settings = false }
    question?.let { pending -> ConfirmQuestion(pending, { question = null; session.clearContext() }) { submit(pending) } }
    if (undo) AlertDialog(onDismissRequest = { undo = false }, title = { Text("Undo all assistant changes?") },
        text = { Text("Restore changes by all agents and keep your later edits. Requests already sent to OpenRouter cannot be recalled.") },
        confirmButton = { TextButton({ undo = false; commit(null, true) }) { Text("Undo all") } },
        dismissButton = { TextButton({ undo = false }) { Text("Cancel") } })
    BackHandler(context || busy || session.saving) { if (!busy && !session.saving) closePicker() }
    AnimatedContent(context, transitionSpec = { screenChange(back = !targetState) }, label = "Assistant context") { choosing ->
        if (choosing && base != null) ContextPicker(session, profile, base, directory, ::closePicker)
        else Column(Modifier.fillMaxSize()) {
            Header(profile.name, status, { if (!busy) back() }) {
                TelegramButton(R.drawable.msg_bot, "Choose agent", enabled = !thinking && !busy) { agents = true }
                if (canUndo) TelegramButton(R.drawable.chats_undo, "Undo all assistant changes", enabled = enabled) { undo = true }
                TelegramButton(R.drawable.msg_settings, "Assistant settings", enabled = !thinking && !busy) { settings = true }
            }
            Box(Modifier.fillMaxWidth().weight(1f).background(chatBackdrop())) {
                ChatPattern()
                val list = rememberLazyListState()
                LaunchedEffect(session.turns.size, status, session.notice) { list.scrollToItem(0) }
                LazyColumn(Modifier.fillMaxSize(), state = list, reverseLayout = true, contentPadding = PaddingValues(10.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp, Alignment.Bottom)) {
                    session.notice?.let { note ->
                        item { Surface(shape = MaterialTheme.shapes.medium, color = colors.surfaceVariant) {
                            Text(note, Modifier.padding(horizontal = 12.dp, vertical = 7.dp), fontSize = 14.sp)
                        } }
                    }
                    session.proposal?.let { plan ->
                        item { ReviewCard(plan, enabled, { commit(plan, false) }) {
                            session.proposal = null
                            session.notice = "No changes applied."
                        } }
                    }
                    if (thinking) item {
                        Row(Modifier.background(colors.surfaceVariant, bubbleShape(false)).padding(12.dp),
                            verticalAlignment = Alignment.CenterVertically) {
                            CircularProgressIndicator(Modifier.size(15.dp), strokeWidth = 2.dp)
                            Text("Thinking…", Modifier.padding(start = 10.dp), color = colors.primary)
                        }
                    }
                    items(session.turns.size, key = { session.turns.lastIndex - it }) { index ->
                        val turn = session.turns[session.turns.lastIndex - index]
                        val item = remember(turn) { JSONObject().put("kind", "message").put("text", turn.text)
                            .put("direction", if (turn.user) "out" else "in") }
                        MessageBubble(item, {}, false, false, {}, {}, {},
                            modifier = Modifier.animateItem(placementSpec = tween(160)))
                    }
                    if (session.turns.isEmpty()) item {
                        Surface(shape = bubbleShape(false), color = colors.surfaceVariant, modifier = Modifier.widthIn(max = 310.dp)) {
                            Column(Modifier.padding(12.dp)) {
                                Text("Ask me to organize chats or change settings. You review every change.")
                                if (session.secret.isEmpty()) TextButton({ settings = true }) { Text("Set up OpenRouter") }
                                TextButton({ context = true }) { Text("Choose chats to share") }
                            }
                        }
                    }
                }
            }
            if (base == null && store.failure != null) TextButton({ scope.launch { store.load() } }) { Text("Retry loading folders") }
            if (profile.grant.granted || session.once.granted || session.history) Row(
                Modifier.fillMaxWidth().clickable(enabled = enabled) { context = true }.heightIn(min = 42.dp).padding(start = 16.dp),
                verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    if (profile.grant.granted) Text("Until revoked · ${profile.grant.summary()}",
                        color = colors.primary, maxLines = 1, overflow = TextOverflow.Ellipsis, fontSize = 14.sp)
                    if (session.once.granted || session.history) Text("Once · " + listOfNotNull(
                        session.once.summary().takeIf { session.once.granted }, "Chat history".takeIf { session.history }
                    ).joinToString(" · "), color = colors.primary, maxLines = 1, overflow = TextOverflow.Ellipsis, fontSize = 14.sp)
                }
                if (session.once.granted || session.history) TelegramButton(R.drawable.msg_cancel, "Remove shared context") {
                    session.clearContext()
                } else TextButton({ context = true }, enabled = enabled) { Text("Access") }
            }
            Row(Modifier.fillMaxWidth().keepClear().padding(horizontal = 4.dp, vertical = 5.dp), verticalAlignment = Alignment.CenterVertically) {
                TelegramButton(R.drawable.input_attach, "Choose chats", colors.onSurfaceVariant, enabled) { context = true }
                MessageEditor(session.draft, "Message", true, memoryOnly = true)
                if (thinking) TelegramButton(R.drawable.msg_cancel, "Stop generating") {
                    session.generation?.cancel()
                    session.clearContext()
                    session.notice = "Stopped. No changes applied."
                } else TelegramButton(R.drawable.msg_send, "Review request", enabled = enabled && prompt.isNotBlank() &&
                    session.proposal == null, sendOnRelease = true, onClick = ::preview)
            }
        }
    }
}
