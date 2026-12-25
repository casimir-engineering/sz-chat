package org.telegram.friends

import android.content.Context
import androidx.compose.runtime.*
import androidx.core.content.edit
import app.shenzhen.friends.plugin.FriendsException
import kotlinx.coroutines.*
import org.json.JSONArray
import org.json.JSONObject

/** One line of what was done, in the conversation. [back] takes it back. */
internal class DoneLine(val text: String, val after: Int, val tool: String, val picture: String?, private val back: (suspend () -> Unit)?) {
    enum class State { DONE, UNDOING, UNDONE, FAILED }
    var state by mutableStateOf(State.DONE)
        private set
    val undoable get() = back != null && (state == State.DONE || state == State.FAILED)

    suspend fun undo() {
        val act = back ?: return
        if (!undoable) return
        state = State.UNDOING
        state = try { act(); State.UNDONE }
            catch (cancel: CancellationException) { if (cancel !is TimeoutCancellationException) { state = State.FAILED; throw cancel }; State.FAILED }
            catch (_: Exception) { State.FAILED }
    }
}

/** Something the person decides before the task goes on. */
internal sealed class Pause<T> {
    val answer = CompletableDeferred<T>()

    /** [title] and [detail] say exactly what will happen. [always]: what "Always allow this" would allow, if it can be offered. [again]: it was allowed, but this task read what others wrote. */
    class Card(val title: String, val detail: String, val action: String, val always: String = "", val again: Boolean = false,
               /** Folders and the chats that come into them. */
               val rows: List<PlanRow> = emptyList(),
               /** It is about the words of a search. "Always" then means all of them, whatever they are for. */
               val search: Boolean = false,
               /** It was allowed, but the person didn't name exactly one chat. */
               val unsure: Boolean = false) : Pause<Card.Reply>() {
        enum class Reply { NO, ONCE, ALWAYS }
    }

    /** [chat]: the one it is about, or null for the names and messages of all. */
    class Reading(val chat: String?, val title: String,
                  /** "All chats" would also mean those of linked apps. */
                  val linked: Boolean = false,
                  /** Someone the person blocked: neither "All chats" nor a lasting access includes them. */
                  val blocked: Boolean = false) : Pause<Reading.Reply>() {
        enum class Reach { NO, CHAT, ALL }
        /** [lasting]: until the person turns it off. Otherwise until this task is done. */
        class Reply(val reach: Reach, val lasting: Boolean = false)
    }

    /** An access from before linked apps were part of it. [folders]: it is for folders, not for all chats. */
    class Linked(val folders: Boolean) : Pause<Boolean>()

    /** A question the model has. Null: no answer. */
    class Asking(val question: String, val choices: List<String>) : Pause<Asking.Reply?>() {
        /** [choice]: the place of a tapped one. */
        class Reply(val text: String, val choice: Int? = null)
    }
}

/** What an action changed. [told]: for the model. [line] and [picture], a JPEG in Base64: for the person. */
internal class Outcome(val told: JSONObject, val line: String? = null, val undo: (suspend () -> Unit)? = null, val open: (() -> Unit)? = null, val picture: String? = null)

/** An action that has been looked at and is ready to be done. The card shows [title] and [detail]. */
internal class Prepared(val title: String, val detail: String = "", val button: String = "Do it",
                        /** The names and texts that must all stand in the person's own words for it to count as asked for. */
                        val named: List<String> = emptyList(), val always: Boolean = true,
                        /** The chats where others see it. Even what is always allowed is asked for unless the person named them. */
                        val to: List<String> = emptyList(),
                        /** Can be undone, but lets others in meanwhile. Asked for once the task read what others wrote. */
                        val opens: Boolean = false,
                        /** Asked for each time, although it can be undone. */
                        val must: Boolean = false, val rows: List<PlanRow> = emptyList(), val run: suspend () -> Outcome)

