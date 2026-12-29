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

private enum class Step { Engine, Key, Model, Agree, All, To, Never }

private fun engineName(engine: String) = if (engine == "relay") "SZ Chat" else "OpenRouter"
private fun engineNote(engine: String) = if (engine == "relay") "Free. Messages are sent to our server, which translates them and doesn’t keep them."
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
    fun run(problem: String, then: () -> Unit = {}, act: suspend () -> Unit) {
        if (busy) return
        busy = true
        error = null
        scope.launch {
            val done = try { act(); true }
                catch (cancel: CancellationException) { throw cancel }
                catch (_: Exception) { error = problem; false }
                finally { busy = false }
            if (done) then()
        }
    }
    fun load() = run("Couldn’t load these settings.") { Translation.load() }
    LaunchedEffect(Unit) { load() }
    val engines = state?.strings("engines").orEmpty().filter { it == "openrouter" || it == "relay" }.sortedByDescending { it == "relay" }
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
            val single = Translation.single
            Preference(if (single) "Translate chats" else "Translate messages", on,
                if (single) "A chat ${if (Translation.writing && state.optBoolean("chinese") && !to.startsWith("zh")) "with Chinese messages" else "in another language"} gets a bar at the top to translate it. You can always see the original."
                else "Messages in other languages appear in yours. You can always see the original.") { wanted ->
                when {
                    !wanted -> set(JSONObject().put("on", false))
                    // Without a key only the free one can start.
                    "relay" in engines && (engine.isEmpty() || engine == "openrouter" && Translation.secret.isEmpty() && !Translation.closed) ->
                        proceed(Setup("relay", model, true))
                    engine in engines -> proceed(Setup(engine, model, true))
                    engines.size == 1 -> proceed(Setup(engines.single(), model, true))
                    else -> step = Step.Engine
                }
            }
            if (on && single) Preference("Translate all chats", state.optBoolean("all"), "Without a tap in each chat. You can turn a chat off in its info.") {
                if (it) step = Step.All else set(JSONObject().put("all", false))
            }
            if (on && !single && state.optInt("chats") == 0) Text("To translate a chat, open its info and turn on “Translate this chat”.",
                Modifier.padding(start = 18.dp, end = 18.dp, bottom = 12.dp), color = colors.primary, fontSize = 15.sp, lineHeight = 20.sp)
            HorizontalDivider(thickness = .5.dp)
            SettingRow("My language", languageName(to), !busy) { step = Step.To }
            SettingRow("Never translate", never.joinToString(transform = ::languageName).ifEmpty { "Languages you read yourself." }, !busy) { step = Step.Never }
            if (Translation.writing) {
                // Whoever reads Chinese gets the others translated.
                if (!to.startsWith("zh")) Preference("Only translate messages with Chinese characters", state.optBoolean("chinese"),
                    "Messages in other languages stay as they are. You can still translate one from its menu.") { set(JSONObject().put("chinese", it)) }
                val button = WriteButton.of(androidx.compose.ui.platform.LocalContext.current)
                Preference("Translate button when writing", button.on,
                    "Left of the paperclip. It puts your message into the other person’s language. You see it before you send it.", button::set)
            }
            HorizontalDivider(thickness = .5.dp)
            Text("Translated by", Modifier.findable("Translated by").padding(start = 18.dp, top = 14.dp, bottom = 4.dp), color = colors.primary, fontSize = 15.sp)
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
            // Goes on only once this is done: what follows saves too.
            run("Couldn’t save the key. Try again.", { setup?.takeIf { key.isNotEmpty() }?.let(::proceed) ?: cancel() }) {
                Translation.keep(key)
                if (key.isNotEmpty()) try { Translation.set(JSONObject()) } // Tries again what the old key couldn't do.
                catch (cancel: CancellationException) { throw cancel }
                catch (_: Exception) { /* The key is saved all the same. */ }
            }
        }
        Step.Model -> ModelPicker(setup?.model.orEmpty().ifEmpty { model }, ::cancel, typed = false) { chosen ->
            setup?.let { proceed(it.copy(model = chosen)) }
        }
        Step.Agree -> setup?.let { next ->
            val own = next.engine == "openrouter"
            val name = Models.list?.firstOrNull { it.id == next.model }?.name ?: next.model
            fun agree() {
                cancel()
                set(JSONObject().put("engine", next.engine).put("agreed", true).apply {
                    if (own) put("model", next.model)
                    if (next.on) put("on", true).put("to", to)
                })
            }
            if (!own) SendToUs(::cancel, ::agree) else AlertDialog(onDismissRequest = ::cancel,
                title = { Text("Send messages to OpenRouter?") },
                text = { Text("In the chats you turn on, OpenRouter and the company behind $name receive the messages it translates, " +
                    "including what others wrote to you. We ask them not to keep any.") },
                dismissButton = { TextButton(::cancel) { Text("Cancel") } },
                confirmButton = { TextButton(::agree) { Text("Use OpenRouter") } })
        }
        Step.All -> AlertDialog(onDismissRequest = ::cancel, title = { Text("Translate all chats?") },
            text = { Text(if (engine == "relay") "What others write to you in all your chats will be sent to our server, which translates it and doesn’t keep it. " +
                    "You can turn a chat off in its info."
                else "OpenRouter and the company behind ${Models.list?.firstOrNull { it.id == model }?.name ?: model} receive what others write to you " +
                    "in all your chats. Your key pays for it. You can turn a chat off in its info.") },
            dismissButton = { TextButton(::cancel) { Text("Cancel") } },
            confirmButton = { TextButton({ cancel(); set(JSONObject().put("all", true).put("agreed", true)) }) { Text("Translate all") } })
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

