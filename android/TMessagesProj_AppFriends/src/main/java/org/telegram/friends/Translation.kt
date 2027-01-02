package org.telegram.friends

import android.content.Context
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.runtime.*
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import org.json.JSONArray
import org.json.JSONObject
import java.io.IOException
import java.util.Locale

/** Opens the settings of the translation. */
internal val LocalTranslationSettings = staticCompositionLocalOf<() -> Unit> { {} }

/**
 * Messages in the reader's language. The library decides what to translate and keeps the results. The app says what is
 * on screen, sends the requests with the person's own key, and draws what comes back.
 */
internal object Translation {
    var state by mutableStateOf<JSONObject?>(null)
        private set
    /** The person's one OpenRouter key, for everything that uses OpenRouter. It leaves this phone only in requests to it. */
    var secret by mutableStateOf("")
        private set
    /** Whether a key is saved is not known yet, or it couldn't be opened. No reason to ask for one again. */
    var closed by mutableStateOf(true)
        private set
    /** OpenRouter doesn't accept [secret]. */
    var refused by mutableStateOf(false)
        private set
    private lateinit var app: Context
    private var owner = ""
    private var file: SealedFile? = null
    private val opening = Mutex()
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

    val offered get() = "translate.v1" in FriendsHost.helperCapabilities()
    /** Single messages, and a chat from its next message on. */
    val single get() = "translate.v2" in FriendsHost.helperCapabilities()
    /** Who translates was chosen and can do it. */
    val chosen get() = state?.string("engine").orEmpty().isNotEmpty()
    /** Our own server is there for whoever has not chosen yet. */
    val free get() = "relay" in state?.strings("engines").orEmpty()
    /** What waits for the person's yes to our server. */
    var asks by mutableStateOf<(() -> Unit)?>(null)
        private set
    /** Something to tell the person once. */
    var notice by mutableStateOf<String?>(null)
        private set
    /** Goes up when messages on screen are worth another try. */
    var round by mutableIntStateOf(0)
        private set

    fun told() { notice = null }
    fun tell(words: String) { notice = words }

    /** Whether the library can leave messages without Chinese characters as they are, and translate what is being written. */
    val writes get() = single && state?.has("chinese") == true

    /** Whoever turned translation off gets no button for it either. Before anybody chose, it asks. */
    val writing get() = writes && if (chosen) state?.optBoolean("on") == true else free

    /** Messages that arrive are translated right away, also while no screen is open. */
    fun install(context: Context) {
        app = context.applicationContext
        scope.launch {
            combine(FriendsHost.ready, FriendsHost.list) { ready, list ->
                // The number goes up with every message that waits for this app.
                if (ready) list?.optJSONObject("footer")?.string("friends_id").orEmpty() to (list?.optLong("translate_work") ?: 0) else "" to 0L
            }.distinctUntilChanged().collect { (account, work) ->
                if (account.isBlank() || work == 0L) return@collect
                open(account)
                ask("translate_next", JSONObject())
            }
        }
    }

    suspend fun open(account: String) = opening.withLock {
        // While the library starts again there is no account for a moment.
        if (account.isBlank()) return@withLock
        if (account != owner) {
            // Another account chose something else. At the start it may be loaded already, and nothing would load it again.
            if (owner.isNotEmpty()) state = null
            question = null
            asks = null
            secret = ""
            closed = true
            refused = false
            owner = account
            file = SealedFile(app, "szchat.translate.1", "TranslateKey", "szchat.translate.1/$account")
        }
        if (closed) read()
    }

    /** Tries again to open the saved key. False: it is still closed. */
    suspend fun reopen() = opening.withLock {
        if (closed) read()
        !closed
    }

    private suspend fun read() {
        val own = file ?: return
        for (pause in listOf(0L, 200, 1000)) {
            delay(pause)
            val found = withContext(Dispatchers.IO) { runCatching { own.read()?.let { String(it, Charsets.UTF_8) }.orEmpty() } }
            if (found.isSuccess) {
                secret = found.getOrThrow().takeIf(::validSecret).orEmpty()
                closed = false
                return
            }
        }
    }