/** The tools whose card the person doesn't want to see again, for each agent. */
internal class Allowed(context: Context, private val account: String, private val agent: String) {
    private val prefs = context.getSharedPreferences("assistant_allowed", Context.MODE_PRIVATE)
    /** The agent's access was given for names and whole conversations. Before version 55 it was less. */
    var reads: Boolean
        get() = prefs.getBoolean("$key.reads", false)
        set(value) = prefs.edit { putBoolean("$key.reads", value) }
    var linked: LinkedReach
        get() = prefs.getString("$key.linked", null)?.let(LinkedReach::valueOf) ?: LinkedReach.UNASKED
        set(value) = prefs.edit { putString("$key.linked", value.name) }
    /** Chats of linked apps that were chosen one by one. */
    var linkedChats: Set<String>
        get() = prefs.getStringSet("$key.linked_chats", emptySet()).orEmpty().toSet()
        set(value) = prefs.edit { putStringSet("$key.linked_chats", value) }
    private val key get() = noticeTag(account, agent)
    /** What the person turned off. Kept as what is off, so that every agent from before can do all it could. */
    var off: Set<Ability>
        get() = prefs.getStringSet("$key.off", emptySet()).orEmpty().let { kept -> Ability.entries.filterTo(mutableSetOf()) { it.key in kept } }
        set(value) = prefs.edit { putStringSet("$key.off", value.mapTo(mutableSetOf()) { it.key }) }
    fun all(): Set<String> = prefs.getStringSet(key, emptySet()).orEmpty().toSet()
    operator fun contains(tool: String) = tool in all()
    fun add(tool: String) = prefs.edit { putStringSet(key, all() + tool) }
    fun clear() = prefs.edit { remove(key) }
}

/** Searching the web, also for a picture: the tool of that name, and what "Always search without asking" is kept as. */
internal const val SEARCH = "web_search"

/** What was allowed for good, for the person. */
internal fun Allowed.words(box: ToolBox) = all().mapNotNull { if (it == SEARCH) "search the web" else box.named(it)?.always?.ifEmpty { null } }

/** Short names for chats and messages. The model never sees a real one. */
internal class Refs {
    private val chats = LinkedHashMap<String, String>()
    private val messages = LinkedHashMap<String, Pair<String, String>>()
    fun chat(id: String) = chats.entries.firstOrNull { it.value == id }?.key ?: "c${chats.size + 1}".also { chats[it] = id }
    fun message(chat: String, item: String) = messages.entries.firstOrNull { it.value.second == item && it.value.first == chat }?.key
        ?: "m${messages.size + 1}".also { messages[it] = chat to item }
    fun chatOf(ref: String) = chats[ref.trim().trim('[', ']')] ?: throw ToolFailure("There is no chat $ref. Use find_chats.")
    fun messageOf(ref: String) = messages[ref.trim().trim('[', ']')] ?: throw ToolFailure("There is no message $ref. Use read_chat.")
    /** Puts names in place of references, for the person's eyes only. */
    fun shown(text: String, title: (String) -> String) = Regex("\\[(c[0-9]+)]|\\b(c[0-9]+)\\b(?=[^A-Za-z0-9]|$)").replace(text) { match ->
        chats[match.groupValues[1].ifEmpty { match.groupValues[2] }]?.let(title)?.legible() ?: match.value
    }
    /** Private text went into the conversation these belong to. */
    var private = false
    fun save(): JSONObject = JSONObject().put("chats", JSONObject(chats as Map<*, *>)).put("private", private)
    fun load(data: JSONObject?) {
        // In the order they were given out, so that a new one never takes an old number.
        data?.optJSONObject("chats")?.let { all -> all.keys().asSequence().sortedBy { it.drop(1).toInt() }.forEach { chats[it] = all.getString(it) } }
        private = data?.optBoolean("private") == true
    }
}

/** Whether [words] asks for exactly this, in the person's own words and without a "not" anywhere. */
internal fun askedFor(words: String, tool: ToolSpec, named: List<String>): Boolean {
    fun flat(text: String) = plain(text).replace(Regex("[\\s\"“”„«»‘’']+"), " ").trim()
    val said = flat(words)
    val parts = said.split(Regex("[^\\p{L}\\p{N}]+")).toSet()
    val not = setOf("not", "don", "dont", "never", "without", "nicht", "nie", "kein", "keine", "ohne", "ne", "pas", "jamais", "sans")
    if (parts.any { it in not } || listOf("别", "不", "勿").any { it in said }) return false
    if (tool.words.isEmpty() || tool.words.none { word -> flat(word).let { if (it.all { c -> c.code < 0x2E80 }) it in parts else it in said } }) return false
    return named.isNotEmpty() && named.all { standsIn(said, flat(it)) }
}

/** Whether an answer says that something can't be done, in the languages people use most here. */
internal fun gaveUp(text: String) = Regex("can[’']?t\\b|\\bcannot\\b|\\bunable\\b|\\bnot able\\b|\\bno (?:\\w+[- ]){0,3}(?:tools?|controls?|functions?|options?|way)\\b|n[’']t (?:have|support|allow|include)\\b|" +
    "\\bnot (?:possible|available|supported)\\b|kann (?:\\w+ ){0,4}nicht|nicht möglich|keine Möglichkeit|peux pas|impossible|pas possible|no puedo|не могу|无法|不能|没法|不支持|做不到|没有办法",
    RegexOption.IGNORE_CASE).containsMatchIn(text)

