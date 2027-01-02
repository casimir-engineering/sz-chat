package org.telegram.friends

import android.text.InputType
import android.text.TextUtils
import android.view.Gravity
import android.widget.EditText
import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.widget.doAfterTextChanged
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject
import org.telegram.ui.Components.EditTextSuggestionsFix

/** One explicitly requested editor focus, owned by the chat across composer remounts. */
internal class ComposerFocus {
    class Request(val stillApplies: () -> Boolean)

    var request by mutableStateOf<Request?>(null)
        private set
    private var handled: Request? = null

    fun show(stillApplies: () -> Boolean) { request = Request(stillApplies) }

    fun reply(draft: State<Draft>) {
        val selected = draft.value
        val quote = selected.reply?.quote ?: return
        val item = selected.quoted?.takeIf(String::isNotBlank)
        show {
            val current = draft.value
            // Native group replies carry an excerpt without a source item ID.
            // Keep those requests tied to the exact draft made by the action.
            if (item == null) current === selected
            else current.quoted == item && current.reply?.quote == quote
        }
    }
    fun cancel() { request = null }

    fun take(ticket: Request): Boolean {
        if (request !== ticket || handled === ticket) return false
        handled = ticket
        return true
    }
}

@Composable
internal fun Composer(id: String, draftState: MutableState<Draft>, state: JSONObject, onSent: () -> Unit,
                      focus: ComposerFocus, group: GroupSession? = null,
                      features: Set<String>? = null, most: Int = 20, page: List<JSONObject> = emptyList(), translate: JSONObject? = null, deliver: (suspend (Draft) -> Unit)? = null,
                      change: Changing? = null, show: (String) -> Unit = {}, report: (String?) -> Unit) {
    var draft by draftState
    val fieldState = fieldDraft(draftState, change)
    var field by fieldState
    var sending by remember(id) { mutableStateOf(false) }
    var attaching by remember(id) { mutableStateOf(false) }
    val enabled by rememberUpdatedState(state.optBoolean("enabled"))
    // A message can be changed also where nothing new can be written.
    val writes = enabled || change != null
    val submitted by rememberUpdatedState(onSent)
    val paused = !sending && draft.pending.isNotEmpty()
    val scope = rememberCoroutineScope()
    val colors = MaterialTheme.colorScheme
    val maxCharacters = state.optInt("max_characters").takeIf { state.has("max_characters") }
    val maxTextBytes = state.optInt("max_text_bytes", 32768)
    fun tooLong(draft: Draft): Boolean {
        if (maxCharacters != null) return draft.body.codePointCount(0, draft.body.length) > maxCharacters
        val text = draft.text
        // UTF-8 needs between one and three bytes per UTF-16 code unit, including surrogate pairs.
        return text.length > maxTextBytes ||
            (text.length > maxTextBytes / 3 && text.toByteArray().size > maxTextBytes)
    }
    val overLimit = remember(field.text, field.body, maxCharacters, maxTextBytes) { tooLong(field) }
    var editor by remember { mutableStateOf<EditText?>(null) }
    // Where the cursor is, or -1 while text is selected.
    var cursor by remember(id) { mutableIntStateOf(-1) }
    val formats = !isAppRef(id) || features != null && "format" in features
    val attaches = features == null || "photo" in features || "file" in features
    // Pictures being read that were pasted or came from the keyboard. Send waits for them.
    var reading by remember(id) { mutableIntStateOf(0) }
    // The photo that is looked at before it is sent.
    var looking by remember(id) { mutableStateOf<java.io.File?>(null) }
    val edits = remember(id) { Edits() }
    val emoji = remember(id) { EmojiPanelState() }
    val writer = rememberWriteTranslated(id, draftState)
    WriteTranslatedQuestions(writer, draft.own, translate)
    val focusTicket = focus.request
    val routeActive by rememberUpdatedState(LocalGalleryRouteActive.current)
    LaunchedEffect(focusTicket, editor, writes) {
        val ticket = focusTicket ?: return@LaunchedEffect
        val field = editor ?: return@LaunchedEffect
        if (!writes || !routeActive() || !ticket.stillApplies() || !focus.take(ticket)) return@LaunchedEffect
        // A message menu can still own the window as the editor attaches.
        kotlinx.coroutines.withTimeoutOrNull(1000) {
            while (!field.isAttachedToWindow || !field.hasWindowFocus()) kotlinx.coroutines.delay(16)
        } ?: return@LaunchedEffect
        if (focus.request !== ticket || !routeActive() || !ticket.stillApplies() || !field.isEnabled) return@LaunchedEffect
        if (emoji.open) emoji.toggle(field) else {
            field.requestFocus()
            field.context.getSystemService(android.view.inputmethod.InputMethodManager::class.java)
                ?.showSoftInput(field, android.view.inputmethod.InputMethodManager.SHOW_IMPLICIT)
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
    fun submit(original: Boolean = draft.original) {
        if (!enabled || reading > 0 || draft.empty || (!sending && draft.pending.isNotEmpty()) ||
            tooLong(draft)) return
        draft = draft.submit(original)
        // Clear synchronously: text typed before the next composition belongs
        // to the next message, even on a slow send.
        if (change == null) editor?.replaceBody("")
        drain()
    }
    // What is asked before a changed message goes out.
    var asking by remember(id) { mutableStateOf<JSONObject?>(null) }
    fun save(change: Changing, asked: Boolean = false) {
        report(null)
        // It can still be sent as a message of its own, where one can write and nothing else is written already.
        fun late(): String {
            if (!draft.empty || !enabled || !state.optBoolean("visible", true)) return tooLate("edit_message") + " Your new text stays here until you close it."
            draft = draft.withBody(change.draft.value.body)
            Changes.end(change)
            return tooLate("edit_message") + " You can send your text as a new message."
        }
        val now = page.firstOrNull { it.string("item_id") == change.item }?.entries("actions")
        val question = if (now == null) change.question else now.firstOrNull { it.string("action") == "edit_message" }?.optJSONObject("confirm")
        if (isAppRef(id) && !change.same && now?.none { it.string("action") == "edit_message" } == true) report(late())
        else if (question != null && !change.same && !asked) asking = question
        else scope.launch { change.save(id, group, ::late)?.let(report) }
    }
    asking?.let { question ->
        if (change == null) asking = null
        else ActionConfirmation(PendingAction(change.item, MessageCommand("edit_message", "item_id", change.item), question), { asking = null }) {
            asking = null
            save(change, asked = true)
        }
    }
    val context = androidx.compose.ui.platform.LocalContext.current
    fun take(given: GivenPictures, look: Boolean = false) {
        report(null)
        val much = when {
            !attaches -> state.string("files_note").ifBlank { "Photos can’t be sent in this chat." }
            draft.files.size + given.uris.size <= most -> null
            most == 1 -> "Send one photo at a time."
            else -> "Attach up to 20 files at once."
        }
        if (much != null) return report(much)
        reading++
        scope.launch {
            try {
                val files = withContext(Dispatchers.IO) { keepPictures(context.applicationContext, given, OwnCopies.place()) }
                draft = draft.withFiles(draft.files + files)
                if (look) looking = files.first()
                // Ready by the time it is sent.
                if (isAppRef(id)) launch(Dispatchers.IO) { files.forEach(SmallPhotos::of) }
            } catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { report("Couldn’t read this photo or video.") }
            finally { reading-- }
        }
    }
    fun takeFiles(uris: List<android.net.Uri>) {
        report(null)
        if (draft.files.size + uris.size > most) return report(if (most == 1) "Send one file at a time." else "Attach up to $most files at once.")
        reading++
        scope.launch {
            try {
                val files = withContext(Dispatchers.IO) { keepFiles(context.applicationContext, uris, OwnCopies.place()) }
                draft = draft.withFiles(draft.files + files)
                if (files.size < uris.size) report(unread(uris.size - files.size, uris.size))
            } catch (none: NoRoom) { report(none.message) }
            finally { reading-- }
        }
    }
    if (attaches) AttachSheet(attaching, (most - draft.files.size).coerceAtLeast(1), { attaching = false },
        if (features == null || "file" in features) ::takeFiles else null, report, state.string("files_note")) { take(GivenPictures(it, Unit), look = true) }
    if (looking != null) SendPreview(draftState, looking, edits, overLimit, formats, { looking = null }, smaller = isAppRef(id),
        if (enabled && reading == 0 && !paused) ({ original -> looking = null; submit(original) }) else null)
    val voice = rememberVoiceInput(id, draftState, change == null && (features == null || "voice" in features), change == null && enabled && reading == 0 && !paused,
        report, { submit() })
    // One thing at a time: a recording ends, and waits like the draft.
    LaunchedEffect(change) { if (change != null) voice.keep() }
    if (group == null && features == null && deliver == null) TellTyping(id, draftState, voice)
    // Everything that belongs to the message is in one floating part, with the round button beside its last row.
    Box(Modifier.fillMaxWidth().keepClear().padding(bottom = Sizes.fieldBottom)) {
    val end = Sizes.fieldSide + Sizes.field + 6.dp
    Box(Modifier.matchParentSize().padding(start = Sizes.fieldSide, end = end)
        .floating(androidx.compose.foundation.shape.RoundedCornerShape(Sizes.fieldCorner)))
    Column {
    Column(Modifier.fillMaxWidth().padding(start = Sizes.fieldSide, end = end)) {
    if (paused && change == null) {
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
    if (change != null) ChangingRow(change, show) else draft.reply?.let { reply ->
        Row(Modifier.fillMaxWidth().padding(start = 12.dp, top = 5.dp, end = 4.dp),
            verticalAlignment = Alignment.CenterVertically) {
            Icon(painterResource(R.drawable.input_reply), "Replying to", Modifier.size(26.dp), tint = colors.primary)
            Box(Modifier.weight(1f).padding(horizontal = 10.dp)) {
                // What is sent stays as it was written.
                val inYours = remember(reply.quote, draft.quoted, page) { translatedQuote(reply.quote, draft.quoted.orEmpty(), page) }
                QuotedText(inYours.ifEmpty { reply.quote }, limit = 2)
            }
            TelegramButton(R.drawable.msg_cancel, "Dismiss reply", colors.onSurfaceVariant, enabled) {
                draft = draft.replyingTo(null)
            }
        }
    }
    if (change == null) draft.own?.let { own -> OwnTextRow(writer, own, translate, enabled) { draft = draft.untranslated() } }
    if (group != null || change == null && features != null && "mention" in features) MentionChoices(id, group, field.body, cursor, editor) { field = field.mentioning(it) }
    if (overLimit) Text("Message is too long.", Modifier.padding(8.dp), color = colors.error)
    if (change == null && (draft.files.isNotEmpty() || reading > 0) && !voice.holds) Row(Modifier.horizontalScroll(rememberScrollState()).padding(8.dp), verticalAlignment = Alignment.CenterVertically) {
        draft.files.forEach { file ->
            val shown = if (isSeen(file)) rememberStill(file, 256) else null
            val remove = { draft = draft.withFiles(draft.files - file) }
            if (shown != null) Row(Modifier.padding(end = 6.dp).clip(androidx.compose.foundation.shape.RoundedCornerShape(8.dp))
                .background(colors.secondaryContainer), verticalAlignment = Alignment.CenterVertically) {
                Box(Modifier.size(52.dp).clickable(enabled, onClickLabel = "Show") { looking = file }, Alignment.Center) {
                    Image(shown, if (isVideo(file)) "Video" else "Photo", Modifier.fillMaxSize(), contentScale = androidx.compose.ui.layout.ContentScale.Crop)
                    if (isVideo(file)) Icon(painterResource(R.drawable.ic_play), null, Modifier.size(24.dp), tint = androidx.compose.ui.graphics.Color.White)
                }
                Box(Modifier.size(40.dp, 52.dp).clickable(enabled, onClick = remove)
                    .semantics { contentDescription = if (isVideo(file)) "Remove video" else "Remove photo" }, Alignment.Center) {
                    Text("×", color = colors.onSecondaryContainer, fontSize = 22.sp)
                }
            } else InputChip(selected = true, enabled = enabled, onClick = remove,
                modifier = Modifier.padding(end = 6.dp).semantics { contentDescription = "Remove ${fileLabel(file)}" },
                label = { Text(fileLabel(file) + "  ×") })
        }
        if (reading > 0) CircularProgressIndicator(Modifier.padding(12.dp).size(26.dp).semantics { contentDescription = "Reading" }, strokeWidth = 2.5.dp)
    }
    }
    // A recording is drawn 28 from the end of its row to the middle of the button.
    Box(Modifier.padding(end = 1.dp)) { VoiceRow(voice) { Row(Modifier.fillMaxWidth().padding(start = Sizes.fieldSide, end = Sizes.fieldSide - 1.dp), verticalAlignment = Alignment.Bottom) {
        Row(Modifier.weight(1f).underVoice(voice).padding(start = 2.dp, end = 6.dp), verticalAlignment = Alignment.Bottom) {
        Box(Modifier.size(Sizes.field)) { TelegramButton(if (emoji.open) R.drawable.input_keyboard else R.drawable.input_smile, if (emoji.open) "Keyboard" else "Emoji", Tones.fieldIcon.now, writes) { emoji.toggle(editor) } }
        Spacer(Modifier.width(6.dp))
        MessageEditor(fieldState, state.string("placeholder"), writes, least = Sizes.field, formats = formats, take = if (change != null) null else ({ take(it) })) {
            editor = it
            (it as? MessageField)?.moved = { cursor = it }
        }
        if (change == null) WriteTranslatedButton(writer, draft, translate, enabled && !voice.busy)
        if (!attaches || change != null) Spacer(Modifier.width(12.dp)) else Box(Modifier.size(Sizes.field)) { TelegramButton(R.drawable.input_attach, "Attach files", Tones.fieldIcon.now,
            enabled) {
            report(null)
            editor?.let { it.context.getSystemService(android.view.inputmethod.InputMethodManager::class.java)?.hideSoftInputFromWindow(it.windowToken, 0) }
            emoji.close()
            attaching = true
        } }
        }
        val sends = enabled && reading == 0 && !paused && !overLimit && !draft.empty && !voice.busy
        val saves = change != null && !change.saving && !overLimit && !field.empty
        Box(Modifier.size(Sizes.field)) { VoiceOrSend(voice, change == null && draft.empty, if (change != null) saves else sends) {
            if (change != null) TelegramButton(R.drawable.input_done, "Save", androidx.compose.ui.graphics.Color.White, saves) { save(change) }
            else TelegramButton(R.drawable.send_plane_24, state.string("send_label").ifBlank { "Send" }, androidx.compose.ui.graphics.Color.White, sends, sendOnRelease = true, onClick = voice::sendDraft)
        } }
    } } }
    }
    }
    EmojiPanel(emoji, editor, writes, report, stickerSender(id, group != null, features, enabled && deliver == null, report) { submitted() }.takeIf { change == null })
}

internal fun isPicture(file: java.io.File) = file.extension.lowercase() in setOf("jpg", "jpeg", "png", "webp", "heic", "gif")

@Composable
internal fun RowScope.MessageEditor(draftState: MutableState<Draft>, placeholder: String, enabled: Boolean,
                                    memoryOnly: Boolean = false, least: androidx.compose.ui.unit.Dp = 48.dp,
                                    ink: androidx.compose.ui.graphics.Color = Tones.fieldText.now, pale: androidx.compose.ui.graphics.Color = Tones.fieldHint.now,
                                    formats: Boolean = false, take: ((GivenPictures) -> Unit)? = null, editor: (EditText) -> Unit = {}) {
    var draft by draftState
    val accent = Tones.accent.now.toArgb()
    // The name is in the header already.
    val hint = if (placeholder.startsWith("Message ")) "Message" else placeholder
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
            addTextChangedListener(ComposerSuggestionsFix())
            doAfterTextChanged {
                val text = it.toString()
                if (text != draft.body) draft = draft.withBody(text)
            }
            // Only where the signs for them are read as styles. A linked app shows them as they are.
            if (formats) FieldStyles(this) { draft.mentions.filter { it.stands(draft.body) }.map { it.at until it.end } }
        }
    }, update = {
        it.textSize = messageSize.value
        it.says = hint
        if (it.isEnabled != enabled) it.isEnabled = enabled
        it.take = take
        it.forgetful(forget)
        it.setTextColor(ink.toArgb())
        it.setHintTextColor(pale.toArgb())
        it.mark(accent)
        editor(it)
        if (!TextUtils.equals(it.text, draft.body)) it.replaceBody(draft.body)
    }, modifier = Modifier.weight(1f).heightIn(min = least), shown = { draft.body.isEmpty() && isLabel(hint) })
}

private class ComposerSuggestionsFix : EditTextSuggestionsFix() {
    // Telegram only restores spans for equal-length replacements at offset zero.
    override fun beforeTextChanged(text: CharSequence?, start: Int, count: Int, after: Int) {
        if (start == 0 && count == after) super.beforeTextChanged(text, start, count, after)
    }

    override fun onTextChanged(text: CharSequence?, start: Int, before: Int, count: Int) {
        if (start != 0 || before != count) return
        try {
            super.onTextChanged(text, start, before, count)
        } finally {
            // Drop the saved span references before the next edit.
            super.beforeTextChanged("", 0, 0, 0)
        }
    }
}

private fun EditText.replaceBody(value: String) {
    beginBatchEdit()
    try {
        clearComposingText()
        text.replace(0, length(), value)
        setSelection(length())
    } finally { endBatchEdit() }
}
