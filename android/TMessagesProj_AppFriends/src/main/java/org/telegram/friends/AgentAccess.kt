package org.telegram.friends

import androidx.compose.runtime.*
import app.shenzhen.friends.plugin.FriendsHost
import android.content.Context
import androidx.core.content.edit
import kotlinx.coroutines.*
import org.json.JSONArray
import org.json.JSONObject

internal data class Access(
    val all: Boolean = false, val chats: Set<String> = emptySet(), val folders: Set<String> = emptySet(),
    val titles: Boolean = false, val excerpts: Boolean = false, val shareFolders: Boolean = false,
) {
    val coversChats get() = all || chats.isNotEmpty() || folders.isNotEmpty()
    val granted get() = coversChats && (titles || excerpts)
    /** The chats of [available] that this covers. Never blocked people: they are in no list of the app where the person could see that. */
    fun scope(base: Folders, available: Map<String, JSONObject>): Set<String> {
        val inside = if (all) emptySet() else base.items.filter { it.id in folders }.flatMapTo(hashSetOf()) { it.chats }
        return available.filter { (chat, row) -> !isBlocked(row) && (all || chat in chats || chat in inside) }.keys
    }
    /** What is left of this one-time access next to [lasting]. */
    fun beyond(lasting: Access) = if (lasting.all || !lasting.coversChats) Access()
        else copy(chats = chats - lasting.chats, folders = folders - lasting.folders)
    fun encode() = JSONObject().put("all", all).put("chat_ids", JSONArray(chats))
        .put("folder_ids", JSONArray(folders)).put("titles", titles)
        .put("excerpts", excerpts).put("share_folders", shareFolders)
    fun summary(): String = listOfNotNull(
        "all chats".takeIf { all },
        (if (chats.size == 1) "1 chat" else "${chats.size} chats").takeIf { !all && chats.isNotEmpty() },
        (if (folders.size == 1) "the chats in 1 folder" else "the chats in ${folders.size} folders").takeIf { !all && folders.isNotEmpty() },
    ).joinToString(" and ").ifEmpty { "none of your chats" }
    companion object {
        fun read(data: JSONObject) = Access(data.getBoolean("all"), data.strings("chat_ids").toSet(),
            data.strings("folder_ids").toSet(), data.getBoolean("titles"), data.getBoolean("excerpts"),
            data.getBoolean("share_folders"))
    }
}

/**
 * What an agent may read until that is changed, as it was when it answered. [all]: every chat, those with a tab only with
 * [tabs]. [folders]: those chosen, by ID. [chats]: each one that is open, but only those with a tab next to [all].
 */
internal class Lasting(val all: Boolean = false, val tabs: Boolean = false, val folders: Set<String> = emptySet(), val chats: Set<String> = emptySet()) {
    val nothing get() = !all && chats.isEmpty()
    fun covers(chat: String) = chat in chats || all && (tabs || !isAppRef(chat))
    fun encode() = JSONObject().put("all", all).put("tabs", tabs).put("folders", JSONArray(folders)).put("chats", JSONArray(chats))
    companion object {
        fun read(data: JSONObject) = Lasting(data.optBoolean("all"), data.optBoolean("tabs"), data.strings("folders").toSet(), data.strings("chats").toSet())
    }
}

internal data class Agent(val id: String, val name: String, val model: String, val version: Long, val grant: Access) {
    fun identify(request: JSONObject = JSONObject()) = request.put("agent_id", id).put("agent_version", version)
    companion object {
        fun read(data: JSONObject) = Agent(data.getString("id"), data.getString("name"), data.getString("model"),
            data.getLong("version"), Access.read(data.getJSONObject("grant")))
    }
}

/** What an agent can read, for the person. */
internal fun reading(context: Context, account: String, agent: Agent): String {
    val rights = Allowed(context, account, agent.id)
    return if (Ability.READ in rights.off) "Can’t read your chats" else rights.reading(agent)
}

