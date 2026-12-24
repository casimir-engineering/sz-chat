package org.telegram.friends

import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.net.URL
import java.net.HttpURLConnection

internal const val DEFAULT_MODEL = "openai/gpt-4.1-mini"
internal data class Turn(val user: Boolean, val text: String) {
    fun encode() = JSONObject().put("role", if (user) "user" else "assistant").put("content", text)
}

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

// Immutable values displayed in the native consent dialog. The Rust helper replaces private
// chat and folder IDs with temporary references before constructing the only outbound body.
internal data class Question(
    val base: Folders, val prompt: String, val agent: Agent, val once: Access,
    val chats: List<SharedChat>, val history: List<Turn>, val tools: List<Tool>,
) {
    val model get() = agent.model
    val shareFolders get() = agent.grant.shareFolders || once.shareFolders
    // Reject accidental pastes before even constructing the local IPC frame.
    fun containsCredential(key: String): Boolean {
        fun secret(value: String) = "sk-or-v1-" in value || (key.length >= 8 && key in value)
        return secret(prompt) || secret(model) || history.any { secret(it.text) } ||
            chats.any { secret(it.title) || secret(it.excerpt.orEmpty()) } ||
            shareFolders && base.items.any { secret(it.name) }
    }

    fun fields(): JSONObject = agent.identify().put("once", once.encode()).put("prompt", prompt).put("model", model)
        .put("revision", base.revision).put("share_folders", shareFolders)
        .put("chats", JSONArray(chats.map(SharedChat::encode)))
        .put("history", JSONArray(history.map(Turn::encode)))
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
internal suspend fun openRouter(key: String, body: JSONObject): String = withContext(Dispatchers.IO) {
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
            200 -> Unit
            401, 403 -> throw ModelFailure("Check your OpenRouter key and model access.", 401)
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
        completion(JSONObject(response.toString("UTF-8")))
    } finally {
        connection.disconnect()
    }
}

internal suspend fun askAssistant(
    account: String, question: Question, directory: Map<String, JSONObject>,
    complete: suspend (JSONObject) -> String,
): Proposal {
    fun checkAccount() = check(account.isNotBlank() &&
        account == FriendsHost.list.value?.optJSONObject("footer")?.string("friends_id"))
    checkAccount()
    val prepared = try { FriendsHost.call("assistant_prepare", question.fields()) }
    catch (_: app.shenzhen.friends.plugin.FriendsException) {
        throw ModelFailure("Check your access and model. Try fewer chats or turn off previews.")
    }
    val ticket = prepared.getString("ticket")
    require(ticket.isNotBlank())
    checkAccount()
    val content = complete(prepared.getJSONObject("body"))
    checkAccount()
    val result = FriendsHost.call("assistant_plan", question.fields().put("ticket", ticket).put("content", content))
    checkAccount()
    return Proposal.read(question, ticket, result, directory)
}
