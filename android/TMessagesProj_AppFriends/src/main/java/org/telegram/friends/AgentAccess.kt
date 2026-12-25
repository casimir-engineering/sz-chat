package org.telegram.friends

import androidx.compose.runtime.*
import app.shenzhen.friends.plugin.FriendsHost
import android.content.Context
import kotlinx.coroutines.*
import org.json.JSONArray
import org.json.JSONObject

internal data class Access(
    val all: Boolean = false, val chats: Set<String> = emptySet(), val folders: Set<String> = emptySet(),
    val titles: Boolean = false, val excerpts: Boolean = false, val shareFolders: Boolean = false,
) {
    val coversChats get() = all || chats.isNotEmpty() || folders.isNotEmpty()
    val granted get() = coversChats || shareFolders
    fun scope(base: Folders, available: Set<String>): Set<String> {
        if (all) return available
        val picked = chats.toMutableSet()
        base.items.filter { it.id in folders }.forEach { picked += it.chats }
        return picked.intersect(available)
    }
    fun encode() = JSONObject().put("all", all).put("chat_ids", JSONArray(chats))
        .put("folder_ids", JSONArray(folders)).put("titles", titles)
        .put("excerpts", excerpts).put("share_folders", shareFolders)
    fun summary(): String = listOfNotNull(
        "All chats".takeIf { all },
        (if (chats.size == 1) "1 chat" else "${chats.size} chats").takeIf { !all && chats.isNotEmpty() },
        (if (folders.size == 1) "1 folder" else "${folders.size} folders").takeIf { !all && folders.isNotEmpty() },
        "titles".takeIf { titles && coversChats }, "previews".takeIf { excerpts && coversChats },
        "references only".takeIf { coversChats && !titles && !excerpts }, "folder names".takeIf { shareFolders }
    ).joinToString(" · ").ifEmpty { "No access" }
    companion object {
        fun read(data: JSONObject) = Access(data.getBoolean("all"), data.strings("chat_ids").toSet(),
            data.strings("folder_ids").toSet(), data.getBoolean("titles"), data.getBoolean("excerpts"),
            data.getBoolean("share_folders"))
    }
}

internal data class Agent(val id: String, val name: String, val model: String, val version: Long, val grant: Access) {
    fun identify(request: JSONObject = JSONObject()) = request.put("agent_id", id).put("agent_version", version)
    companion object {
        fun read(data: JSONObject) = Agent(data.getString("id"), data.getString("name"), data.getString("model"),
            data.getLong("version"), Access.read(data.getJSONObject("grant")))
    }
}

// Linked apps and channels stay outside Assistant.
internal fun accessibleChats(directory: Map<String, JSONObject>) = directory.filterValues {
    if (isLinkedRef(it.string("conversation_id"))) false
    else if (it.string("kind") == "group") it.string("group_state") == "active" else callablePeer(it)
}

/** An agent's conversation, sealed on this phone and outside backups. One at a time, in the order they were asked for. */
private object Conversations {
    @OptIn(ExperimentalCoroutinesApi::class)
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO.limitedParallelism(1))
    private const val LIMIT = 1_000_000
    private fun file(context: Context, account: String, agent: String) =
        SealedFile(context, "szchat.assistant.1", "AssistantChat", "szchat.assistant.1/$account/$agent")

    suspend fun read(context: Context, account: String, agent: String): Pair<List<Turn>, String>? = scope.async {
        val data = file(context, account, agent).read()?.let { JSONObject(String(it, Charsets.UTF_8)) } ?: return@async null
        data.entries("turns").map { Turn(it.getBoolean("user"), it.getString("text"), it.optString("told", it.getString("text"))) } to data.string("draft")
    }.await()

    fun write(context: Context, account: String, agent: String, turns: List<Turn>, draft: String) = scope.launch {
        runCatching {
            val file = file(context, account, agent)
            if (turns.isEmpty() && draft.isEmpty()) return@launch file.delete()
            var left = LIMIT
            val rows = turns.takeLastWhile { left -= it.size + it.text.length; left >= 0 }.map { turn ->
                JSONObject().put("user", turn.user).put("text", turn.text).apply { if (turn.told != turn.text) put("told", turn.told) }
            }
            file.write(JSONObject().put("turns", JSONArray(rows)).put("draft", draft).toString().toByteArray())
        }
    }
}

