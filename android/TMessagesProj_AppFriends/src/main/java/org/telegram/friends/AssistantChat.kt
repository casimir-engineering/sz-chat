package org.telegram.friends

import android.text.InputType
import android.view.View
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputMethodManager
import android.widget.EditText
import androidx.activity.compose.BackHandler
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
    val context = androidx.compose.ui.platform.LocalContext.current.applicationContext
    val rights = remember(agent.id) { Allowed(context, session.account, agent.id) }
    var allowed by remember(agent.id) { mutableStateOf(rights.all().mapNotNull { ToolBox.of(context).named(it)?.always?.ifEmpty { null } }) }
    AlertDialog(onDismissRequest = close, title = { Text("Assistant settings") }, text = {
        Column(Modifier.verticalScroll(rememberScrollState())) {
            Text(agent.name, color = colors.primary, fontWeight = FontWeight.SemiBold)
            Text(agent.model, color = colors.onSurfaceVariant)
            TextButton(agents) { Text("Manage agents and models") }
            Column(Modifier.fillMaxWidth().clickable(onClick = access).padding(vertical = 8.dp)) {
                Text("What it can read")
                Text(reading(context, session.account, agent), color = colors.onSurfaceVariant)
            }
            if (allowed.isNotEmpty()) Column(Modifier.fillMaxWidth().padding(vertical = 8.dp)) {
                Text("Allowed without asking you")
                Text(allowed.joinToString().replaceFirstChar { it.uppercase() }, color = colors.onSurfaceVariant)
                TextButton({ rights.clear(); allowed = emptyList() }, contentPadding = PaddingValues(0.dp)) { Text("Ask me again") }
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
internal fun AssistantChat(session: AssistantSession, store: FolderStore, library: ChatLibrary,
                           directory: Map<String, JSONObject>, back: () -> Unit) {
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
        AgentConversation(session, profile, store, library, directory, back)
    }
}

@Composable
private fun AgentConversation(session: AssistantSession, profile: Agent, store: FolderStore, library: ChatLibrary,
                              directory: Map<String, JSONObject>, back: () -> Unit) {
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
    val reads = remember(profile, session.saving, session.pause) { reading(app, session.account, profile) }
    fun closePicker() { context = null; session.initial = emptySet() }
    val thinking = session.thinking
    var again by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    var undo by remember { mutableStateOf(false) }
    val prompt = session.draft.value.body.trim()
    val enabled = base != null && !store.busy && session.ready && !session.saving && !thinking && !busy
    val status = when {
        session.pause != null -> "Waiting for you"
        thinking -> "Working…"
        else -> "OpenRouter"
    }
    fun send() {
        if (!enabled || prompt.isBlank()) return
        if (Translation.secret.isEmpty()) {
            // Perhaps the saved key only needs another moment.
            if (Translation.closed) scope.launch { Translation.reopen(); if (Translation.secret.isEmpty()) asking = true else again = true } else asking = true
            return
        }
        if (prompt.codePointCount(0, prompt.length) > 8000) {
            session.notice = "Use up to 8,000 characters."
            return
        }
        if (Translation.secret in prompt || "sk-or-v1-" in prompt) {
            session.notice = "Your message contains an OpenRouter key. Remove it before you send."
            return
        }
        if (!told) { told = true; prefs.edit().putBoolean("told", true).apply() }
        session.ask(prompt)
    }
    /** Changes from before version 55. */
    fun undoOld() {
        if (!enabled) return
        if (!library.allowsAssistantEdits) { session.notice = "Try again once your chats are shown."; return }
        val before = LocalControls(library.state, DeviceOptions.read(style, app))
        busy = true
        scope.launch {
            try {
                if (base.canUndo && !store.undo(base)) { session.notice = store.failure ?: "Check your folders before retrying."; return@launch }
                val next = LocalControls(library.state, before.look).undo()
                library.update(next.chats)
                next.look.install(style, app)
                session.notice = "Assistant changes undone."
            } finally { busy = false }
        }
    }
    val linkedNow = FriendsHost.list.collectAsState().value?.opt("plugins_revision")
    LaunchedEffect(session, linkedNow) { session.loadOlder() }
    if (agents) AgentPicker(session) { agents = false }
    if (settings) AssistantSettings(session, profile, { settings = false; agents = true },
        { settings = false; context = true }, { settings = false; asking = false }) { settings = false }
    asking?.let { goOn -> AskKey({ asking = null }) { if (goOn) again = true } }
    LaunchedEffect(again, enabled) { if (again && enabled) { again = false; send() } }
    var editor by remember { mutableStateOf<EditText?>(null) }
    LaunchedEffect(editor) {
        val field = editor ?: return@LaunchedEffect
        if (!session.typing) return@LaunchedEffect
        session.typing = false
        // Without a key the way to set it up is what matters, and the keyboard would cover it.
        if (Translation.secret.isEmpty() || session.pause != null || thinking) return@LaunchedEffect
        field.requestFocus()
        field.context.getSystemService(InputMethodManager::class.java)?.showSoftInput(field, InputMethodManager.SHOW_IMPLICIT)
    }
    // Choosing chats needs the whole screen.
    LaunchedEffect(context != null) {
        val field = editor ?: return@LaunchedEffect
        if (context != null) field.context.getSystemService(InputMethodManager::class.java)?.hideSoftInputFromWindow(field.windowToken, 0)
    }
    // So does a card that waits for an answer.
    LaunchedEffect(session.pause) {
        val field = editor ?: return@LaunchedEffect
        if (session.pause != null) field.context.getSystemService(InputMethodManager::class.java)?.hideSoftInputFromWindow(field.windowToken, 0)
    }
    LaunchedEffect(session) {
        snapshotFlow { session.draft.value.body }.drop(1).collectLatest { delay(400); session.keep() }
    }
    if (undo) AlertDialog(onDismissRequest = { undo = false }, title = { Text("Undo earlier assistant changes?") },
        text = { Text("This takes back what your agents changed before the last update of SZ Chat. Your own later changes stay.") },
        confirmButton = { TextButton({ undo = false; undoOld() }) { Text("Undo all") } },
        dismissButton = { TextButton({ undo = false }) { Text("Cancel") } })
    BackHandler(context != null || busy || session.saving) { if (!busy && !session.saving) closePicker() }
    PageChange(context, { _, to -> to == null }, "Assistant context") { choosing ->
        if (choosing != null && base != null) ContextPicker(session, profile, base, remember(directory, session.older) { session.chats(directory) }, choosing, ::closePicker)
        else Column(Modifier.fillMaxSize()) {
            Header(profile.name, status, { if (!busy) back() }) {
                TelegramButton(R.drawable.msg_bot, "Choose agent", enabled = !thinking && !busy) { agents = true }
                if (canUndo) TelegramButton(R.drawable.chats_undo, "Undo earlier assistant changes", enabled = enabled) { undo = true }
                TelegramButton(R.drawable.msg_settings, "Assistant settings", enabled = !thinking && !busy) { settings = true }
            }
            Box(Modifier.fillMaxWidth().weight(1f).background(chatBackdrop())) {
                ChatPattern()
                val list = rememberLazyListState()
                LaunchedEffect(session.turns.size, session.lines.size, status, session.notice) { list.scrollToItem(0) }
                // Newest first. What was done stands between the request and the answer.
                val rows = buildList<Pair<String, Any>> {
                    for (index in session.turns.size downTo 0) {
                        session.lines.withIndex().reversed().filter { (_, line) -> line.after == index || index == session.turns.size && line.after > index }
                            .forEach { (place, line) -> add("line$place" to line) }
                        if (index > 0) add("turn${index - 1}" to session.turns[index - 1])
                    }
                }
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
                    session.pause?.let { pause -> item("pause") { PauseCard(pause) } }
                    if (thinking && session.pause == null) item {
                        Row(Modifier.background(colors.surfaceVariant, bubbleShape(false)).padding(12.dp),
                            verticalAlignment = Alignment.CenterVertically) {
                            CircularProgressIndicator(Modifier.size(15.dp), strokeWidth = 2.dp)
                            Text("Working…", Modifier.padding(start = 10.dp), color = colors.primary)
                        }
                    }
                    items(rows, key = { it.first }) { (_, row) ->
                        if (row is DoneLine) DoneRow(row) {
                            session.scope.launch {
                                row.undo()
                                if (row.state == DoneLine.State.UNDONE) session.result("(The person undid what ${row.tool} had changed.)")
                            }
                        } else {
                            val turn = row as Turn
                            val item = remember(turn) { JSONObject().put("kind", "message").put("text", turn.text)
                                .put("direction", if (turn.user) "out" else "in") }
                            MessageBubble(item, {}, false, false, {}, {}, {},
                                modifier = Modifier.animateItem(placementSpec = tween(160)))
                        }
                    }
                    if (session.turns.isEmpty() && session.ready) item {
                        Surface(shape = bubbleShape(false), color = colors.surfaceVariant, modifier = Modifier.widthIn(max = 310.dp)) {
                            Column(Modifier.padding(12.dp)) {
                                Text("Tell me what to do in SZ Chat: sort chats into folders, change a setting, find a message or write to a friend. " +
                                    "I ask you before anything reaches other people or can’t be undone.")
                                if (!told) Text("What you write here goes to OpenRouter and the company that runs the model, together with this " +
                                    "conversation, the names of your folders and the chats you let me read. We ask them not to keep it.",
                                    Modifier.padding(top = 8.dp), color = colors.onSurfaceVariant, fontSize = 14.sp, lineHeight = 19.sp)
                                if (Translation.secret.isEmpty() && !Translation.closed) TextButton({ asking = false }) { Text("Set up OpenRouter") }
                                if (reads.startsWith("Can’t")) TextButton({ context = true }) { Text("Choose chats I can read") }
                            }
                        }
                    }
                }
            }
            if (base == null && store.failure != null) TextButton({ scope.launch { store.load() } }) { Text("Retry loading folders") }
            // What it can read, and for how long. A tap opens the page for exactly that.
            val now = session.using
            if (base != null && (!reads.startsWith("Can’t") || !now.granted && !session.once.granted)) ReadRow(reads, enabled) { context = true }
            if (now.granted) ReadRow("This message only: ${if (now.all && session.apart) allBut(now.chats.count(::isAppRef)) else now.summary()}", false)
            else if (session.once.granted) ReadRow("Next message only: ${session.once.summary()}", enabled, { session.clearContext() }) { context = false }
            Row(Modifier.fillMaxWidth().keepClear().padding(horizontal = 4.dp, vertical = 5.dp), verticalAlignment = Alignment.CenterVertically) {
                TelegramButton(R.drawable.input_attach, "Let it read chats for your next message", colors.onSurfaceVariant, enabled) { context = false }
                MessageEditor(session.draft, "Message", true, memoryOnly = true) { editor = it }
                if (thinking) TelegramButton(R.drawable.msg_cancel, "Stop generating") {
                    session.generation?.cancel()
                    session.clearContext()
                    session.notice = "Stopped."
                } else TelegramButton(R.drawable.msg_send, "Send", colors.primary, enabled = enabled && prompt.isNotBlank(), sendOnRelease = true, onClick = ::send)
            }
        }
    }
}

@Composable
private fun ReadRow(text: String, enabled: Boolean, remove: (() -> Unit)? = null, change: (() -> Unit)? = null) {
    val colors = MaterialTheme.colorScheme
    Row(Modifier.fillMaxWidth().then(if (change == null) Modifier else Modifier.clickable(enabled = enabled, onClick = change))
        .heightIn(min = 40.dp).padding(start = 16.dp, end = if (remove == null) 16.dp else 0.dp), verticalAlignment = Alignment.CenterVertically) {
        Text(text, Modifier.weight(1f).padding(vertical = 4.dp), color = colors.onSurfaceVariant, maxLines = 2, overflow = TextOverflow.Ellipsis, fontSize = 14.sp, lineHeight = 18.sp)
        if (change != null) Text("Change", Modifier.padding(start = 12.dp), color = colors.primary, fontSize = 14.sp, fontWeight = FontWeight.Medium)
        if (remove != null) TelegramButton(R.drawable.msg_cancel, "Don’t let it read these", enabled = enabled, onClick = remove)
    }
}