/** The same while reading is on, whether it is now or not. */
internal fun Allowed.reading(agent: Agent): String {
    val rights = this
    val grant = counted(rights.whole(agent.grant))
    val chats = rights.summary(grant)
    return when {
        !grant.granted -> "Can’t read your chats"
        rights.reads -> "Can read: $chats, until you turn it off"
        grant.titles -> "Can see the names of: $chats"
        else -> "Can’t read your chats"
    }
}

internal fun isBlocked(row: JSONObject) = row.optBoolean("blocked")

/** Stands in a group for someone the person blocked. No agent gets their name. */
internal const val MEMBER = "Member"

/**
 * Whether the person blocked this member of a [group], by ID, as a name can change. Whoever has no chat in [chats] is
 * looked up, once for all of [asked], and counts as blocked if that fails.
 */
internal suspend fun blockedIn(group: String, member: String, chats: Map<String, JSONObject>, asked: MutableMap<String, Boolean>): Boolean {
    if (member.isEmpty() || member == "you") return false
    chats[member]?.let { return isBlocked(it) }
    return asked.getOrPut("$group/$member") {
        try { isBlocked(assistantCall("person", JSONObject().put("conversation_id", group).put("member_id", member))) }
        catch (cancel: CancellationException) { throw cancel }
        catch (_: Exception) { true }
    }
}

/** Every chat the Assistant can act on, also those of linked apps. Feedback channels stay outside it, and so do apps in [shut]. */
internal fun assistantChats(directory: Map<String, JSONObject>, shut: Set<String>) = directory.filterValues {
    val id = it.string("conversation_id")
    !isChannelRef(id) && !shut(id, shut) && if (it.string("kind") == "group") it.string("group_state") in setOf("active", "invited") else id != "you" && it.string("kind") != "you"
}