// One active session per account. Its conversation is saved sealed for each agent. No Compose
// saved state, shared clipboard or logs. What is attached or proposed ends with the agent or the app.
internal class AssistantSession(val account: String, private val context: Context? = null) {
    /** An answer goes on arriving while the person looks at something else in the app. */
    val scope by lazy { MainScope() }
    var thinking by mutableStateOf(false)
    /** The saved conversation is here. */
    var ready by mutableStateOf(false)
        private set
    private var opening: Job? = null
    var agents by mutableStateOf(emptyList<Agent>())
        private set
    var active by mutableStateOf<Agent?>(null)
        private set
    var failure by mutableStateOf<String?>(null)
        private set
    var saving by mutableStateOf(false)
        private set
    var once by mutableStateOf(Access())
    var initial by mutableStateOf(emptySet<String>())
    val turns = mutableStateListOf<Turn>()
    val draft = mutableStateOf(Draft())
    var proposal by mutableStateOf<Proposal?>(null)
    var notice by mutableStateOf<String?>(null)
    var generation: Job? = null
    fun clearContext() {
        initial = emptySet()
        once = Access()
    }
    private fun leave() {
        generation?.cancel()
        generation = null
        thinking = false
        turns.clear()
        draft.value = Draft()
        proposal = null
        notice = null
        clearContext()
    }
    /** Empties the conversation for good. */
    fun clear() {
        leave()
        ready = true
        keep()
    }
    fun close() {
        keep()
        leave()
        scope.cancel()
    }
    /** Saves the conversation as it is now. Not before the saved one is here, which this would replace. */
    fun keep() {
        val agent = active?.id ?: return
        if (ready && context != null) Conversations.write(context, account, agent, turns.toList(), draft.value.body)
    }
    fun choose(agent: Agent) {
        val same = active?.id == agent.id
        if (active != null && !same) { keep(); leave() }
        // A plan was made with the access of that moment.
        if (same && active != agent) proposal = null
        active = agent
        failure = null
        if (!same) open(agent)
    }
    private fun open(agent: Agent) {
        ready = context == null
        opening?.cancel()
        if (context != null) opening = scope.launch {
            for (pause in listOf(0L, 300, 1500, 5000)) {
                delay(pause)
                val saved = runCatching { Conversations.read(context, account, agent.id) }
                ensureActive()
                if (saved.isFailure) continue
                saved.getOrNull()?.let { (before, words) ->
                    turns.addAll(0, before)
                    if (draft.value.empty && words.isNotEmpty()) draft.value = Draft(words)
                }
                if (notice == CLOSED) notice = null
                ready = true
                return@launch
            }
            notice = CLOSED
        }
    }
    /** Adds to what the model reads of its last answer what became of it. */
    fun result(words: String) {
        val last = turns.lastOrNull()?.takeIf { !it.user } ?: return
        turns[turns.lastIndex] = last.copy(told = last.told + "\n\n" + words)
        keep()
    }
    private suspend fun request(op: String, params: JSONObject): JSONObject? {
        if (saving) return null
        saving = true
        failure = null
        fun sameAccount() = account.isNotBlank() &&
            FriendsHost.list.value?.optJSONObject("footer")?.string("friends_id") == account
        try {
            check(sameAccount())
            return FriendsHost.call(op, params).also { check(sameAccount()) }
        } catch (_: TimeoutCancellationException) {
            failure = "Couldn’t confirm changes. Reload agents."
        } catch (cancel: CancellationException) { throw cancel }
        catch (_: Exception) { failure = "Couldn’t update agents. Check the name and access, then retry." }
        finally { saving = false }
        return null
    }
    suspend fun load(): Boolean {
        val result = request("assistant_agents", JSONObject()) ?: return false
        agents = result.entries("agents").map(Agent::read)
        choose(agents.find { it.id == active?.id } ?: agents.first())
        return true
    }
    suspend fun save(before: Agent?, name: String, model: String, grant: Access): Boolean {
        val fields = (before?.identify() ?: JSONObject()).put("name", name.trim())
            .put("model", model).put("grant", grant.encode())
        val result = request("assistant_agent_save", fields) ?: return false
        val next = Agent.read(result.getJSONObject("agent"))
        agents = if (before == null) agents + next else agents.map { if (it.id == next.id) next else it }
        choose(next)
        return true
    }
    suspend fun delete(agent: Agent): Boolean {
        val result = request("assistant_agent_delete", agent.identify()) ?: return false
        if (context != null) {
            if (active?.id == agent.id) { leave(); ready = false }
            Conversations.write(context, account, agent.id, emptyList(), "")
        }
        agents = result.entries("agents").map(Agent::read)
        choose(agents.find { it.id == active?.id } ?: agents.first())
        return true
    }
}

private const val CLOSED = "Your conversation can’t be opened right now. Close SZ Chat and open it again."
