package org.telegram.friends

import androidx.compose.runtime.*
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Job
import kotlinx.coroutines.TimeoutCancellationException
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

// One active memory-only session per account. No Compose saved state, shared clipboard,
// logs or draft vault. Switching agents destroys transient state even when switching back.
internal class AssistantSession(val account: String) {
    var agents by mutableStateOf(emptyList<Agent>())
        private set
    var active by mutableStateOf<Agent?>(null)
        private set
    var failure by mutableStateOf<String?>(null)
        private set
    var saving by mutableStateOf(false)
        private set
    var secret by mutableStateOf("")
    var once by mutableStateOf(Access())
    var history by mutableStateOf(false)
    var initial by mutableStateOf(emptySet<String>())
    val turns = mutableStateListOf<Turn>()
    val draft = mutableStateOf(Draft())
    var proposal by mutableStateOf<Proposal?>(null)
    var notice by mutableStateOf<String?>(null)
    var generation: Job? = null
    fun clearContext() {
        initial = emptySet()
        once = Access()
        history = false
    }
    fun clear() {
        generation?.cancel()
        generation = null
        turns.clear()
        draft.value = Draft()
        proposal = null
        notice = null
        clearContext()
    }
    fun reset() { secret = ""; clear() }
    fun choose(agent: Agent) {
        if (active != null && active != agent) reset()
        active = agent
        failure = null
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
        agents = result.entries("agents").map(Agent::read)
        choose(agents.find { it.id == active?.id } ?: agents.first())
        return true
    }
}
