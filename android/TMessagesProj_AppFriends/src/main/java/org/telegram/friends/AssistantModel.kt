package org.telegram.friends

import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import org.json.JSONArray
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.net.URL
import java.net.HttpURLConnection

internal const val DEFAULT_MODEL = "openai/gpt-4.1-mini"
/**
 * One message of a conversation. [told] is what the model reads where that is more than the person sees. [pictures] stay
 * in memory only; [gone] is how many there were when the conversation was saved. [blind]: answered while it couldn’t read
 * chats, from nothing but what goes along then.
 */
internal data class Turn(val user: Boolean, val text: String, val told: String = text, val pictures: List<ByteArray> = emptyList(), val gone: Int = 0, val blind: Boolean = false) {
    /** [look]: with its pictures. */
    fun encode(look: Boolean = true) = JSONObject().put("role", if (user) "user" else "assistant").put("content", when {
        pictures.isNotEmpty() && look -> withPictures(told, pictures)
        pictures.size + gone > 0 -> (told + "\n\n" + goneNote(pictures.size + gone)).trim()
        else -> told
    })
    /** A picture counts about as much as the model reads for it. */
    val size get() = told.toByteArray().size + pictures.size * 6000
}

/** The turns for a request, with the pictures of the newest two messages that have some. Without any if the model can’t [look]. */
internal fun List<Turn>.encoded(look: Boolean): List<JSONObject> {
    val looked = filter { it.pictures.isNotEmpty() }.takeLast(2)
    return map { turn -> turn.encode(look && looked.any { it === turn }) }
}

/** The newest of these turns that fit in [bytes], starting with a question. */
internal fun List<Turn>.newest(bytes: Int): List<Turn> {
    var left = bytes
    return takeLastWhile { left -= it.size; left >= 0 }.dropWhile { !it.user }
}

/** How much of the conversation goes along with a request that is already [used] bytes long. */
internal suspend fun room(model: String, used: Int, wanted: Int): Int {
    // A token is three bytes or more. Without knowing the model, stay below what nearly all can take in.
    if (used + wanted <= SMALL) return wanted
    try { Models.load() } catch (cancel: CancellationException) { throw cancel } catch (_: Exception) { }
    val context = Models.list?.firstOrNull { it.id == model }?.context ?: 0
    val most = if (context <= 0) SMALL.toLong() else minOf((context - 12_000L) * 3, LARGE.toLong())
    return (most - used).coerceIn(0, wanted.toLong()).toInt()
}
private const val SMALL = 72_000
private const val LARGE = 400_000

internal const val KEY_REFUSED = "OpenRouter doesn’t accept your key."

internal class ModelFailure(val reason: String, val code: Int = 0, val wait: Long? = null) : Exception()

internal fun completion(response: JSONObject): String {
    val choice = response.getJSONArray("choices").getJSONObject(0)
    if (choice.string("finish_reason") != "stop") throw ModelFailure("Incomplete reply. Try a shorter request.")
    return choice.getJSONObject("message").string("content").also { require(it.isNotBlank()) }
}

internal fun validModel(model: String) = '/' in model && model.split('/').none(String::isEmpty) && model.matches(Regex("[A-Za-z0-9_.:/-]{1,128}"))
internal fun validSecret(key: String) = key.length in 1..512 && key.all { it.code in 33..126 }

// One fixed HTTPS host, no redirects, no app retries or user-supplied headers.
// Keep the bearer credential out of IPC, chat turns, errors and all saved state.
internal suspend fun openRouter(key: String, body: JSONObject): String = completion(openRouterAnswer(key, body))

internal suspend fun openRouterAnswer(key: String, body: JSONObject): JSONObject = withContext(Dispatchers.IO) {
    require(validSecret(key))
    val policy = body.getJSONObject("provider")
    require(policy.string("data_collection") == "deny" && policy.opt("zdr") == true)
    val bytes = body.toString().toByteArray()
    require(BuildConfig.DEBUG || BuildConfig.OPENROUTER.startsWith("https://"))
    val connection = URL(BuildConfig.OPENROUTER).openConnection() as HttpURLConnection
    // Reading waits for the whole answer. Only closing the connection ends it early.
    val stop = launch { try { awaitCancellation() } finally { connection.disconnect() } }
    try {
        connection.requestMethod = "POST"
        connection.instanceFollowRedirects = false
        connection.useCaches = false
        connection.connectTimeout = 15_000
        // Long answers, such as a plan for hundreds of chats, take a while.
        connection.readTimeout = 180_000
        connection.setRequestProperty("Content-Type", "application/json")
        connection.setRequestProperty("Cache-Control", "no-store")
        connection.setRequestProperty("Authorization", "Bearer $key")
        connection.doOutput = true
        connection.setFixedLengthStreamingMode(bytes.size)
        currentCoroutineContext().ensureActive()
        connection.outputStream.use { it.write(bytes) }
        when (connection.responseCode) {
            200 -> Translation.answered(key, true)
            401 -> { Translation.answered(key, false); throw ModelFailure(KEY_REFUSED, 401) }
            403 -> throw ModelFailure("OpenRouter refused this request. Try other words or another model.", 403)
            402 -> throw ModelFailure("OpenRouter needs more credits.", 402)
            429 -> throw ModelFailure("Too many requests. Try again later.", 429, connection.getHeaderField("Retry-After")?.toLongOrNull())
            400, 404 -> throw ModelFailure("This model can’t be used here. Choose another one.")
            else -> throw ModelFailure("OpenRouter is unavailable. Try again later.")
        }
        val response = ByteArrayOutputStream()
        connection.inputStream.use {
            val buffer = ByteArray(8192)
            while (true) {
                currentCoroutineContext().ensureActive()
                val count = it.read(buffer)
                if (count < 0) break
                require(count + response.size() <= 1_048_576)
                response.write(buffer, 0, count)
            }
        }
        JSONObject(response.toString("UTF-8"))
    } catch (broken: java.io.IOException) {
        ensureActive()
        throw broken
    } finally {
        stop.cancel()
        connection.disconnect()
    }
}