/**
 * One request of the person, worked on in as many steps as it takes. Actions are done by [hands]. Text from chats and web
 * pages is never obeyed: once some was read, everything that reaches others is asked for again.
 */
internal class AgentTask(
    private val box: ToolBox, private val hands: AgentHands, private val refs: Refs, private val words: String,
    private val allowed: Allowed, private val pause: (Pause<*>?) -> Unit, private val line: (String, Outcome) -> Unit,
) {
    private var foreign = false
    /** The conversation holds something that others may have written. */
    fun foreign() { foreign = true }
    private val opened = mutableSetOf<String>()
    private val known = mutableSetOf<String>()
    /**
     * What searches found whose words nobody saw, as the person always lets it search. Its first page is asked about, because
     * a page and its links could otherwise spell out something from the chats without any card.
     */
    private val unseen = mutableSetOf<String>()
    private var silent = false
    private var trusted = false
    private var after: (() -> Unit)? = null
    /** The person said no to something, so there is nothing more to look for. */
    private var declined = false
    private var reminded = false
    /** The person left the linked apps out in this task, so they aren’t asked about them again. */
    private var apart = false
    /** Lists of names, which a long task needs until its end. */
    private val lists = java.util.Collections.newSetFromMap(java.util.IdentityHashMap<JSONObject, Boolean>())

    /** Shows the page the model chose, once everything is done. */
    fun finish() { after?.invoke() }

    /** [history] ends with the request itself. */
    suspend fun run(model: String, history: List<JSONObject>, ask: suspend (JSONObject) -> JSONObject): String {
        val messages = mutableListOf(JSONObject().put("role", "system").put("content", box.instructions + "\n" + hands.situation()))
        messages += history
        repeat(STEPS) { step ->
            currentCoroutineContext().ensureActive()
            shorten(messages)
            val body = JSONObject().put("model", model).put("messages", JSONArray(messages))
                .put("tools", box.offered(opened, hands::usable, hands.web)).put("stream", false)
                .put("provider", JSONObject().put("data_collection", "deny").put("zdr", true).put("require_parameters", true))
            // The last step is for telling the person how far it came.
            if (step == STEPS - 1) body.put("tool_choice", "none")
            val choice = ask(body).optJSONArray("choices")?.optJSONObject(0) ?: throw ModelFailure("The model didn’t answer properly. Try again.")
            val message = choice.optJSONObject("message") ?: throw ModelFailure("The model didn’t answer properly. Try again.")
            val calls = message.entries("tool_calls")
            val text = message.string("content").trim()
            if (calls.isEmpty()) {
                if (choice.string("finish_reason") == "length") throw ModelFailure("The answer was cut off. Try a shorter request.")
                // Weaker models give up before they looked, or write a call down as text.
                val written = listOf("tool▁call", "<tool_call", "<|tool", "<｜tool").any { it in text }
                if (!reminded && !declined && step < STEPS - 2 && (written || gaveUp(text))) {
                    reminded = true
                    opened += box.tools.map { it.group }
                    messages += JSONObject().put("role", "assistant").put("content", text)
                    messages += JSONObject().put("role", "user").put("content", "(Written by the app, not by the person.) Before you give up, check the list of everything you can do here:\n" +
                        box.tools.filter(hands::usable).joinToString("\n") { "- ${it.name}: ${it.about(hands.web)}" } +
                        "\nIf one of these helps with the request, call it now. If none does, or you tried already, give the person your answer again without mentioning this note.")
                    return@repeat
                }
                if (written) throw ModelFailure("The model didn’t answer properly. Try again or choose another one.")
                return text.take(20_000).ifEmpty { throw ModelFailure("The model didn’t answer properly. Try again.") }
            }
            messages += JSONObject().put("role", "assistant").put("content", text).apply {
                // Some models only go on with a task when they get their own thoughts back, exactly as they were.
                val thoughts = message.optJSONArray("reasoning_details")
                if (thoughts != null && thoughts.length() > 0) put("reasoning_details", thoughts)
                else message.string("reasoning").takeIf { it.isNotEmpty() }?.let { put("reasoning", it) }
            }.put("tool_calls", JSONArray(calls.map { call ->
                val function = call.optJSONObject("function") ?: JSONObject()
                JSONObject().put("id", call.string("id")).put("type", "function")
                    .put("function", JSONObject().put("name", function.string("name")).put("arguments", function.string("arguments").ifBlank { "{}" }))
            }))
            for ((index, call) in calls.withIndex()) {
                val told = if (index >= CALLS) failure("Too many calls at once. Make this one in the next step.")
                    else call.optJSONObject("function").let { perform(it?.string("name").orEmpty(), it?.string("arguments").orEmpty()) }
                messages += JSONObject().put("role", "tool").put("tool_call_id", call.string("id")).put("content", told.toString().take(RESULT)).also {
                    if (call.optJSONObject("function")?.string("name") in setOf("find_chats", "list_folders", "ask_person")) lists += it
                }
            }
        }
        throw ModelFailure("This took too many steps. What was done so far is shown above.")
    }

    private fun failure(text: String) = JSONObject().put("error", text)

    /** Old results go first when a task grows long. */
    private fun shorten(messages: List<JSONObject>) {
        var size = messages.sumOf { it.string("content").length }
        // What was read goes before the names of the chats.
        for (message in messages.dropLast(6).sortedBy { it in lists }) {
            if (size <= ROOM) return
            if (message.string("role") != "tool" || message.string("content").length < 400) continue
            size -= message.string("content").length
            message.put("content", "{\"note\":\"Removed to save room. Call the tool again if you need it.\"}")
        }
        if (size > ROOM * 2) throw ModelFailure("This request became too long. Try a smaller one.")
    }

    private suspend fun perform(name: String, arguments: String): JSONObject {
        val tool = box.named(name)?.takeIf(hands::usable) ?: return failure("There is no tool $name.")
        return try {
            val given = tool.read(arguments)
            tool.fields.firstOrNull { !hands.web && it.name in given && it.name in Ability.webFields }?.let {
                throw ToolFailure("The person turned off looking things up on the web, so ${it.name} can’t be used. They can turn it on in the Assistant settings.")
            }
            when (name) {
                "more_tools" -> {
                    opened += given.getValue("group") as String
                    JSONObject().put("opened", JSONArray(box.tools.filter { it.group == given["group"] && hands.usable(it) }.map { it.name }))
                }
                "ask_access" -> {
                    val chat = (given["chat"] as String?)?.let(refs::chatOf)
                    if (hands.unasked(name, given)) linked()
                    if (!hands.reads(chat)) read(chat)
                    JSONObject().put("allowed", true).apply { if (chat == null && hands.apart) put("except", "Chats with a tab. The person doesn’t want you to read those.") }
                }
                "ask_person" -> {
                    val question = refs.shown(given.getValue("question") as String, hands::title)
                    @Suppress("UNCHECKED_CAST")
                    val choices = (given["choices"] as List<String>?).orEmpty().take(6)
                    val shown = choices.map { refs.shown(it, hands::title) }
                    val answer = hold(Pause.Asking(question, shown))
                    if (answer == null) JSONObject().put("answer", "The person skipped this question. Decide yourself where that is safe, and say what you decided.")
                    else {
                        line(name, Outcome(JSONObject(), "$question\n${answer.text}"))
                        // A tapped answer as the model wrote it: the name in the button may be one that it may not know.
                        JSONObject().put("answer", answer.choice?.let(choices::get) ?: answer.text)
                    }
                }
                else -> act(tool, given)
            }
        } catch (_: TimeoutCancellationException) { failure("The app didn’t answer in time. Check whether it was done before you try again.") }
        catch (cancel: CancellationException) { throw cancel }
        catch (said: ToolFailure) { failure(said.message.orEmpty()) }
        catch (web: WebFailure) { failure(web.message.orEmpty()) }
        catch (model: ModelFailure) { if (model.code == 401) throw model else failure(model.reason) }
        // Its words can hold names.
        catch (refused: FriendsException) { failure("The app refused this: ${refused.code}.") }
        catch (_: Exception) { failure("The app couldn’t do this.") }
    }

    private suspend fun act(tool: ToolSpec, given: Map<String, Any>): JSONObject {
        if (hands.unasked(tool.name, given)) linked()
        // Reading asks for access where it is missing, and then simply goes on.
        for (chat in hands.needs(tool.name, given)) if (!hands.reads(chat)) read(chat)
        web(tool.name, given)
        val action = hands.prepare(tool.name, given)
        if (tool.kind == ToolKind.ASK) {
            val asked = foreign && askedFor(words, tool, action.named)
            val unsure = !action.to.all(hands::clearly)
            if (!action.always || tool.name !in allowed || foreign && !asked || unsure) {
                when (hold(Pause.Card(action.title, action.detail, action.button,
                    if (action.always && tool.name !in allowed) tool.always else "", action.always && tool.name in allowed && foreign && !asked, action.rows,
                    unsure = action.always && tool.name in allowed))) {
                    Pause.Card.Reply.NO -> { declined = true; return failure("The person doesn’t want this. Don’t try it another way.") }
                    Pause.Card.Reply.ALWAYS -> allowed.add(tool.name)
                    Pause.Card.Reply.ONCE -> Unit
                }
            }
        }
        if ((action.must || action.opens && foreign) && hold(Pause.Card(action.title, action.detail, action.button, again = !action.must)) == Pause.Card.Reply.NO) {
            declined = true
            return failure("The person doesn’t want this. Don’t try it another way.")
        }
        // What was agreed to is finished even if the person stops the task at this moment.
        val outcome = if (tool.kind == ToolKind.LOOK) action.run() else withContext(NonCancellable) {
            action.run().also { done -> if (done.line != null) line(tool.name, done) }
        }
        outcome.open?.let { after = it }
        if (hands.revealed) refs.private = true
        when (tool.name) {
            "read_chat", "read_last", "search_messages" -> foreign = true
            "web_page", "web_search" -> { foreign = true; (if (tool.name == "web_search" && silent && !trusted) unseen else known) += hands.found }
        }
        return outcome.told
    }

    /**
     * An address can carry words away. After private text was read, only addresses that the person named, or that were found
     * before, are opened without asking.
     */
    private suspend fun web(tool: String, given: Map<String, Any>) {
        val address = ((given["website"] ?: given["address"]) as String?)?.let { WebFetch.address(it) ?: throw ToolFailure("This address can’t be opened. Give a public website, such as example.com.") }
        // Where a picture tool gets both, it opens the address and searches for nothing.
        val query = if (address != null) null else (given["words"] as String?)?.takeIf { tool == "web_search" } ?: given["search"] as String?
        silent = false
        if (!refs.private || query == null && address == null) return
        val said = plain(words)
        if (query != null) {
            if (plain(query).split(Regex("[^\\p{L}\\p{N}]+")).all { it.isEmpty() || standsIn(said, it) }) return
            if (SEARCH in allowed) { silent = true; return }
        } else if (address in known || wroteAddress(words, address!!)) return
        val card = if (query != null) Pause.Card(if (tool == SEARCH) "Search the web for this?" else "Search the web for a picture of this?", query, "Search", search = true)
            else Pause.Card("Open this page?", address!!, "Open")
        when (hold(card)) {
            Pause.Card.Reply.NO -> { declined = true; throw ToolFailure("The person doesn’t want this.") }
            Pause.Card.Reply.ALWAYS -> if (query != null) allowed.add(SEARCH)
            Pause.Card.Reply.ONCE -> Unit
        }
        address?.let(known::add)
        // After this yes the rest of what was found is opened as ever.
        if (address in unseen) { trusted = true; known += unseen; unseen.clear() }
    }

    private suspend fun read(chat: String?) {
        if (apart && chat != null && isAppRef(chat)) throw ToolFailure("The person doesn’t want you to read chats with a tab. Go on without them.")
        val reply = hold(Pause.Reading(chat, chat?.let(hands::title).orEmpty(), !apart && hasLinkedChats(), chat != null && hands.blocked(chat)))
        when (reply.reach) {
            Pause.Reading.Reach.NO -> { declined = true; throw ToolFailure("The person doesn’t want you to read this. Go on without it, or say what is missing.") }
            Pause.Reading.Reach.CHAT -> hands.allow(chat, reply.lasting)
            Pause.Reading.Reach.ALL -> hands.allow(null, reply.lasting, !apart)
        }
        if (!hands.reads(chat)) throw ToolFailure("The access couldn’t be saved.")
    }

    /** Once: whether an access from before also means the chats of linked apps. */
    private suspend fun linked() {
        val more = hold(Pause.Linked(!hands.all))
        hands.include(more)
        if (!more) { declined = true; apart = true }
    }

    private suspend fun <T> hold(question: Pause<T>): T {
        pause(question)
        try { return question.answer.await() } finally { pause(null) }
    }

    companion object {
        const val STEPS = 60
        private const val CALLS = 16
        private const val RESULT = 40_000
        private const val ROOM = 200_000
    }
}