    /** Saves the key for all that uses it. An empty one forgets it for all. */
    suspend fun keep(key: String) = opening.withLock {
        val own = checkNotNull(file)
        withContext(Dispatchers.IO) { if (key.isEmpty()) own.delete() else own.write(key.toByteArray()) }
        secret = key
        closed = false
        refused = false
    }

    /** What OpenRouter said about [key]. */
    fun answered(key: String, accepted: Boolean) { if (key == secret) refused = !accepted }

    suspend fun load() {
        state = FriendsHost.call("translate_state", JSONObject())
        // Once: from here on a chat may offer it where nobody was chosen yet. The library then needs the reader's language.
        val now = state ?: return
        // And that only messages with Chinese characters are translated, until the person turns that off.
        val first = now.has("first") && !now.optBoolean("first")
        val chinese = now.has("chinese") && now.isNull("chinese")
        if (first || chinese) try {
            set(JSONObject().apply {
                if (first) put("first", true)
                if (chinese) put("chinese", true)
                if (now.string("to").isEmpty()) put("to", phoneLanguage(now.strings("languages"))) })
        } catch (cancel: CancellationException) { throw cancel }
        catch (_: Exception) { /* What was chosen isn't there just now. The next time it is. */ }
    }

    suspend fun set(fields: JSONObject) {
        // On from the first change on, also where it could not be set when the app started.
        if (state?.has("chinese") == true && state?.isNull("chinese") == true && !fields.has("chinese")) fields.put("chinese", true)
        state = FriendsHost.call("translate_set", fields)
    }

    suspend fun chat(id: String, on: Boolean) {
        FriendsHost.call("translate_chat", JSONObject().put("conversation_id", id).put("on", on))
    }

    /** Whether the library can translate all chats of a linked app. */
    val apps get() = state?.has("apps") == true

    /** Whether all chats of the linked app [id] are translated. */
    fun all(id: String) = state?.optBoolean("on") == true && id in state?.strings("apps").orEmpty()

    /** Translates all chats of the linked app [id], or no longer. The person has said yes to where the messages go. */
    fun app(id: String, on: Boolean) = act { all(id, on) }

    private suspend fun all(id: String, on: Boolean) {
        FriendsHost.call("translate_app", JSONObject().put("app", id).put("on", on).apply { if (on) put("agreed", true) })
        load()
        round++
    }

    /** A chat of a linked app that is to be translated: all chats there, or only this one? */
    class Question(val chat: String, val app: PluginApp, val engine: String, val ways: List<String>, val told: Boolean)
    var question by mutableStateOf<Question?>(null)
        private set

    private val answers get() = app.getSharedPreferences("translation", Context.MODE_PRIVATE)
    private val account get() = FriendsHost.list.value?.optJSONObject("footer")?.string("friends_id").orEmpty()
    private fun known(what: String) = answers.getBoolean("$account/$what", false)
    private fun know(vararg what: String) = answers.edit().apply { for (one in what) putBoolean("$account/$one", true) }.apply()

    /** The linked app that [chat] is from. */
    suspend fun appOf(chat: String): PluginApp? = if (!apps || !isAppRef(chat)) null else
        FriendsHost.call("plugin_apps", JSONObject()).entries("apps").map(PluginApp::decode).firstOrNull { it.linked && chat.startsWith("app:${it.id}:") }

    /** Whether a move to our server would leave no other chat behind. */
    private val moves get() = free && state?.optBoolean("keeps") == true

