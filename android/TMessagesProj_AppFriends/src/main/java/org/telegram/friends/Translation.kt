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
    /** The OpenRouter key, which leaves this phone only in requests to OpenRouter. */
    var secret by mutableStateOf("")
        private set
    private var file: SealedFile? = null
    private val opening = Mutex()
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

    val offered get() = "translate.v1" in FriendsHost.helperCapabilities()

    suspend fun open(context: Context, account: String) = opening.withLock {
        state = null
        secret = ""
        file = null
        if (account.isBlank()) return@withLock
        val own = SealedFile(context, "szchat.translate.1", "TranslateKey", "szchat.translate.1/$account")
        file = own
        secret = withContext(Dispatchers.IO) { runCatching { own.read()?.let { String(it, Charsets.UTF_8) } }.getOrNull() }
            .orEmpty().takeIf(::validSecret).orEmpty()
    }

    suspend fun keep(key: String) = opening.withLock {
        val own = checkNotNull(file)
        withContext(Dispatchers.IO) { if (key.isEmpty()) own.delete() else own.write(key.toByteArray()) }
        secret = key
    }

    suspend fun load() { state = FriendsHost.call("translate_state", JSONObject()) }

    suspend fun set(fields: JSONObject) { state = FriendsHost.call("translate_set", fields) }

    suspend fun chat(id: String, on: Boolean) {
        FriendsHost.call("translate_chat", JSONObject().put("conversation_id", id).put("on", on))
    }

    // Their answers bring work, so these outlive the screen that asks.
    fun visible(chat: String, items: List<String>) =
        ask("translate_visible", JSONObject().put("conversation_id", chat).put("item_ids", JSONArray(items.take(40))))

    fun retry(chat: String, item: String) =
        ask("translate_retry", JSONObject().put("conversation_id", chat).put("item_id", item))

    private fun ask(kind: String, fields: JSONObject) {
        scope.launch {
            try {
                var job = FriendsHost.call(kind, fields).optJSONObject("job")
                while (job != null) job = FriendsHost.call("translate_result", work(job)).optJSONObject("job")
            } catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { /* The original stays. The next message on screen asks again. */ }
        }
    }

    private suspend fun work(job: JSONObject): JSONObject {
        val answer = JSONObject().put("job", job.getLong("job"))
        val key = opening.withLock { secret }
        return try {
            check(job.string("engine") == "openrouter")
            if (key.isEmpty()) answer.put("error", "key")
            else answer.put("content", openRouter(key, job.getJSONObject("body")))
        } catch (cancel: CancellationException) { throw cancel }
        catch (failure: ModelFailure) {
            answer.put("error", when (failure.code) { 401, 403 -> "key"; 402 -> "credit"; 429 -> "busy"; else -> "failed" })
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
    LaunchedEffect(chat, list, on, engine, owner) {
        if (on) owner.repeatOnLifecycle(Lifecycle.State.RESUMED) {
            try {
                snapshotFlow {
                    val keys = list.layoutInfo.visibleItemsInfo.mapTo(HashSet()) { it.key }
                    current.filter { it.string("item_id") in keys }
                        .map { it.string("item_id") to it.string("text").ifEmpty { it.string("caption") } }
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
    if (translate?.optBoolean("on") != true || item.string("direction") != "in" || item.has("translation")) return emptyList()
    val words = item.string(if (item.string("kind") == "transfer") "caption" else "text")
    return if (words.codePointCount(0, words.length) <= 4000) emptyList()
        else listOf(MenuChoice("Too long to translate", R.drawable.msg_translate, null))
}

/** The translation of a message, without the quote above it. */
internal fun translated(item: JSONObject): String {
    val ready = item.optJSONObject("translation")?.takeIf { it.string("state") == "ready" } ?: return ""
    return splitReply(ready.string("text"))?.body ?: ready.string("text")
}
