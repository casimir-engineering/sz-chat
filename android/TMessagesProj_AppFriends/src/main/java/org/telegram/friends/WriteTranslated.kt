package org.telegram.friends

import android.content.Context
import android.os.SystemClock
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.edit
import app.shenzhen.friends.plugin.FriendsException
import kotlinx.coroutines.*
import org.json.JSONObject

/** What the person wrote before it was translated in the field: the way back to it. */
class OwnText internal constructor(val text: String, internal val mentions: List<Mention>, val to: String, val uncertain: Boolean)

/** Whether the button is in the writing field. */
internal class WriteButton(context: Context) {
    private val prefs = context.getSharedPreferences("translation", Context.MODE_PRIVATE)
    var on by mutableStateOf(prefs.getBoolean("write", true))
        private set

    fun set(value: Boolean) {
        on = value
        prefs.edit { putBoolean("write", value) }
    }

    companion object {
        private var shared: WriteButton? = null
        fun of(context: Context) = shared ?: WriteButton(context.applicationContext).also { shared = it }
    }
}

/** Puts the text in the field into another language. It never sends anything, and never replaces what was typed meanwhile. */
internal class WriteTranslated(private val chat: String, private val draft: MutableState<Draft>, private val scope: CoroutineScope) {
    var busy by mutableStateOf(false)
        private set
    /** Choosing the language to write in. */
    var choosing by mutableStateOf(false)
    /** Waits for the person's yes to where their words go. */
    var asks by mutableStateOf<(() -> Unit)?>(null)
    private var job: Job? = null
    private var asked = ""
    private var nearAt = 0L

    fun start(to: String? = null, agreed: Boolean = false) {
        val before = draft.value
        // Another language is made from the person's own words, not from a translation.
        val said = before.own?.text ?: before.body
        if (said.isBlank()) return
        job?.cancel()
        asked = before.body
        busy = true
        job = scope.launch {
            try {
                val done = Translation.write(chat, said, to, agreed)
                ensureActive()
                if (done.string("text").isBlank()) Translation.tell(FAILED)
                else if (draft.value.body == asked) draft.value = draft.value.translated(done.string("text"), done.string("to"), done.optBoolean("uncertain"))
            } catch (_: TimeoutCancellationException) { Translation.tell(FAILED) }
            catch (cancel: CancellationException) { throw cancel }
            catch (refused: FriendsException) { refused(refused.code, to) }
            catch (_: Exception) { Translation.tell(FAILED) }
            finally { if (job === coroutineContext[Job]) busy = false }
        }
    }

    /** While they write, every now and then. */
    fun near() {
        val now = SystemClock.elapsedRealtime()
        if (nearAt != 0L && now - nearAt < NEAR_MS) return
        nearAt = now
        scope.launch { runCatching { Translation.near(chat) } }
    }

    /** Nothing is translated here any more. What the person wrote stays, and so does the way back to it. */
    fun leave() {
        job?.cancel()
        busy = false
        choosing = false
        asks = null
    }

    /** Whoever types on keeps what they typed. */
    fun typed(body: String) {
        if (!busy || body == asked) return
        job?.cancel()
        busy = false
    }

    private fun refused(code: String, to: String?) {
        when (code) {
            "cancelled" -> Unit
            "no_language" -> choosing = true
            "not_allowed" -> asks = { start(to, agreed = true) }
            // The question there names the person's own messages too.
            "no_engine" -> if (!Translation.chosen && Translation.free) Translation.first { start(to, agreed = true) }
                else Translation.tell("Choose in Settings, under Translation, who translates.")
            "same" -> Translation.tell((to ?: draft.value.own?.to)?.let { "This is already in ${languageName(it)}." } ?: "This is already in that language.")
            "nothing" -> Translation.tell("There’s nothing to translate.")
            "long" -> Translation.tell("This is too long to translate.")
            "hidden" -> Translation.tell("Not translated: hidden words couldn’t be kept hidden.")
            "busy" -> Translation.tell("Too many translations right now. Try again in a minute.")
            "day" -> Translation.tell("That’s all for today. Free translation works again tomorrow.")
            "credit" -> Translation.tell("Your OpenRouter credit is used up.")
            "key" -> Translation.tell(if (Translation.secret.isEmpty() && !Translation.closed) "Add your OpenRouter key in Settings, under Translation."
                else if (Translation.refused) "OpenRouter doesn’t accept your key." else FAILED)
            else -> Translation.tell(FAILED)
        }
    }