/** Before the first text goes to our server. */
@Composable
internal fun SendToUs(close: () -> Unit, agree: () -> Unit) = AlertDialog(onDismissRequest = close,
    title = { Text("Send messages to our server?") },
    text = { Text("The messages you translate and the chats you turn on, including what others wrote to you, go to our server, encrypted " +
        "on the way. It translates them for free and doesn’t keep them.") },
    dismissButton = { TextButton(close) { Text("Cancel") } },
    confirmButton = { TextButton(agree) { Text("Translate") } })

@Composable
private fun SettingRow(title: String, value: String, enabled: Boolean, open: () -> Unit) {
    Column(Modifier.findable(title).fillMaxWidth().clickable(enabled = enabled, onClick = open).heightIn(min = 58.dp)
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
        "pictures you find or generate and the text of voice messages use its credit.", save: (String) -> Unit) {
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
internal fun Languages(title: String, known: List<String>, before: Set<String>, many: Boolean, close: () -> Unit, save: (Set<String>) -> Unit) {
    var chosen by remember { mutableStateOf(before) }
    var query by remember { mutableStateOf("") }
    val shown = known.filter { found(query, languageName(it), java.util.Locale.forLanguageTag(it).getDisplayLanguage(java.util.Locale.ENGLISH)) }
    AlertDialog(onDismissRequest = close, title = { Text(title) }, text = {
        val list = androidx.compose.foundation.lazy.rememberLazyListState()
        Column { ListSearch(query, known.size, Modifier.padding(bottom = 8.dp), "Search languages") { query = it; list.requestScrollToItem(0) }
        if (shown.isEmpty()) NothingFound()
        LazyColumn(state = list) { items(shown, key = { it }) { code ->
            val picked = code in chosen
            Row(Modifier.fillMaxWidth().then(if (many) Modifier.toggleable(picked, role = Role.Checkbox) { chosen = if (it) chosen + code else chosen - code }
                else Modifier.selectable(picked, role = Role.RadioButton) { save(setOf(code)) }).heightIn(min = 48.dp),
                Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
                if (many) Checkbox(picked, onCheckedChange = null) else RadioButton(picked, onClick = null)
                Text(languageName(code), fontSize = 16.sp)
            }
        } } }
    }, dismissButton = { if (many) TextButton(close) { Text("Cancel") } },
        confirmButton = { if (many) TextButton({ save(chosen) }) { Text("Save") } else TextButton(close) { Text("Cancel") } })
}

/** In a chat's info, while translation is on. */
@Composable
internal fun TranslateChat(chat: String, translate: JSONObject?, modifier: Modifier = Modifier) {
    // While translation is off there is nothing to turn on.
    if (translate == null || closed(translate) || !canTranslateChats()) return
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
        Text(if (translate.string("engine") == "relay") "Messages others write here ${if (on) "are" else "will be"} sent to our server, which translates them and doesn’t keep them."
            else "Messages others write here $will to OpenRouter and the company behind the model.",
            Modifier.padding(top = 4.dp), fontSize = 13.sp, lineHeight = 18.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
        if (failed) Text("Couldn’t change this. Try again.", fontSize = 13.sp, color = MaterialTheme.colorScheme.error)
    }
}

/** Under a linked app: every message others write there, in the reader's language. */
@Composable
internal fun TranslateApp(app: PluginApp) {
    LaunchedEffect(app.id) {
        try { Translation.load() }
        catch (cancel: CancellationException) { throw cancel }
        catch (_: Exception) { /* It shows what was known. */ }
    }
    if (!Translation.apps) return
    val settings = LocalTranslationSettings.current
    val state = Translation.state
    val on = Translation.all(app.id)
    var asking by remember(app.id) { mutableStateOf(false) }
    Row(Modifier.fillMaxWidth().toggleable(on, role = Role.Switch) { wanted ->
        when {
            !wanted -> Translation.app(app.id, false)
            state?.optBoolean("on") == true || !Translation.chosen && Translation.free -> Translation.first { asking = true }
            // It was turned off, or needs a key: that is done there.
            else -> settings()
        }
    }.padding(start = 6.dp, end = 12.dp, top = 6.dp, bottom = 10.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
        Column(Modifier.weight(1f)) {
            Text("Translate all chats", fontSize = 16.sp)
            val to = state?.string("to").orEmpty().ifEmpty { phoneLanguage(state?.strings("languages").orEmpty()) }
            Text("What others write there is shown in ${languageName(to)}.",
                fontSize = 13.sp, lineHeight = 18.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        Switch(on, onCheckedChange = null)
    }
    if (asking) AlertDialog(onDismissRequest = { asking = false }, title = { Text("Translate all ${app.name} chats?") },
        text = { Text("Messages others write in all your ${app.name} chats, also in new ones, " +
            if (state?.string("engine") == "relay") "will be sent to our server, which translates them and doesn’t keep them."
            else "will go to OpenRouter and the company behind the model. Your key pays for it.") },
        dismissButton = { TextButton({ asking = false }) { Text("Cancel") } },
        confirmButton = { TextButton({ asking = false; Translation.app(app.id, true) }) { Text("Translate all") } })
}

/** What a private chat says about its translation, for a page that doesn't show the chat itself. */
@Composable
internal fun chatTranslation(id: String, ready: Boolean): JSONObject? {
    var translate by remember(id, ready) { mutableStateOf<JSONObject?>(null) }
    LaunchedEffect(id, ready) {
        if (ready && Translation.offered) try { watchPreview(id) { translate = chatTranslate(it) } }
        catch (cancel: CancellationException) { throw cancel }
        catch (_: Exception) { /* The rest of the page doesn't need it. */ }
    }
    return translate
}

/** The small line under a translated message, or one that couldn't be. */
@Composable
internal fun TranslationLine(translation: JSONObject, original: Boolean, switch: () -> Unit, retry: () -> Unit) {
    val settings = LocalTranslationSettings.current
    // Most are there before anybody would read this.
    var slow by remember { mutableStateOf(false) }
    val waiting = translation.string("state") == "waiting"
    LaunchedEffect(waiting) { slow = false; if (waiting) { kotlinx.coroutines.delay(600); slow = true } }
    val from = translation.string("from").let { if (it.startsWith("zh")) "Chinese" else languageName(it) }
    val (words, tap) = when (translation.string("state")) {
        "ready" -> when {
            translation.optBoolean("uncertain") -> "Translated automatically from $from" to null
            original -> "Show translation" to switch
            else -> "Translated automatically from $from · Show original" to switch
        }
        "waiting" -> if (slow) "Translating…" to null else return
        "failed" -> when (translation.string("reason")) {
            "key" -> if (Translation.secret.isEmpty()) {
                if (Translation.closed) "Couldn’t translate · Try again" to retry else "Add your OpenRouter key to translate · Settings" to settings
            } else "OpenRouter doesn’t accept your key · Settings" to settings
            "credit" -> "Your OpenRouter credit is used up" to null
            "busy" -> "Too many translations right now. Try again in a minute." to retry
            "day" -> "That’s all for today. Free translation works again tomorrow." to null
            "long" -> "This message is too long to translate." to null
            else -> "Couldn’t translate · Try again" to retry
        }
        else -> return
    }
    Text(words, (if (tap == null) Modifier else Modifier.clickable(role = Role.Button, onClick = tap)).padding(vertical = 5.dp),
        fontSize = 12.sp, lineHeight = 16.sp, color = LocalContentColor.current.copy(alpha = .82f))
}
