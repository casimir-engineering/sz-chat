package org.telegram.friends

import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import org.json.JSONArray
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.net.URL
import java.net.HttpURLConnection

internal const val DEFAULT_MODEL = "openai/gpt-4.1-mini"
/** One message of a conversation. [told] is what the model reads where that is more than the person sees. */
internal data class Turn(val user: Boolean, val text: String, val told: String = text) {
    fun encode() = JSONObject().put("role", if (user) "user" else "assistant").put("content", told)
    val size get() = told.toByteArray().size
}

/** The newest of these turns that fit in [bytes], starting with a question. */
internal fun List<Turn>.newest(bytes: Int): List<Turn> {
    var left = bytes
    return takeLastWhile { left -= it.size; left >= 0 }.dropWhile { !it.user }
}

/** How much of the conversation goes along with a request that is already [used] bytes long. */
private suspend fun room(model: String, used: Int, wanted: Int): Int {
    // A token is three bytes or more. Without knowing the model, stay below what nearly all can take in.
    if (used + wanted <= SMALL) return wanted
    try { Models.load() } catch (cancel: CancellationException) { throw cancel } catch (_: Exception) { }
    val context = Models.list?.firstOrNull { it.id == model }?.context ?: 0
    val most = if (context <= 0) SMALL.toLong() else minOf((context - 12_000L) * 3, LARGE.toLong())
    return (most - used).coerceIn(0, wanted.toLong()).toInt()
}
private const val SMALL = 72_000
private const val LARGE = 400_000

private fun String.limit(points: Int): String = if (length <= points) this
    else substring(0, offsetByCodePoints(0, minOf(points, codePointCount(0, length))))

internal data class SharedChat(val ref: String, val title: String, val excerpt: String?) {
    fun encode() = JSONObject().put("id", ref).put("title", title).apply { excerpt?.let { put("excerpt", it) } }
}

internal fun sharedChats(directory: Map<String, JSONObject>, base: Folders,
                         durable: Access, once: Access): List<SharedChat> {
    val permanent = durable.scope(base, directory.keys)
    val temporary = once.scope(base, directory.keys)
    val selected = permanent + temporary
    if (selected.size > 2000) throw ModelFailure("Choose a smaller scope. Each request can include up to 2,000 chats.")
    var bytes = 0
    return selected.map { ref ->
        // Field permissions belong to their own scope. A temporary preview for one
        // chat must never enable previews for the permanent title-only scope.
        val title = ref in permanent && durable.titles || ref in temporary && once.titles
        val preview = ref in permanent && durable.excerpts || ref in temporary && once.excerpts
        val row = directory.getValue(ref)
        SharedChat(ref, if (title) row.string("title").limit(256) else "",
            if (preview) row.string("subtitle").limit(2000) else null).also {
            bytes += it.title.toByteArray().size + it.excerpt.orEmpty().toByteArray().size
            if (bytes > 262144) throw ModelFailure("Too much context. Choose fewer chats or turn off previews.")
        }
    }
}

// The Rust helper replaces private chat and folder IDs with temporary references before it
// makes the request. The earlier turns of the same conversation are added to that.
internal data class Question(
    val base: Folders, val prompt: String, val agent: Agent, val once: Access,
    val chats: List<SharedChat>, val history: List<Turn>, val tools: List<Tool>,
) {
    val model get() = agent.model
    val shareFolders get() = agent.grant.shareFolders || once.shareFolders
    /** The prompt with what was attached to it, for the questions that follow. */
    fun told(attached: Set<String>): String {
        val rows = chats.filter { it.ref in attached && (it.title.isNotEmpty() || it.excerpt != null) }
        return if (rows.isEmpty()) prompt else prompt + "\n\nChats attached to this message:\n" + JSONArray(rows.map { row ->
            JSONObject().put("title", row.title).apply { row.excerpt?.let { put("excerpt", it) } }
        })
    }
    // Reject accidental pastes before even constructing the local IPC frame.
    fun containsCredential(key: String): Boolean {
        fun secret(value: String) = "sk-or-v1-" in value || (key.length >= 8 && key in value)
        return secret(prompt) || secret(model) || history.any { secret(it.told) } ||
            chats.any { secret(it.title) || secret(it.excerpt.orEmpty()) } ||
            shareFolders && base.items.any { secret(it.name) }
    }

    fun fields(): JSONObject = agent.identify().put("once", once.encode()).put("prompt", prompt).put("model", model)
        .put("revision", base.revision).put("share_folders", shareFolders)
        .put("chats", JSONArray(chats.map(SharedChat::encode)))
        .put("history", JSONArray())
        .put("controls", JSONArray(tools.map(Tool::descriptor)))
}

