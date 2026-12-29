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
private fun AssistantSettings(session: AssistantSession, agent: Agent, agents: () -> Unit, abilities: () -> Unit, access: () -> Unit, key: () -> Unit, close: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    val context = androidx.compose.ui.platform.LocalContext.current.applicationContext
    val rights = remember(agent.id) { Allowed(context, session.account, agent.id) }
    var allowed by remember(agent.id) { mutableStateOf(rights.words(ToolBox.of(context))) }
    AlertDialog(onDismissRequest = close, title = { Text("Assistant settings") }, text = {
        Column(Modifier.verticalScroll(rememberScrollState())) {
            Text(agent.name, color = colors.primary, fontWeight = FontWeight.SemiBold)
            Text(agent.model, color = colors.onSurfaceVariant)
            TextButton(agents, Modifier.findable("Manage agents and models")) { Text("Manage agents and models") }
            val off = remember(agent) { rights.off }
            Column(Modifier.findable("What it can do").fillMaxWidth().clickable(onClick = abilities).padding(vertical = 8.dp)) {
                Text("What it can do")
                Text(if (off.isEmpty()) "Everything" else "Turned off: " + Ability.entries.filter { it in off }.joinToString { it.label.replaceFirstChar(Char::lowercase) }, color = colors.onSurfaceVariant)
            }
            if (Ability.READ !in off) Column(Modifier.findable("What it can read").fillMaxWidth().clickable(onClick = access).padding(vertical = 8.dp)) {
                Text("What it can read")
                Text(reading(context, session.account, agent), color = colors.onSurfaceVariant)
            }
            if (allowed.isNotEmpty()) Column(Modifier.findable("Allowed without asking you").fillMaxWidth().padding(vertical = 8.dp)) {
                Text("Allowed without asking you")
                Text(allowed.joinToString().replaceFirstChar { it.uppercase() }, color = colors.onSurfaceVariant)
                TextButton({ rights.clear(); allowed = emptyList() }, contentPadding = PaddingValues(0.dp)) { Text("Ask me again") }
            }
            Column(Modifier.findable("OpenRouter key").fillMaxWidth().clickable(onClick = key).padding(vertical = 8.dp)) {
                Text("OpenRouter key")
                Text(keyState(), color = colors.onSurfaceVariant)
            }
            if (session.turns.isNotEmpty()) TextButton({ session.clear(); close() }, Modifier.findable("Clear assistant chat")) { Text("Clear assistant chat") }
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
    // The search of the settings leads straight to them, and closing them leads back to it.
    var led by remember { mutableStateOf(FoundRow.leadsTo(SettingsPlace.ASSISTANT_SETTINGS)) }
    var settings by remember { mutableStateOf(led) }
    // Null: nobody asks for the key. True: what needs it goes on afterwards.
    var asking by remember { mutableStateOf<Boolean?>(null) }
    // Choosing chats: false for the next message only, true for what the agent can always read.
    var changing by remember { mutableStateOf(false) }
    val blind = remember(profile, session.saving, changing) { Ability.READ in Allowed(app, session.account, profile.id).off }
    var context by remember { mutableStateOf(if (session.initial.isNotEmpty() && !blind) false else null) }
    // Opened for certain chats, which it can't read now.
    LaunchedEffect(Unit) { if (blind && (session.initial.isNotEmpty() || session.once.granted)) { session.initial = emptySet(); session.notice = "This agent can’t read chats now. You can turn that on in the Assistant settings, under “What it can do”." } }
    val prefs = remember { app.getSharedPreferences("assistant", android.content.Context.MODE_PRIVATE) }
    var told by remember { mutableStateOf(prefs.getBoolean("told", false)) }
    var agents by remember { mutableStateOf(false) }
    // A deleted chat of a linked app that comes back counts again at once.
    val inbox = FriendsHost.list.collectAsState().value
    val reads = remember(profile, session.saving, session.pause, inbox) { reading(app, session.account, profile) }
    fun closePicker() { context = null; session.initial = emptySet() }
    val thinking = session.thinking
    var again by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    var undo by remember { mutableStateOf(false) }
    val prompt = session.draft.value.body.trim()
    var reading by remember { mutableIntStateOf(0) }
    var looking by remember { mutableStateOf<java.io.File?>(null) }
    val edits = remember { Edits() }
    var attaching by remember { mutableStateOf(false) }
    // What goes along of the files, as it stands at each of them. Null while that isn't known.
    val filed = session.draft.value.files.mapNotNull { file -> session.inside[file]?.let { file to it } }
    var takes by remember(profile.model) { mutableStateOf<Takes?>(null) }
    val holds = filed.isNotEmpty() || session.turns.any { it.files.isNotEmpty() }
    LaunchedEffect(profile.model, holds, session.turns.size) { if (holds) takes = Models.takes(profile.model) }
    val shares = remember(filed, takes, filed.map { it.second.refused }) { takes?.let { shares(filed.map { one -> one.second }, it) } }
    val waits = filed.isNotEmpty() && shares == null
    val enabled = base != null && !store.busy && session.ready && !session.saving && !thinking && !busy
    val status = when {
        session.pause != null -> "Waiting for you"
        thinking -> "Working…"
        else -> "OpenRouter"
    }
    fun send() {
        val files = session.draft.value.files
        if (!enabled || reading > 0 || waits || prompt.isBlank() && files.isEmpty()) return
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
        if (files.isEmpty()) return session.ask(prompt)
        // More can be written meanwhile. It stays in the field.
        val words = session.draft.value.body
        var failed = "Couldn’t read this picture. Remove it and try another one."
        busy = true
        scope.launch {
            try {
                val pictures = files.filter { it !in session.inside }
                if (pictures.isNotEmpty() && Models.sees(profile.model) == false) { session.notice = BLIND; return@launch }
                val seen = pictures.map { pictureForModel(it) }
                val attached = files.mapNotNull { file -> session.inside[file]?.let { file to it } }
                failed = "Couldn’t read a file. Remove it and attach it again."
                load(attached)
                session.ask(prompt, words, files, seen, attached.map { it.second })
            } catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { session.notice = failed }
            finally { busy = false }
        }
    }
    /** Pictures that were pasted, came from the keyboard or were dropped on the field. */
    fun take(given: GivenPictures) {
        session.notice = null
        if (session.draft.value.files.count { it !in session.inside } + given.uris.size > MOST_PICTURES) { session.notice = "Add up to $MOST_PICTURES pictures to one message."; return }
        if (given.uris.any { app.contentResolver.getType(it).orEmpty().startsWith("video/") }) { session.notice = "Only pictures can be added here."; return }
        reading++
        scope.launch {
            try {
                val files = kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) { keepPictures(app, given) }
                session.draft.value = session.draft.value.let { it.withFiles(it.files + files) }
            } catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { session.notice = "Couldn’t read this picture."; return@launch }
            finally { reading-- }
            if (Models.sees(profile.model) == false && session.draft.value.files.isNotEmpty()) session.notice = BLIND
        }
    }
    /** What was chosen in the attach menu. */
    fun attach(uris: List<android.net.Uri>) {
        session.notice = null
        reading++
        scope.launch {
            try {
                val room = (MOST_FILES - session.draft.value.files.size).coerceAtLeast(0)
                val added = attach(app, uris.take(room))
                var pictures = MOST_PICTURES - session.draft.value.files.count { it !in session.inside }
                val (kept, over) = added.partition { it.file != null || pictures-- > 0 }
                discard(over.map { it.copy })
                kept.forEach { one -> one.file?.let { session.inside[one.copy] = it } }
                session.draft.value = session.draft.value.let { it.withFiles(it.files + kept.map { one -> one.copy }) }
                val asked = minOf(uris.size, room)
                session.notice = when {
                    over.isNotEmpty() -> "A message can have up to $MOST_PICTURES pictures. The others weren’t added."
                    uris.size > room -> "A message can have up to $MOST_FILES files. The others weren’t added."
                    added.size < asked -> unread(asked - added.size, asked)
                    kept.any { it.file == null } && Models.sees(profile.model) == false -> BLIND
                    else -> null
                }
            } catch (cancel: CancellationException) { throw cancel }
            catch (none: NoRoom) { session.notice = none.message }
            catch (_: Exception) { session.notice = unread(uris.size, uris.size) }
            finally { reading-- }
        }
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
    val linkedNow = inbox?.opt("plugins_revision")
    LaunchedEffect(session, linkedNow) { session.loadOlder() }
    if (agents) AgentPicker(session) { agents = false }
    if (changing) AgentPicker(session, profile) { changing = false }
    if (settings) AssistantSettings(session, profile, { settings = false; agents = true }, { settings = false; changing = true },
        { settings = false; context = true }, { settings = false; asking = false }) { settings = false; if (led) back() }
    if (looking != null) SendPreview(session.draft, looking, edits, false, false, { looking = null }, send = if (enabled && reading == 0 && !waits) ({ _ -> looking = null; send() }) else null)
    AttachSheet(attaching, (MOST_FILES - session.draft.value.files.size).coerceAtLeast(1), { attaching = false }, ::attach, { session.notice = it },
        "What you attach goes to OpenRouter and the company that runs the model, also with your next questions.", videos = false, take = ::attach)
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
        if (choosing != null && base != null) ContextPicker(session, profile, base, remember(directory, session.older) { session.chats(directory).filterValues { !isBlocked(it) } }, choosing, ::closePicker)
        else Column(Modifier.fillMaxSize()) {
            Header(profile.name, status, { if (!busy) back() }) {
                TelegramButton(R.drawable.msg_bot, "Choose agent", enabled = !thinking && !busy) { agents = true }
                if (canUndo) TelegramButton(R.drawable.chats_undo, "Undo earlier assistant changes", enabled = enabled) { undo = true }
                TelegramButton(R.drawable.msg_settings, "Assistant settings", enabled = !thinking && !busy) { led = false; settings = true }
            }
            Box(Modifier.fillMaxWidth().weight(1f).chatBackground(window = true)) {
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
                            Column(Modifier.animateItem(placementSpec = tween(160)), Arrangement.spacedBy(3.dp)) {
                                if (turn.pictures.isNotEmpty() || turn.gone > 0) SentPictures(turn.pictures, turn.gone, turn.away)
                                if (turn.files.isNotEmpty()) SentFiles(turn.files, takes)
                                if (turn.text.isNotBlank()) MessageBubble(item, {}, false, false, {}, {}, {})
                            }
                        }
                    }
                    if (session.turns.isEmpty() && session.ready) item {
                        Surface(shape = bubbleShape(false), color = colors.surfaceVariant, modifier = Modifier.widthIn(max = 310.dp)) {
                            Column(Modifier.padding(12.dp)) {
                                Text("Tell me what to do in SZ Chat: sort chats into folders, change a setting, find a message or write to a friend. " +
                                    "I ask you before anything reaches other people or can’t be undone.")
                                if (!told) Text("What you write and the pictures and files you add here go to OpenRouter and the company that runs the model, together with this " +
                                    "conversation, the names of your folders and the chats you let me read. We ask them not to keep it.",
                                    Modifier.padding(top = 8.dp), color = colors.onSurfaceVariant, fontSize = 14.sp, lineHeight = 19.sp)
                                if (Translation.secret.isEmpty() && !Translation.closed) TextButton({ asking = false }) { Text("Set up OpenRouter") }
                                if (!blind && reads.startsWith("Can’t")) TextButton({ context = false }) { Text("Choose chats I can read") }
                            }
                        }
                    }
                }
            }
            if (base == null && store.failure != null) TextButton({ scope.launch { store.load() } }) { Text("Retry loading folders") }
            // What it can read, and for how long. A tap opens the page for exactly that.
            val now = session.using
            /** One chat by its name. */
            fun named(access: Access) = access.chats.singleOrNull()?.takeIf { !access.all && access.folders.isEmpty() }
                ?.let { session.chats(directory)[it]?.string("title") }?.legible()?.ifBlank { null } ?: access.summary()
            if (base != null && !blind && (!reads.startsWith("Can’t") || !now.granted && !session.once.granted)) ReadRow(reads, enabled) { context = !reads.startsWith("Can’t") }
            if (now.granted) ReadRow("This message only: ${if (now.all && session.apart) allBut(now.chats.count(::isAppRef)) else named(now)}", false)
            else if (!blind && session.once.granted) ReadRow("Next message only: ${named(session.once)}", enabled, { session.clearContext() }) { context = false }
            val files = session.draft.value.files
            if (files.isNotEmpty() || reading > 0) DraftPictures(files, filed.associate { (file, _) -> file to shares?.getOrNull(filed.indexOfFirst { it.first == file })?.note }, reading > 0, enabled, { looking = it }) { gone -> session.draft.value = session.draft.value.let { it.withFiles(it.files - gone) }; session.forget(listOf(gone)) }
            Row(Modifier.fillMaxWidth().keepClear().padding(horizontal = 4.dp, vertical = 5.dp), verticalAlignment = Alignment.CenterVertically) {
                TelegramButton(R.drawable.input_attach, "Attach photos or files", colors.onSurfaceVariant, enabled) {
                    editor?.let { it.context.getSystemService(InputMethodManager::class.java)?.hideSoftInputFromWindow(it.windowToken, 0) }
                    attaching = true
                }
                MessageEditor(session.draft, "Message", true, memoryOnly = true, take = { take(it) }) { editor = it }
                if (thinking) TelegramButton(R.drawable.msg_cancel, "Stop generating") {
                    session.generation?.cancel()
                    session.clearContext()
                    session.notice = "Stopped."
                } else TelegramButton(R.drawable.msg_send, "Send", colors.primary, enabled = enabled && reading == 0 && !waits && (prompt.isNotBlank() || files.isNotEmpty()), sendOnRelease = true, onClick = ::send)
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
