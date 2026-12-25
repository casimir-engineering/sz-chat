package org.telegram.friends

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import org.json.JSONArray
import org.json.JSONObject

// Turning translation on, or choosing who does it: what is still to be asked before it is set.
private data class Setup(val engine: String, val model: String, val on: Boolean)

private enum class Step { Engine, Key, Model, Agree, To, Never }

private fun engineName(engine: String) = if (engine == "relay") "Microsoft, through SZ Chat" else "OpenRouter"
private fun engineNote(engine: String) = if (engine == "relay") "Free, with a daily limit. Messages go through our relay to Microsoft."
    else "You choose the model and pay with your own key. Messages go to OpenRouter and the company behind the model."

@Composable
internal fun TranslationSettings(back: () -> Unit) {
    val scope = rememberCoroutineScope()
    val colors = MaterialTheme.colorScheme
    val state = Translation.state
    var step by remember { mutableStateOf<Step?>(null) }
    var setup by remember { mutableStateOf<Setup?>(null) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    fun run(problem: String, act: suspend () -> Unit) {
        if (busy) return
        busy = true
        error = null
        scope.launch {
            try { act() }
            catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { error = problem }
            finally { busy = false }
        }
    }
    fun load() = run("Couldn’t load these settings.") { Translation.load() }
    LaunchedEffect(Unit) { load() }
    val engines = state?.strings("engines").orEmpty().filter { it == "openrouter" || it == "relay" }
    val known = state?.strings("languages").orEmpty()
    val on = state?.optBoolean("on") == true
    val engine = state?.string("engine").orEmpty()
    val model = state?.string("model").orEmpty()
    val to = state?.string("to").orEmpty().ifEmpty { phoneLanguage(known) }
    val never = state?.strings("never").orEmpty()
    fun set(fields: JSONObject) = run("Couldn’t save this. Try again.") { Translation.set(fields) }
    fun cancel() { step = null; setup = null }
    fun proceed(next: Setup) {
        setup = next
        val own = next.engine == "openrouter"
        val changed = next.engine != engine || own && next.model != model
        step = when {
            own && Translation.secret.isEmpty() -> Step.Key
            own && next.model.isEmpty() -> Step.Model
            changed -> Step.Agree
            else -> null
        }
        if (step == null) {
            setup = null
            set(JSONObject().apply { if (next.on) put("on", true).put("to", to) })
        }
    }
    Column(Modifier.fillMaxSize()) {
        Header("Translation", back = back)
        error?.let { Text(it, Modifier.padding(horizontal = 18.dp, vertical = 8.dp), color = colors.error) }
        if (state == null) {
            if (!busy) TextButton(::load, Modifier.padding(horizontal = 8.dp)) { Text("Try again") }
            return@Column
        }
        Column(Modifier.verticalScroll(rememberScrollState())) {
            Preference("Translate messages", on, "Messages in other languages appear in yours. You can always see the original.") { wanted ->
                when {
                    !wanted -> set(JSONObject().put("on", false))
                    engine in engines -> proceed(Setup(engine, model, true))
                    engines.size == 1 -> proceed(Setup(engines.single(), model, true))
                    else -> step = Step.Engine
                }
            }
            if (on && state.optInt("chats") == 0) Text("To translate a chat, open its info and turn on “Translate this chat”.",
                Modifier.padding(start = 18.dp, end = 18.dp, bottom = 12.dp), color = colors.primary, fontSize = 15.sp, lineHeight = 20.sp)
            HorizontalDivider(thickness = .5.dp)
            SettingRow("My language", languageName(to), !busy) { step = Step.To }
            SettingRow("Never translate", never.joinToString(transform = ::languageName).ifEmpty { "Languages you read yourself." }, !busy) { step = Step.Never }
            HorizontalDivider(thickness = .5.dp)
            Text("Translated by", Modifier.padding(start = 18.dp, top = 14.dp, bottom = 4.dp), color = colors.primary, fontSize = 15.sp)
            for (choice in engines) {
                EngineRow(choice, choice == engine, !busy) { if (choice != engine) proceed(Setup(choice, model, false)) }
                if (choice == "openrouter" && choice == engine) {
                    SettingRow("Model", Models.list?.firstOrNull { it.id == model }?.name ?: model, !busy) {
                        setup = Setup("openrouter", "", false)
                        step = Step.Model
                    }
                    SettingRow("OpenRouter key", keyState(), !busy) { step = Step.Key }
                }
            }
            Spacer(Modifier.height(20.dp))
        }
    }
    when (step) {
        null -> Unit
        Step.Engine -> AlertDialog(onDismissRequest = ::cancel, title = { Text("Translated by") }, text = {
            Column { for (choice in engines) EngineRow(choice, false, true) { proceed(Setup(choice, model, true)) } }
        }, confirmButton = { TextButton(::cancel) { Text("Cancel") } })
        Step.Key -> KeyDialog(busy, ::cancel) { key ->
            run("Couldn’t save the key. Try again.") {
                Translation.keep(key)
                if (key.isNotEmpty()) try { Translation.set(JSONObject()) } // Tries again what the old key couldn't do.
                catch (cancel: CancellationException) { throw cancel }
                catch (_: Exception) { /* The key is saved all the same. */ }
                val next = setup
                if (next != null && key.isNotEmpty()) proceed(next) else cancel()
            }
        }
        Step.Model -> ModelPicker(setup?.model.orEmpty().ifEmpty { model }, ::cancel, typed = false) { chosen ->
            setup?.let { proceed(it.copy(model = chosen)) }
        }
        Step.Agree -> setup?.let { next ->
            val own = next.engine == "openrouter"
            val name = Models.list?.firstOrNull { it.id == next.model }?.name ?: next.model
            AlertDialog(onDismissRequest = ::cancel,
                title = { Text(if (own) "Send messages to OpenRouter?" else "Send messages to Microsoft?") },
                text = { Text(if (own) "In the chats you turn on, OpenRouter and the company behind $name receive the messages it translates, " +
                    "including what others wrote to you. We ask them not to keep any."
                    else "In the chats you turn on, our relay and Microsoft can read the messages they translate, including what others wrote " +
                        "to you. Neither keeps them. Your other chats stay as private as before.") },
                dismissButton = { TextButton(::cancel) { Text("Cancel") } },
                confirmButton = { TextButton({
                    cancel()
                    set(JSONObject().put("engine", next.engine).put("agreed", true).apply {
                        if (own) put("model", next.model)
                        if (next.on) put("on", true).put("to", to)
                    })
                }) { Text(if (own) "Use OpenRouter" else "Use Microsoft") } })
        }
        Step.To -> Languages("My language", known, setOf(to), many = false, ::cancel) { chosen ->
            cancel()
            chosen.firstOrNull()?.let { set(JSONObject().put("to", it)) }
        }
        Step.Never -> Languages("Never translate", known.filter { it != to }, never.toSet(), many = true, ::cancel) { chosen ->
            cancel()
            set(JSONObject().put("never", JSONArray(known.filter { it in chosen })))
        }
    }
}

@Composable
private fun SettingRow(title: String, value: String, enabled: Boolean, open: () -> Unit) {
    Column(Modifier.fillMaxWidth().clickable(enabled = enabled, onClick = open).heightIn(min = 58.dp)
        .padding(horizontal = 18.dp, vertical = 9.dp), Arrangement.Center) {
        Text(title, fontSize = 17.sp)
        Text(value, fontSize = 14.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

@Composable
private fun EngineRow(engine: String, chosen: Boolean, enabled: Boolean, choose: () -> Unit) {
    Row(Modifier.fillMaxWidth().selectable(chosen, enabled = enabled, role = Role.RadioButton, onClick = choose)
        .padding(horizontal = 18.dp, vertical = 9.dp), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f).padding(end = 12.dp)) {
            Text(engineName(engine), fontSize = 17.sp)
            Text(engineNote(engine), fontSize = 14.sp, lineHeight = 18.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        RadioButton(chosen, onClick = null)
    }
}

internal fun keyState() = when {
    Translation.secret.isNotEmpty() -> if (Translation.refused) "OpenRouter doesn’t accept it" else "Saved on this phone"
    Translation.closed -> "Can’t be opened right now"
    else -> "Not added yet"
}

/** Asks for the key, saves it for everything that uses OpenRouter, and goes on with what needed it. */
@Composable
internal fun AskKey(close: () -> Unit, saved: () -> Unit = {}) {
    val context = androidx.compose.ui.platform.LocalContext.current
    val scope = rememberCoroutineScope()
    var busy by remember { mutableStateOf(false) }
    KeyDialog(busy, close) { key ->
        busy = true
        scope.launch {
            try {
                Translation.keep(key)
                close()
                if (key.isNotEmpty()) saved()
            } catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { android.widget.Toast.makeText(context, "Couldn’t save the key. Try again.", android.widget.Toast.LENGTH_SHORT).show() }
            finally { busy = false }
        }
    }
}

@Composable
internal fun KeyDialog(busy: Boolean, close: () -> Unit,
    why: String = "Create a key at openrouter.ai/keys. You enter it once, and it is saved on this phone. The assistant, translations, " +
        "pictures you generate and the text of voice messages use its credit.", save: (String) -> Unit) {
    var secret by remember { mutableStateOf("") }
    var another by remember { mutableStateOf(false) }
    if (Translation.closed && !another) {
        val scope = rememberCoroutineScope()
        var trying by remember { mutableStateOf(true) }
        var told by remember { mutableStateOf(false) }
        suspend fun open() {
            trying = true
            try { if (Translation.reopen() && Translation.secret.isNotEmpty()) save(Translation.secret) }
            finally { trying = false; told = true }
        }
        LaunchedEffect(Unit) { open() }
        if (!told) return
        AlertDialog(onDismissRequest = close, title = { Text("OpenRouter key") },
            text = { Text("Your saved key can’t be opened right now. Try again. If that doesn’t help, restart the phone.") },
            dismissButton = { TextButton({ another = true }, enabled = !trying) { Text("Enter a key") } },
            confirmButton = { TextButton({ scope.launch { open() } }, enabled = !trying && !busy) { Text("Try again") } })
        return
    }
    AlertDialog(onDismissRequest = close, title = { Text("OpenRouter key") }, text = {
        Column {
            Text(when {
                Translation.secret.isEmpty() -> why
                Translation.refused -> "OpenRouter doesn’t accept your saved key. Enter another one. You can create it at openrouter.ai/keys."
                else -> "Your key is saved on this phone. The assistant, translations, pictures you generate and the text of voice messages use it. " +
                    "To replace it, enter another one. If you forget it, all of them stop until you enter a key again."
            })
            SecretField(secret) { secret = it }
            if (Translation.secret.isNotEmpty()) TextButton({ save("") }, enabled = !busy) { Text("Forget key") }
        }
    }, dismissButton = { TextButton(close) { Text("Cancel") } },
        confirmButton = { TextButton({ save(secret.trim()) }, enabled = !busy && validSecret(secret.trim())) { Text("Save") } })
}

@Composable
private fun Languages(title: String, known: List<String>, before: Set<String>, many: Boolean, close: () -> Unit, save: (Set<String>) -> Unit) {
    var chosen by remember { mutableStateOf(before) }
    AlertDialog(onDismissRequest = close, title = { Text(title) }, text = {
        LazyColumn { items(known, key = { it }) { code ->
            val picked = code in chosen
            Row(Modifier.fillMaxWidth().then(if (many) Modifier.toggleable(picked, role = Role.Checkbox) { chosen = if (it) chosen + code else chosen - code }
                else Modifier.selectable(picked, role = Role.RadioButton) { save(setOf(code)) }).heightIn(min = 48.dp),
                Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
                if (many) Checkbox(picked, onCheckedChange = null) else RadioButton(picked, onClick = null)
                Text(languageName(code), fontSize = 16.sp)
            }
        } }
    }, dismissButton = { if (many) TextButton(close) { Text("Cancel") } },
        confirmButton = { if (many) TextButton({ save(chosen) }) { Text("Save") } else TextButton(close) { Text("Cancel") } })
}

/** In a chat's info, while translation is on. */
@Composable
internal fun TranslateChat(chat: String, translate: JSONObject?, modifier: Modifier = Modifier) {
    if (translate == null) return
    val scope = rememberCoroutineScope()
    var busy by remember(chat) { mutableStateOf(false) }
    var failed by remember(chat) { mutableStateOf(false) }
    val on = translate.optBoolean("on")
    val will = if (on) "go" else "will go"
    Column(modifier.fillMaxWidth().toggleable(on, enabled = !busy, role = Role.Switch) {
        busy = true
        failed = false
        scope.launch {
            try { Translation.chat(chat, it) }
            catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { failed = true }
            finally { busy = false }
        }
    }) {
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
            Text("Translate this chat", Modifier.weight(1f), fontSize = 16.sp)
            Switch(on, onCheckedChange = null, enabled = !busy)
        }
        Text(if (translate.string("engine") == "relay") "Messages others write here $will through our relay to Microsoft."
            else "Messages others write here $will to OpenRouter and the company behind the model.",
            Modifier.padding(top = 4.dp), fontSize = 13.sp, lineHeight = 18.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
        if (failed) Text("Couldn’t change this. Try again.", fontSize = 13.sp, color = MaterialTheme.colorScheme.error)
    }
}

/** What a private chat says about its translation, for a page that doesn't show the chat itself. */
@Composable
internal fun chatTranslation(id: String, ready: Boolean): JSONObject? {
    var translate by remember(id, ready) { mutableStateOf<JSONObject?>(null) }
    LaunchedEffect(id, ready) {
        if (ready && Translation.offered) try { watchPreview(id) { translate = it.optJSONObject("translate") } }
        catch (cancel: CancellationException) { throw cancel }
        catch (_: Exception) { /* The rest of the page doesn't need it. */ }
    }
    return translate
}

/** The small line under a translated message, or one that couldn't be. */
@Composable
internal fun TranslationLine(translation: JSONObject, original: Boolean, switch: () -> Unit, retry: () -> Unit) {
    val settings = LocalTranslationSettings.current
    val from = translation.string("from").let { if (it.startsWith("zh")) "Chinese" else languageName(it) }
    val (words, tap) = when (translation.string("state")) {
        "ready" -> when {
            translation.optBoolean("uncertain") -> "Translated automatically from $from" to null
            original -> "Show translation" to switch
            else -> "Translated automatically from $from · Show original" to switch
        }
        "failed" -> when (translation.string("reason")) {
            "key" -> if (Translation.secret.isEmpty()) {
                if (Translation.closed) "Not translated · Try again" to retry else "Add your OpenRouter key to translate · Settings" to settings
            } else "OpenRouter doesn’t accept your key · Settings" to settings
            "credit" -> "Your OpenRouter credit is used up" to null
            "day" -> "No more translations today" to null
            "month" -> "No more translations this month" to null
            else -> "Not translated · Try again" to retry
        }
        else -> return
    }
    Text(words, (if (tap == null) Modifier else Modifier.clickable(role = Role.Button, onClick = tap)).padding(vertical = 5.dp),
        fontSize = 12.sp, lineHeight = 16.sp, color = LocalContentColor.current.copy(alpha = .82f))
}