internal data class Proposal(val base: Folders, val agent: Agent, val ticket: String, val reply: String, val actions: List<JSONObject>,
                             val controls: List<Control>, val review: List<String>) {
    fun approval() = agent.identify(base.request(actions, agent = true)).put("ticket", ticket)
    val destination get() = controls.singleOrNull { it.tool.opens }

    companion object {
        fun read(question: Question, ticket: String, result: JSONObject, directory: Map<String, JSONObject>): Proposal {
            require(ticket.isNotBlank() && ticket == result.getString("ticket"))
            val titles = question.chats.associate { it.ref to directory.getValue(it.ref).string("title").ifBlank { "Untitled chat" } }
            val actions = result.entries("actions")
            val controls = result.entries("controls").map { Control.parse(it, question.tools, titles.keys) }
            require(controls.count { it.tool.opens } <= 1)
            val lines = actions.map { action ->
                val op = action.getString("op")
                if (op == "setting") return@map action.getString("label")
                val folder = if (op == "create") action.getString("name") else {
                    require(question.shareFolders)
                    requireNotNull(question.base.named(action.getString("folder_id"))).name
                }
                fun targets() = action.strings("chat_ids").joinToString(", ") { "“${titles.getValue(it)}”" }
                when (op) {
                    "create" -> "Create folder “$folder”" + targets().let { if (it.isBlank()) "" else "\nAdd $it" }
                    "add" -> "Add ${targets()} to “$folder”"
                    "remove" -> "Remove ${targets()} from “$folder”"
                    "rename" -> "Rename “$folder” to “${action.getString("name")}”"
                    "delete" -> "Delete folder “$folder”. Keep its chats."
                    else -> error("Unsupported folder action")
                }
            } + controls.map { it.review(titles) }
            return Proposal(question.base, question.agent, ticket, result.string("reply"), actions, controls, lines)
        }
    }
}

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
    try {
        connection.requestMethod = "POST"
        connection.instanceFollowRedirects = false
        connection.useCaches = false
        connection.connectTimeout = 15_000
        connection.readTimeout = 60_000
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
            400, 404 -> throw ModelFailure("Choose a model with private routing and structured replies.")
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
    } finally {
        connection.disconnect()
    }
}

internal suspend fun askAssistant(
    account: String, question: Question, directory: Map<String, JSONObject>,
    complete: suspend (JSONObject) -> String,
): Proposal {
    // While the library starts again there is no account for a moment.
    suspend fun checkAccount() = check(account.isNotBlank() && account == withTimeoutOrNull(15_000) {
        FriendsHost.list.map { it?.optJSONObject("footer")?.string("friends_id").orEmpty() }.first { it.isNotBlank() }
    })
    checkAccount()
    val prepared = try { FriendsHost.call("assistant_prepare", question.fields()) }
    catch (_: app.shenzhen.friends.plugin.FriendsException) {
        throw ModelFailure("Check your access and model. Try fewer chats or turn off previews.")
    }
    val ticket = prepared.getString("ticket")
    require(ticket.isNotBlank())
    checkAccount()
    val body = prepared.getJSONObject("body")
    val messages = body.getJSONArray("messages")
    val earlier = question.history.newest(room(question.model, body.toString().toByteArray().size, question.history.sumOf(Turn::size)))
    // After the instructions, before the new question.
    body.put("messages", JSONArray().put(messages.get(0)).apply {
        earlier.forEach { put(it.encode()) }
        for (index in 1 until messages.length()) put(messages.get(index))
    })
    val content = complete(body)
    checkAccount()
    val result = FriendsHost.call("assistant_plan", question.fields().put("ticket", ticket).put("content", content))
    checkAccount()
    return Proposal.read(question, ticket, result, directory)
}