    /** Translates [chat]. In a linked app it asks once whether all chats there are meant, and with [every] always unless that was answered.
     *  [rest]: its app's own translations are shown, and what it left out is wanted too. */
    fun start(chat: String, every: Boolean = false, rest: Boolean = false): Unit = act {
        load()
        // A linked app's own translations need nobody.
        if (!chosen && !every && !rest && isAppRef(chat)) try { turnOn(chat); return@act }
        catch (cancel: CancellationException) { throw cancel }
        catch (_: Exception) { /* It has none here. */ }
        if (!chosen) check(free)
        // Nobody was chosen yet: it is our server then, once the person has read that.
        val engine = state?.string("engine").orEmpty().ifEmpty { "relay" }
        val from = appOf(chat)
        when {
            from != null && !all(from.id) && (every || !chosen || !known("asked/$engine/${from.id}")) ->
                if (chosen && every && known("told/$engine")) everywhere(from.id, chat)
                else question = Question(chat, from, engine, if (engine == "openrouter" && moves) listOf("relay", engine) else listOf(engine), chosen && known("told/$engine"))
            !chosen -> first { start(chat, rest = rest) }
            else -> turnOn(chat)
        }
    }

    /** Translates [chat] from its next message on. */
    fun next(chat: String) = first { turn(chat, true, next = true) }

    fun dismiss() { question = null }

    /** [chat], or an app where null, may not be translated any more: what is being asked about it goes. */
    fun leave(chat: String?) {
        if (chat == null || question?.chat == chat) question = null
        asks = null
    }

    /** The answer to [question]: translated by [engine], in every chat of the app or only in this one. */
    fun settle(engine: String, every: Boolean) {
        val asked = question ?: return
        question = null
        act {
            if (engine != state?.string("engine")) choose(engine)
            if (every) everywhere(asked.app.id, asked.chat) else turnOn(asked.chat)
            know("told/$engine", "asked/$engine/${asked.app.id}")
        }
    }

    private suspend fun everywhere(id: String, chat: String) {
        all(id, true)
        // One that was turned off stays off, but this is where the person asked for it.
        if (snapshotOf("conversation_preview", JSONObject().put("conversation_id", chat))?.optJSONObject("translate")?.optBoolean("on") == false) turnOn(chat)
    }

    private suspend fun turnOn(chat: String) { FriendsHost.call("translate_chat", JSONObject().put("conversation_id", chat).put("on", true)) }

    /** Asks whether our server may translate, where nobody was chosen yet, and goes on with [next]. */
    fun first(next: () -> Unit) { if (!chosen && free) asks = next else next() }

    private fun act(work: suspend () -> Unit) {
        scope.launch {
            try { work() }
            catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { notice = "Couldn’t do this. Try again." }
        }
    }

    /** Translates these messages now, whether or not their chat is translated. */
    fun message(chat: String, items: List<String>): Unit = if (!chosen && free) asks = { message(chat, items) } else act {
        val answer = FriendsHost.call("translate_message", JSONObject().put("conversation_id", chat).put("item_ids", JSONArray(items)))
        val languages = answer.strings("languages")
        if (languages.isEmpty()) notice = if (items.size == 1) "There’s nothing to translate in this message." else "There’s nothing to translate in these messages."
        finish(answer)
    }

    /** [engine] translates from now on. The person has said yes to it. */
    private suspend fun choose(engine: String) {
        val to = state?.string("to").orEmpty().ifEmpty { phoneLanguage(state?.strings("languages").orEmpty()) }
        set(JSONObject().put("engine", engine).put("agreed", true).put("on", true).put("to", to).apply { if (!chosen) put("all", false) })
    }

    /** The person's answer to what [asks] waits for. */
    fun answer(yes: Boolean) {
        val next = asks ?: return
        asks = null
        if (yes) act {
            choose("relay")
            next()
        }
    }

    /** Turns the translation of a chat on or off, with [next] only from its next message on. */
    fun turn(chat: String, on: Boolean, next: Boolean = false) = act {
        FriendsHost.call("translate_chat", JSONObject().put("conversation_id", chat).put("on", on).apply { if (next) put("from", "next") })
    }

    fun hide(chat: String) = act { FriendsHost.call("translate_chat", JSONObject().put("conversation_id", chat).put("hide", true)) }

    fun never(language: String) = act { set(JSONObject().put("never", JSONArray((state?.strings("never").orEmpty() + language).distinct()))) }

    fun to(language: String) = act {
        set(JSONObject().put("to", language))
        round++
    }