/** What agents from outside can get at. */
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

    class Saved(val turns: List<Turn>, val draft: String, val refs: JSONObject?)
    /** Only the name is kept, and why a file couldn't be read: attaching that one again wouldn't help. */
    private fun filed(file: Attachment): Any = (file.inside as? Inside.Closed)?.let { JSONObject().put("name", file.name).put("why", it.why) } ?: file.name
    private fun filed(turn: JSONObject) = turn.optJSONArray("files")?.let { all -> (0 until all.length()).map { all.get(it) } }.orEmpty().map {
        if (it is JSONObject) Attachment(it.getString("name"), Inside.Closed(it.getString("why"))) else Attachment(it.toString(), Inside.Gone)
    }
    suspend fun read(context: Context, account: String, agent: String): Saved? = scope.async {
        val data = file(context, account, agent).read()?.let { JSONObject(String(it, Charsets.UTF_8)) } ?: return@async null
        Saved(data.entries("turns").map { Turn(it.getBoolean("user"), it.getString("text"), it.optString("told", it.getString("text")), gone = it.optInt("pictures"), blind = it.optBoolean("blind"), stays = it.optBoolean("stays"), files = filed(it)) },
            data.string("draft"), data.optJSONObject("refs"))
    }.await()

    /** Which of [agents] has the conversation that was saved last. */
    suspend fun newest(context: Context, account: String, agents: List<String>): String? = scope.async {
        agents.map { it to file(context, account, it).path.lastModified() }.filter { it.second > 0 }.maxByOrNull { it.second }?.first
    }.await()

    fun write(context: Context, account: String, agent: String, turns: List<Turn>, draft: String, refs: JSONObject? = null) = scope.launch {
        runCatching {
            val file = file(context, account, agent)
            if (turns.isEmpty() && draft.isEmpty()) return@launch file.delete()
            var left = LIMIT
            val rows = turns.takeLastWhile { left -= it.size + it.text.length; left >= 0 }.map { turn ->
                JSONObject().put("user", turn.user).put("text", turn.text).apply { if (turn.told != turn.text) put("told", turn.told); if (turn.pictures.size + turn.gone > 0) put("pictures", turn.pictures.size + turn.gone); if (turn.blind) put("blind", true); if (turn.stays) put("stays", true); if (turn.files.isNotEmpty()) put("files", JSONArray(turn.files.map(::filed))) }
            }
            file.write(JSONObject().put("turns", JSONArray(rows)).put("draft", draft).putOpt("refs", refs).toString().toByteArray())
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
    /** What can be read for the next message only, and then for the one that is worked on. */
    var once by mutableStateOf(Access())
    var using by mutableStateOf(Access())
    /** [using] is all chats but those of linked apps. */
    var apart by mutableStateOf(false)
    var initial by mutableStateOf(emptySet<String>())
    /** Opened to write something: the keyboard comes up by itself, once. */
    var typing = false
    val turns = mutableStateListOf<Turn>()
    val draft = mutableStateOf(Draft())
    /** What is in the files of [draft]. Its pictures aren't in here. */
    val inside = mutableStateMapOf<java.io.File, Attachment>()
    /** Lets go of [files], which aren't in [draft] any more. */
    fun forget(files: List<java.io.File>) { files.forEach(inside::remove); discard(files) }
    /** What was done in this conversation, and what the person is asked now. */
    val lines = mutableStateListOf<DoneLine>()
    var pause by mutableStateOf<Pause<*>?>(null)
    var refs = Refs()
        private set
    /** The names behind friend requests that were listed. */
    val requests = mutableMapOf<String, String>()
    /** Older chats of linked apps, which the list leaves out. */
    var older by mutableStateOf(emptyMap<String, JSONObject>())
    var olderAt: Long? = null
    /** Every chat the Assistant can act on. */
    fun chats(listed: Map<String, JSONObject>) = (if (older.isEmpty()) listed else listed + older.filterKeys { it !in listed })
        .let { all -> if (all.keys.none { shut(it) }) all else all.filterKeys { !shut(it) } }
    /** How often chats went that the Assistant already knew something of, see [leaveShut]. */
    var left = 0
    /** What the app has open. The screens keep it up to date. */
    var app: AgentApp? = null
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
        forget(draft.value.files)
        inside.clear()
        draft.value = Draft()
        lines.clear()
        pause = null
        refs = Refs()
        requests.clear()
        notice = null
        clearContext()
        using = Access()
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
        if (ready && context != null) Conversations.write(context, account, agent, turns.toList(), draft.value.body, refs.save())
    }
    /** The one the person picked or wrote to last. Version 94 also kept the first one under "last" when nobody had picked any. */
    private val used get() = context?.getSharedPreferences("assistant", Context.MODE_PRIVATE)
    private val usedKey = noticeTag(account, "used")
    fun use(agent: Agent) { used?.edit { putString(usedKey, agent.id) } }
    /** The one to begin with. */
    private suspend fun usual(): Agent {
        fun named(id: String?) = agents.find { it.id == id }
        return named(used?.getString(usedKey, null)) ?: named(context?.let { Conversations.newest(it, account, agents.map(Agent::id)) }) ?: agents.first()
    }
    fun choose(agent: Agent) {
        val same = active?.id == agent.id
        if (active != null && !same) {
            // What the person let it read for the next message counts for the one they ask instead.
            val given = once
            keep()
            leave()
            once = given
        }
        active = agent
        failure = null
        Models.assistant = agent.model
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
                saved.getOrNull()?.let { before ->
                    turns.addAll(0, before.turns)
                    refs.load(before.refs)
                    if (draft.value.empty && before.draft.isNotEmpty()) draft.value = Draft(before.draft)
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
        choose(agents.find { it.id == active?.id } ?: usual())
        return true
    }
    /** [off]: what it can't do from now on, or null to leave that as it is. */
    suspend fun save(before: Agent?, name: String, model: String, grant: Access, off: Set<Ability>? = null): Boolean {
        val fields = (before?.identify() ?: JSONObject()).put("name", name.trim())
            .put("model", model).put("grant", grant.encode())
        val result = request("assistant_agent_save", fields) ?: return false
        val next = Agent.read(result.getJSONObject("agent"))
        if (off != null && context != null) Allowed(context, account, next.id).off = off
        agents = if (before == null) agents + next else agents.map { if (it.id == next.id) next else it }
        use(next)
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
        choose(agents.find { it.id == active?.id } ?: usual())
        return true
    }
}

private const val CLOSED = "Your conversation can’t be opened right now. Close SZ Chat and open it again."
