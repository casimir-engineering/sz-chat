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
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.drop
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
private fun AssistantSettings(session: AssistantSession, agent: Agent, agents: () -> Unit, access: () -> Unit, key: () -> Unit, close: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    AlertDialog(onDismissRequest = close, title = { Text("Assistant settings") }, text = {
        Column(Modifier.verticalScroll(rememberScrollState())) {
            Text(agent.name, color = colors.primary, fontWeight = FontWeight.SemiBold)
            Text(agent.model, color = colors.onSurfaceVariant)
            TextButton(agents) { Text("Manage agents and models") }
            Column(Modifier.fillMaxWidth().clickable(onClick = access).padding(vertical = 8.dp)) {
                Text("What it can read")
                Text(if (agent.grant.granted) agent.grant.summary() else "None of your chats", color = colors.onSurfaceVariant)
            }
            Column(Modifier.fillMaxWidth().clickable(onClick = key).padding(vertical = 8.dp)) {
                Text("OpenRouter key")
                Text(keyState(), color = colors.onSurfaceVariant)
            }
            if (session.turns.isNotEmpty()) TextButton({ session.clear(); close() }) { Text("Clear assistant chat") }
        }
    }, confirmButton = { TextButton(close) { Text("Close") } })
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
    key(session, profile.id) {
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
    // Null: nobody asks for the key. True: what needs it goes on afterwards.
    var asking by remember { mutableStateOf<Boolean?>(null) }
    // Choosing chats: false for the next message only, true for what the agent can always read.
    var context by remember { mutableStateOf(if (session.initial.isNotEmpty()) false else null) }
    val prefs = remember { app.getSharedPreferences("assistant", android.content.Context.MODE_PRIVATE) }
    var told by remember { mutableStateOf(prefs.getBoolean("told", false)) }
    var agents by remember { mutableStateOf(false) }
    fun closePicker() { context = null; session.initial = emptySet() }
    val thinking = session.thinking
    var again by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    var undo by remember { mutableStateOf(false) }
    val tools = assistantTools(BuildConfig.UPDATE_ENABLED, "mesh.relay" in FriendsHost.helperCapabilities(), groups)
    val prompt = session.draft.value.body.trim()
    val enabled = base != null && !store.busy && session.ready && !session.saving && !thinking && !busy
    val status = when {
        thinking -> "Thinking…"
        busy -> "Applying…"
        session.proposal != null -> "Needs your input"
        else -> "OpenRouter"
    }
    fun submit(request: Question) {
        val key = Translation.secret
        val attached = session.once.scope(request.base, directory.keys)
        session.thinking = true
        session.notice = null
        session.draft.value = Draft()
        val asked = Turn(true, request.prompt, request.told(attached))
        session.turns += asked
        session.clearContext()
        session.keep()
        if (!told) { told = true; prefs.edit().putBoolean("told", true).apply() }
        session.generation = session.scope.launch {
            try {
                val answer = askAssistant(store.account, request, directory) { body ->
                    check(session.active?.id == profile.id)
                    openRouter(key, body)
                }
                if (session.active?.id != profile.id) return@launch
                val plans = answer.review.isNotEmpty()
                session.turns += Turn(false, answer.reply.ifBlank { "These are the changes I would make." })
                session.proposal = answer.takeIf { plans }
                session.keep()
            } catch (_: TimeoutCancellationException) {
                session.notice = "No answer came in time. Try again."
            } catch (cancel: CancellationException) {
                throw cancel
            } catch (failure: Exception) {
                session.notice = (failure as? ModelFailure)?.reason ?: "Couldn’t get an answer. Try again."
                // The question goes back into the field, not twice into the conversation.
                if (session.draft.value.empty && session.turns.lastOrNull() === asked) {
                    session.turns.removeAt(session.turns.lastIndex)
                    session.draft.value = Draft(request.prompt)
                }
                session.keep()
            } finally { if (session.active?.id == profile.id) session.thinking = false }
        }
    }
    fun send() {
        if (!enabled || prompt.isBlank() || session.proposal != null) return
        if (Translation.secret.isEmpty()) {
            // Perhaps the saved key only needs another moment.
            if (Translation.closed) scope.launch { Translation.reopen(); if (Translation.secret.isEmpty()) asking = true else again = true } else asking = true
            return
        }
        if (prompt.codePointCount(0, prompt.length) > 8000) {
            session.notice = "Use up to 8,000 characters."
            return
        }
        val chats = try { sharedChats(directory, base, profile.grant, session.once) }
            catch (failure: ModelFailure) { session.notice = failure.reason; return }
        val next = Question(base, prompt, profile, session.once, chats,
            session.turns.toList(), tools)
        if (next.containsCredential(Translation.secret)) {
            session.notice = if (Translation.secret in prompt || "sk-or-v1-" in prompt) "Your message contains an OpenRouter key. Remove it before you send."
                else "A chat or folder that would go along contains an OpenRouter key. Choose other chats, or clear the assistant chat."
            return
        }
        submit(next)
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
                session.result(if (reversing) "(The person has undone all changes.)" else "(The person applied these changes.)")
                plan?.destination?.let(navigate)
            } finally { busy = false }
        }
    }
    if (agents) AgentPicker(session) { agents = false }
    if (settings) AssistantSettings(session, profile, { settings = false; agents = true },
        { settings = false; context = true }, { settings = false; asking = false }) { settings = false }
    asking?.let { goOn -> AskKey({ asking = null }) { if (goOn) again = true } }
    LaunchedEffect(again, enabled) { if (again && enabled) { again = false; send() } }
    LaunchedEffect(session) {
        snapshotFlow { session.draft.value.body }.drop(1).collectLatest { delay(400); session.keep() }
    }
    if (undo) AlertDialog(onDismissRequest = { undo = false }, title = { Text("Undo all assistant changes?") },
        text = { Text("Restore changes by all agents and keep your later edits. Requests already sent to OpenRouter cannot be recalled.") },
        confirmButton = { TextButton({ undo = false; commit(null, true) }) { Text("Undo all") } },
        dismissButton = { TextButton({ undo = false }) { Text("Cancel") } })
    BackHandler(context != null || busy || session.saving) { if (!busy && !session.saving) closePicker() }
    AnimatedContent(context, transitionSpec = { screenChange(back = targetState == null) }, label = "Assistant context") { choosing ->
        if (choosing != null && base != null) ContextPicker(session, profile, base, directory, choosing, ::closePicker)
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
                            Column(Modifier.padding(horizontal = 12.dp, vertical = 7.dp)) {
                                Text(note, fontSize = 14.sp)
                                if (note == KEY_REFUSED && Translation.refused) TextButton({ asking = true }) { Text("Enter another key") }
                            }
                        } }
                    }
                    session.proposal?.let { plan ->
                        item { ReviewCard(plan, enabled, { commit(plan, false) }) {
                            session.proposal = null
                            session.notice = "No changes applied."
                            session.result("(The person declined these changes.)")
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
                    if (session.turns.isEmpty() && session.ready) item {
                        Surface(shape = bubbleShape(false), color = colors.surfaceVariant, modifier = Modifier.widthIn(max = 310.dp)) {
                            Column(Modifier.padding(12.dp)) {
                                Text("Ask me to organize chats or change settings. You review every change.")
                                if (!told) Text("What you write here goes to OpenRouter and the company that runs the model, together with this " +
                                    "conversation and the chats you attach or let me read. We ask them not to keep it.",
                                    Modifier.padding(top = 8.dp), color = colors.onSurfaceVariant, fontSize = 14.sp, lineHeight = 19.sp)
                                if (Translation.secret.isEmpty() && !Translation.closed) TextButton({ asking = false }) { Text("Set up OpenRouter") }
                                if (!profile.grant.granted) TextButton({ context = true }) { Text("Choose chats I can read") }
                            }
                        }
                    }
                }
            }
            if (base == null && store.failure != null) TextButton({ scope.launch { store.load() } }) { Text("Retry loading folders") }
            if (base != null) Row(Modifier.fillMaxWidth().clickable(enabled = enabled) { context = true }.heightIn(min = 40.dp).padding(horizontal = 16.dp),
                verticalAlignment = Alignment.CenterVertically) {
                Text(if (profile.grant.granted) "Can read: ${profile.grant.summary()}" else "Can’t read your chats", Modifier.weight(1f),
                    color = colors.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis, fontSize = 14.sp)
                Text("Change", Modifier.padding(start = 12.dp), color = colors.primary, fontSize = 14.sp, fontWeight = FontWeight.Medium)
            }
            if (session.once.granted) Row(Modifier.fillMaxWidth().clickable(enabled = enabled) { context = false }.heightIn(min = 42.dp).padding(start = 16.dp),
                verticalAlignment = Alignment.CenterVertically) {
                Text("Attached: ${session.once.summary()}", Modifier.weight(1f),
                    color = colors.primary, maxLines = 1, overflow = TextOverflow.Ellipsis, fontSize = 14.sp)
                TelegramButton(R.drawable.msg_cancel, "Remove attached chats") { session.clearContext() }
            }
            Row(Modifier.fillMaxWidth().keepClear().padding(horizontal = 4.dp, vertical = 5.dp), verticalAlignment = Alignment.CenterVertically) {
                TelegramButton(R.drawable.input_attach, "Attach chats", colors.onSurfaceVariant, enabled) { context = false }
                MessageEditor(session.draft, "Message", true, memoryOnly = true)
                if (thinking) TelegramButton(R.drawable.msg_cancel, "Stop generating") {
                    session.generation?.cancel()
                    session.clearContext()
                    session.notice = "Stopped."
                } else TelegramButton(R.drawable.msg_send, "Send", enabled = enabled && prompt.isNotBlank() &&
                    session.proposal == null, sendOnRelease = true, onClick = ::send)
            }
        }
    }
}