    // Their answers bring work, so these outlive the screen that asks.
    fun visible(chat: String, items: List<String>) =
        ask("translate_visible", JSONObject().put("conversation_id", chat).put("item_ids", JSONArray(items.take(40))))

    fun retry(chat: String, item: String) =
        ask("translate_retry", JSONObject().put("conversation_id", chat).put("item_id", item))

    /** Tries one message again. */
    fun once(chat: String, item: String) { if (single) message(chat, listOf(item)) else retry(chat, item) }

    /** What the person is writing in [chat], as `{text, to, uncertain?}`. [to]: in this language, there from now on. */
    suspend fun write(chat: String, text: String, to: String?, agreed: Boolean): JSONObject {
        val answer = FriendsHost.call("translate_draft", JSONObject().put("conversation_id", chat).put("text", text).putOpt("to", to)
            .apply { if (agreed) put("agreed", true) }, 65_000)
        return answer.optJSONObject("job")?.let { FriendsHost.call("translate_result", work(it)) } ?: answer
    }

    /** The person writes something they may want translated: the library gets ready, so that they wait less. */
    suspend fun near(chat: String) { if ("translate.near" in FriendsHost.helperCapabilities()) FriendsHost.call("translate_draft_near", JSONObject().put("conversation_id", chat)) }

    private fun ask(kind: String, fields: JSONObject) {
        scope.launch {
            try { finish(FriendsHost.call(kind, fields)) }
            catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { /* The original stays. The next message on screen asks again. */ }
        }
    }

    private suspend fun finish(answer: JSONObject) {
        var job = answer.optJSONObject("job") ?: return
        // Off screen the phone would sleep, or stop the app, in the middle of it.
        BackgroundCalls.hold()
        val lock = PushWake.awake(app, 60_000)
        try {
            while (true) {
                delay(job.optLong("after").coerceIn(0, 5) * 1000) // The same once more, after a lost connection.
                job = FriendsHost.call("translate_result", work(job)).optJSONObject("job") ?: break
            }
        } finally {
            BackgroundCalls.release()
            if (lock.isHeld) lock.release()
        }
    }

    private suspend fun work(job: JSONObject): JSONObject {
        val answer = JSONObject().put("job", job.getLong("job"))
        val open = reopen()
        val key = secret
        return try {
            check(job.string("engine") == "openrouter" && open)
            if (key.isEmpty()) answer.put("error", "key")
            else answer.put("content", openRouter(key, job.getJSONObject("body")))
        } catch (cancel: CancellationException) { throw cancel }
        catch (failure: ModelFailure) {
            answer.put("error", when (failure.code) { 401 -> "key"; 402 -> "credit"; 429 -> "busy"; else -> "failed" })
                .putOpt("retry_after", failure.wait)
        } catch (_: IOException) { answer.put("error", "offline") }
        catch (_: Exception) { answer.put("error", "failed") }
    }
}

/** Tells the library which messages of [chat] are on screen while it is translated. */
@Composable
internal fun TranslateVisible(chat: String, list: LazyListState, items: List<JSONObject>, translate: JSONObject?) {
    val current by rememberUpdatedState(items)
    val owner = LocalLifecycleOwner.current
    val on = translate?.optBoolean("on") == true
    val engine = translate?.string("engine")
    LaunchedEffect(chat, list, on, engine, owner, Translation.round) {
        if (on) owner.repeatOnLifecycle(Lifecycle.State.RESUMED) {
            try {
                snapshotFlow {
                    val rows = current
                    list.layoutInfo.visibleItemsInfo.sortedBy { it.index }.mapNotNull { place ->
                        val row = rows.getOrNull(place.index) ?: return@mapNotNull null
                        val id = row.string("item_id")
                        if (id != place.key || unfinished(row)) return@mapNotNull null
                        id to row.string("text").ifEmpty { copyText(row) }
                    }
                }.distinctUntilChanged().collectLatest { shown ->
                    delay(200) // Not every message that only scrolls past.
                    if (shown.isNotEmpty()) Translation.visible(chat, shown.map { it.first })
                }
            } finally { Translation.visible(chat, emptyList()) }
        }
    }
}