    private companion object {
        const val FAILED = "Couldn’t translate this. Try again."
        const val NEAR_MS = 15_000L
    }
}

@Composable
internal fun rememberWriteTranslated(chat: String, draft: MutableState<Draft>): WriteTranslated {
    val scope = rememberCoroutineScope()
    val writer = remember(chat, draft) { WriteTranslated(chat, draft, scope) }
    LaunchedEffect(writer) { snapshotFlow { draft.value.body }.collect(writer::typed) }
    return writer
}

/** Left of the paperclip, while there are words to translate. */
@Composable
internal fun WriteTranslatedButton(writer: WriteTranslated, draft: Draft, translate: JSONObject?, enabled: Boolean) {
    if (!WriteButton.of(LocalContext.current).on || !Translation.writing || translate == null || closed(translate)) return
    if (draft.own != null || draft.body.none(Char::isLetter)) return
    LaunchedEffect(writer, draft.body) { writer.near() }
    val to = translate.string("write")
    val name = if (to.isEmpty()) "Translate" else "Translate to ${languageName(to)}"
    Box(Modifier.size(Sizes.field).combinedClickable(remember { MutableInteractionSource() }, ripple(bounded = false, radius = 20.dp), enabled = enabled && !writer.busy,
        role = Role.Button, onLongClickLabel = "Choose the language", onLongClick = { writer.choosing = true }) { if (to.isEmpty()) writer.choosing = true else writer.start() }
        .semantics { contentDescription = if (writer.busy) "Translating" else name }, Alignment.Center) {
        if (writer.busy) CircularProgressIndicator(Modifier.size(20.dp), color = Tones.accent.now, strokeWidth = 2.dp)
        else Icon(painterResource(R.drawable.msg_translate), null, Modifier.size(24.dp), tint = Tones.fieldIcon.now)
    }
}

/** Above the field, once its text is a translation: what the person wrote, and the way back to it. */
@Composable
internal fun OwnTextRow(writer: WriteTranslated, own: OwnText, translate: JSONObject?, enabled: Boolean, undo: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    Row(Modifier.fillMaxWidth().padding(start = 12.dp, top = 5.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
        if (writer.busy) CircularProgressIndicator(Modifier.padding(3.dp).size(20.dp), strokeWidth = 2.dp)
        else Icon(painterResource(R.drawable.msg_translate), null, Modifier.size(26.dp), tint = colors.primary)
        Column(Modifier.weight(1f).padding(horizontal = 10.dp)) {
            Text("Translated to ${languageName(own.to)}", (if (closed(translate)) Modifier
                else Modifier.clickable(enabled && !writer.busy, "Choose another language", Role.Button) { writer.choosing = true })
                .padding(vertical = 2.dp), color = colors.primary, fontSize = 14.sp, lineHeight = 18.sp, fontWeight = FontWeight.Medium)
            Text(own.text, fontSize = 14.sp, lineHeight = 18.sp, maxLines = 2, overflow = TextOverflow.Ellipsis)
            if (own.uncertain) Text("Check the numbers and links before you send it.", Modifier.padding(top = 2.dp), color = colors.error, fontSize = 13.sp, lineHeight = 17.sp)
        }
        TextButton(undo, enabled = enabled) { Text("Undo") }
    }
}

/** The questions before a text is translated. */
@Composable
internal fun WriteTranslatedQuestions(writer: WriteTranslated, own: OwnText?, translate: JSONObject?) {
    LaunchedEffect(writer, closed(translate)) { if (closed(translate)) writer.leave() }
    if (closed(translate)) return
    if (writer.choosing) Languages("Write in", Translation.state?.strings("languages").orEmpty(),
        setOfNotNull(own?.to ?: translate?.string("write")?.ifEmpty { null }), many = false, { writer.choosing = false }) { chosen ->
        writer.choosing = false
        chosen.firstOrNull()?.let { writer.start(it) }
    }
    writer.asks?.let { yes ->
        AlertDialog(onDismissRequest = { writer.asks = null }, title = { Text("Translate what you write?") },
            text = { Text(if (Translation.state?.string("engine") == "relay") "What you write goes to our server when you tap the button, encrypted on the way. " +
                    "It translates it for free and doesn’t keep it."
                else "What you write goes to OpenRouter and the company behind the model when you tap the button. Your key pays for it.") },
            dismissButton = { TextButton({ writer.asks = null }) { Text("Cancel") } },
            confirmButton = { TextButton({ writer.asks = null; yes() }) { Text("Translate") } })
    }
}