/** What the reader's phone is set to, among the languages there are. */
internal fun phoneLanguage(known: List<String>, locale: Locale = Locale.getDefault()): String {
    val code = if (locale.language != "zh") locale.language
        else if (locale.script == "Hant" || locale.script.isEmpty() && locale.country in setOf("TW", "HK", "MO")) "zh-Hant" else "zh-Hans"
    return if (code in known) code else "en"
}

internal fun languageName(code: String): String = when (code) {
    "zh-Hans" -> "Chinese (Simplified)"
    "zh-Hant" -> "Chinese (Traditional)"
    else -> Locale.forLanguageTag(code).getDisplayLanguage(Locale.ENGLISH).ifBlank { code }
}

/** For the menu of a message that is too long, in a chat that is translated. */
internal fun tooLongToTranslate(item: JSONObject, translate: JSONObject?): List<MenuChoice> {
    if (translate?.optBoolean("on") != true || item.string("direction") != "in" || item.has("translation") || unfinished(item)) return emptyList()
    val words = item.string(if (item.string("kind") == "transfer") "caption" else "text")
    return if (words.codePointCount(0, words.length) <= 4000) emptyList()
        else listOf(MenuChoice("Too long to translate", R.drawable.msg_translate, null))
}

/** The translation of a message, without the quote above it. */
internal fun translated(item: JSONObject): String {
    val ready = item.optJSONObject("translation")?.takeIf { it.string("state") == "ready" } ?: return ""
    val original = if (item.string("kind") == "transfer") item.string("caption") else item.string("text").let { splitReply(it)?.body ?: it }
    return covered(splitTranslation(ready.string("text"))?.body ?: ready.string("text"), original, quote = false)
}

/** A translation can lose the signs around hidden words. Then all of it is hidden, until it is tapped like the original. */
private fun covered(translation: String, original: String, quote: Boolean) =
    if (translation.isBlank() || hiddenParts(translation, quote) >= hiddenParts(original, quote)) translation else "||" + translation.replace("||", "").trim() + "||"

/** Like [splitReply], for a quote of any length: a translation can be much longer than what was quoted. */
private fun splitTranslation(text: String): QuotedMessage? {
    val end = text.indexOf("\n\n")
    if (end < 0 || !text.startsWith(">")) return null
    val lines = text.substring(0, end).lines()
    if (lines.any { !it.startsWith(">") }) return null
    return QuotedMessage(lines.joinToString("\n") { it.substring(1).trim() }, text.substring(end + 2))
}

/** What [item] quotes, in the reader's language. */
internal fun translatedQuote(item: JSONObject, page: List<JSONObject>): String {
    val quoted = item.optJSONObject("quote")
    val words = quoted?.string("text").orEmpty().ifBlank { splitReply(item.string("text"))?.quote ?: return "" }
    return translatedQuote(words, quoted?.string("item_id").orEmpty(), page, item).ifEmpty { covered(item.string("quote_translation"), words, quote = true) }
}

/**
 * The quoted [words] in the reader's language: as the message they are from is translated on this [page], or as they
 * were translated together with [item], which quotes them. Blank without a translation.
 */
internal fun translatedQuote(words: String, from: String, page: List<JSONObject>, item: JSONObject? = null): String {
    val start = words.trim().removeSuffix("…").trimEnd()
    if (start.isEmpty()) return ""
    fun said(it: JSONObject) = (if (it.string("kind") == "transfer") it.string("caption") else replyExcerpt(it)).trim().startsWith(start)
    fun clear(it: JSONObject) = it.optJSONObject("translation")?.let { t -> t.string("state") == "ready" && !t.optBoolean("uncertain") } == true
    val source = page.firstOrNull { from.isNotEmpty() && it.string("item_id") == from } ?: page.firstOrNull { clear(it) && said(it) }
    if (source != null && clear(source) && said(source)) return shortQuote(translated(source))
    return covered(item?.takeIf(::clear)?.let { splitTranslation(it.getJSONObject("translation").string("text"))?.quote }.orEmpty(), words, quote = true)
}
