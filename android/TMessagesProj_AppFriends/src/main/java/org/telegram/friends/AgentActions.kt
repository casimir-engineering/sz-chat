package org.telegram.friends

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Rect
import android.util.Base64
import app.shenzhen.friends.plugin.FriendsException
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.*
import org.json.JSONArray
import org.json.JSONObject
import java.time.Instant
import java.time.LocalDateTime
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.util.Locale
import java.util.UUID

/** A page to show once a task is done. */
internal class AgentPage(val name: String, val chat: String? = null, val folder: String? = null, val words: String? = null)

/** What the app has open for the account in use. The screens keep it up to date. */
internal class AgentApp(
    val context: Context, val style: Appearance, val folders: FolderStore, val library: ChatLibrary, val tags: ChatTags?,
    /** The chats in the list, also those of linked apps and groups the person is invited to. Not feedback channels. */
    val chats: Map<String, JSONObject>, val open: (AgentPage) -> Unit, val feedback: (String) -> Unit,
)

/**
 * A view's present state. This changes nothing in the account, not even what is unread. [assistant]: the Assistant asks,
 * which gets nothing from the chats of an app that wants that.
 */
internal suspend fun snapshotOf(view: String, params: JSONObject? = null, assistant: Boolean = false): JSONObject? {
    val fields = JSONObject().put("view", view).apply { params?.let { put("params", it) } }.apply { if (assistant) put("assistant", true) }
    return withContext(NonCancellable) {
        val routed = FriendsHost.request(FriendsHost.HOST, "subscribe", fields)
        val subscription = routed.reply.optJSONObject("result")?.string("subscription")
        if (!subscription.isNullOrBlank()) runCatching {
            FriendsHost.call("unsubscribe", JSONObject().put("subscription", subscription), 2_000)
        }
        routed.snapshot?.optJSONObject("data")
    }
}

/** A picture from the web on a square, whole and with room around it where it isn't square itself. */
internal fun squarePicture(image: Bitmap): JSONObject {
    val side = 512
    val square = Bitmap.createBitmap(side, side, Bitmap.Config.ARGB_8888)
    try {
        // Looked at small: how much shows through, and how light the rest is.
        val small = Bitmap.createScaledBitmap(image, 32, 32, true)
        val points = IntArray(1024).also { small.getPixels(it, 0, 32, 0, 0, 32, 32) }
        if (small !== image) small.recycle()
        val solid = points.filter { Color.alpha(it) > 128 }
        val clear = solid.size < 1000
        val light = solid.isNotEmpty() && solid.map { Color.luminance(it) }.average() > 0.8
        val corners = listOf(points[0], points[31], points[992], points[1023])
        val even = corners.all { c -> listOf(16, 8, 0).all { s -> kotlin.math.abs((c shr s and 255) - (corners[0] shr s and 255)) < 12 } }
        val fills = !clear && image.width * 10 in image.height * 9..image.height * 11
        val canvas = Canvas(square)
        canvas.drawColor(when {
            clear -> if (light) 0xFF26313C.toInt() else Color.WHITE
            even -> corners[0]
            else -> Color.WHITE
        })
        // Shown as a circle, a picture that doesn't fill its square would lose its corners.
        val scale = side * (if (fills) 1f else .72f) / maxOf(image.width, image.height)
        val width = (image.width * scale).toInt().coerceAtLeast(1)
        val height = (image.height * scale).toInt().coerceAtLeast(1)
        canvas.drawBitmap(image, null, Rect((side - width) / 2, (side - height) / 2, (side + width) / 2, (side + height) / 2), Paint(Paint.FILTER_BITMAP_FLAG))
        return JSONObject().put("kind", "image").put("data_base64", profileJpeg(square, Rect(0, 0, side, side)))
    } finally { square.recycle() }
}

/** Does each tool of tools.json, in the same way as the app's own buttons. */
internal class AgentHands(
    private val session: AssistantSession, private val box: ToolBox, private val rights: Allowed, private val refs: Refs,
    private val words: String, private var once: Access,
) {
    private val app get() = session.app ?: throw ToolFailure("The app isn’t ready.")
    private val agent get() = session.active ?: throw ToolFailure("The app isn’t ready.")
    private val base get() = app.folders.state ?: Folders(0, emptyList(), false)
    private class Merged(val listed: Map<String, JSONObject>, val older: Map<String, JSONObject>, val shut: Set<String>, val all: Map<String, JSONObject>)
    private var merged: Merged? = null
    /** Every chat, also the older ones of linked apps that the list leaves out. */
    private val chats: Map<String, JSONObject> get() {
        val listed = app.chats
        val older = session.older
        val shut = ShutApps.tabs
        merged?.let { if (it.listed === listed && it.older === older && it.shut == shut) return it.all }
        return session.chats(listed).also { merged = Merged(listed, older, shut, it) }
    }
    private var made = 0
    /** Names or messages were given to the model. */
    var revealed = false
        private set
    /** Addresses from the last page or search. */
    var found: List<String> = emptyList()
        private set

    fun situation(): String {
        val now = LocalDateTime.now()
        val attached = if (blind) emptySet() else once.scope(base, chats)
        return "It is ${now.format(DateTimeFormatter.ofPattern("EEEE, yyyy-MM-dd HH:mm", Locale.ENGLISH))}, time zone ${ZoneId.systemDefault()}." +
            " The phone’s language is ${Locale.getDefault().getDisplayLanguage(Locale.ENGLISH)}." +
            (if (attached.isEmpty() || once.all) "" else " The person attached these chats to this request, and you may read them: " +
                attached.take(200).joinToString { refs.chat(it) } + ".") +
            (if (apart) " You may read all chats except those with a tab." else if (own) " You may read all chats." else "") +
            lastingWords() + turnedOff(off)
    }

    /** What the agent may read until that is changed, as it is now. */
    private fun lasting(): Lasting {
        val grant = rights.whole(agent.grant)
        if (blind || !rights.reads || !grant.titles || !grant.excerpts) return Lasting()
        val tabs = rights.linked == LinkedReach.YES
        val open = grant.scope(base, chats).filterTo(linkedSetOf(), ::meant)
        return if (grant.all) Lasting(true, tabs, chats = if (tabs) emptySet() else open.filterTo(linkedSetOf(), ::isAppRef))
            else Lasting(false, tabs, base.items.filter { it.id in grant.folders && it.chats.any(open::contains) }.mapTo(linkedSetOf()) { it.id }, open)
    }
    /** The lasting access that the model knows of. It goes with its answer. */
    var told = Lasting()
        private set

    /** The lasting access, and what changed in it since the last answer. */
    private fun lastingWords(): String {
        val now = lasting().also { told = it }
        if (blind) return ""
        val folders = base.items.filter { it.id in now.folders }
        var left = 200
        fun refs(chats: Collection<String>) = chats.take(left).also { left -= it.size }.joinToString { refs.chat(it) }
        val inside = folders.flatMapTo(hashSetOf()) { it.chats }
        val single = now.chats - inside
        val parts = folders.mapNotNull { folder -> refs(folder.chats.filter(now.chats::contains)).ifEmpty { null }?.let { "the folder “${folder.name}” ($it)" } } +
            listOfNotNull(refs(single).ifEmpty { null })
        val more = folders.sumOf { folder -> folder.chats.count(now.chats::contains) } + single.size > 200
        // While all chats are open for this request anyway, only those with a tab are worth naming.
        val list = if (parts.isEmpty() || own && !apart) "" else
            " Until the person takes it back, you may ${if (now.all) "also " else ""}read: ${parts.joinToString("; ")}${if (more) "; and more, which find_chats lists" else ""}."
        if (session.turns.none { !it.user }) return list
        val before = this.refs.lasting ?: return if (now.nothing) list else "$list This is what counts now, whatever earlier answers said about it."
        left = 200
        val tabbed = chats.keys.any(::isAppRef)
        val new = base.items.filter { it.id in now.folders - before.folders }
        val given = listOfNotNull(
            (if (tabbed && !now.tabs) "all chats except those with a tab" else "all chats").takeIf { now.all && !before.all },
            "the chats with a tab".takeIf { tabbed && now.all && before.all && now.tabs && !before.tabs },
        ) + (if (before.all) emptyList() else new.map { "the folder “${it.name}”" }) +
            listOfNotNull(refs(now.chats.filter { chat -> !before.covers(chat) && new.none { chat in it.chats } }).ifEmpty { null })
        // What is open for this request alone may still be read.
        val taken = listOfNotNull(
            "all chats".takeIf { before.all && !now.all && !everything },
            "all chats with a tab".takeIf { tabbed && now.all && before.all && before.tabs && !now.tabs && (!everything || apart) },
            refs(before.chats.filter { it in chats && !blocked(it) && !now.covers(it) && !reads(it) }).ifEmpty { null },
        )
        return list + (if (given.isEmpty()) "" else " The person has since allowed you to read ${given.joinToString("; ")}. Earlier answers that said otherwise no longer hold.") +
            (if (taken.isEmpty()) "" else " You may no longer read ${taken.joinToString("; ")}. Earlier answers that said otherwise no longer hold.")
    }

    /** What the person turned off for this agent. */
    private val off get() = rights.off
    /** Reading is off: whatever was allowed before counts again only once it is on. */
    val blind get() = Ability.READ in off

    val web get() = Ability.WEB !in off

    fun usable(tool: ToolSpec): Boolean {
        if (off.any { tool.name in it.tools }) return false
        val able = FriendsHost.helperCapabilities()
        return when (tool.name) {
            "check_update" -> BuildConfig.UPDATE_ENABLED
            "write_feedback" -> Feedback.available
            // Channels come with a later version.
            "channel_leave", "channel_done" -> false
            "group_create" -> "groups" in able && "groups.owner" in able
            "group_rename", "group_picture" -> "groups.change" in able
            "group_facts", "group_answer" -> "groups" in able
            "call" -> "calls.direct" in able
            "chat_tags_change" -> session.app?.tags != null && FriendsHost.agreed("chat.tags")
            "device_name" -> "devices" in able
            else -> true
        }
    }

    // What may be read

    private fun covers(access: Access, chat: String) = access.titles && access.excerpts && chat in chats &&
        (chat in access.chats || !blocked(chat) && (access.all || base.items.any { it.id in access.folders && chat in it.chats }))
    /** Someone the person has blocked. Only a yes to the question about this one chat opens it, for that task. */
    fun blocked(chat: String) = chats[chat]?.let(::isBlocked) == true
    private val asked = mutableMapOf<String, Boolean>()
    /** Who wrote this message. */
    private suspend fun from(chat: String, item: JSONObject) = when {
        item.string("direction") == "out" -> "the person"
        group(chat) && blockedIn(chat, item.string("sender_id"), chats, asked) -> MEMBER
        else -> item.string("sender").ifBlank { title(chat) }
    }
    /** Who wrote what a search found in groups. It comes without their ID, so each message is looked up. */
    private suspend fun senders(hits: List<JSONObject>): Map<Pair<String, String>, String> {
        val found = mutableMapOf<Pair<String, String>, String>()
        for (hit in hits) {
            val chat = hit.string("conversation_id")
            val id = hit.string("message_id")
            if (!group(chat) || chat to id in found) continue
            // One answer brings the messages around it too.
            val around = snapshotOf("group_conversation", JSONObject().put("group_id", chat.removePrefix("group:")).put("message_id", id), assistant = true)?.let(::groupBubbles).orEmpty()
                .associateBy { it.string("history_id") }
            hits.filter { it.string("conversation_id") == chat }.map { it.string("message_id") }.forEach { one -> around[one]?.let { found[chat to one] = from(chat, it) } }
            found.putIfAbsent(chat to id, MEMBER)
        }
        return found
    }
    /** Whether the lasting access was given with this chat in mind. */
    private fun meant(chat: String) = !isAppRef(chat) || rights.linked == LinkedReach.YES || chat in rights.linkedChats
    val all get() = agent.grant.all
    /** All chats but those of linked apps. */
    private val own get() = !blind && (everything || agent.grant.let { rights.reads && it.all && it.titles && it.excerpts })
    /** All chats for this task only. [without]: not those of linked apps. */
    private val everything get() = !blind && once.all && once.titles && once.excerpts
    private var without = false
    fun reads(chat: String?): Boolean =
        if (blind) false
        else if (chat == null) everything || own && (rights.linked != LinkedReach.UNASKED || chats.keys.none(::isAppRef))
        else covers(once, chat) && !(without && isAppRef(chat) && chat !in session.using.chats) || always(chat)
    /** Also after this task. */
    private fun always(chat: String) = rights.reads && !blocked(chat) && meant(chat) && covers(rights.whole(agent.grant), chat)
    private fun named(chat: String) = reads(chat) || !blind && agent.grant.titles && meant(chat) && chat in chats && chat in agent.grant.scope(base, chats)

    /** This call needs chats of linked apps that an access from before would cover now, and the person wasn't asked about them yet. */
    fun unasked(tool: String, given: Map<String, Any>): Boolean {
        if (blind || !rights.reads || rights.linked != LinkedReach.UNASKED) return false
        fun open(chat: String) = isAppRef(chat) && !reads(chat) && covers(agent.grant, chat)
        return when (tool) {
            // Words of the person are looked for everywhere anyway.
            "find_chats" -> !said(given.text("words")) && matching(given).any { open(chatRef(it)) }
            "read_last" -> given.chats("chats")!!.any(::open)
            "read_chat" -> open(given.chat())
            "search_messages", "ask_access" -> given.text("chat")?.let { open(refs.chatOf(it)) } ?: chats.keys.any(::open)
            else -> false
        }
    }
    /** All chats may be read but those of linked apps. */
    val apart get() = chats.keys.any(::isAppRef) && if (everything) without && rights.linked != LinkedReach.YES else own && rights.linked != LinkedReach.YES
    fun include(linked: Boolean) { rights.linked = if (linked) LinkedReach.YES else LinkedReach.NO; told = lasting() }

    /** Lets the agent read [chat], or all if null: until this task is done, or [lasting]. [linked]: all chats also means those of linked apps. */
    suspend fun allow(chat: String?, lasting: Boolean, linked: Boolean = true) {
        if (!lasting) {
            if (chat == null) { without = !linked; session.apart = without }
            fun Access.more() = copy(all = all || chat == null, chats = chats + setOfNotNull(chat), titles = true, excerpts = true)
            once = once.more()
            session.using = session.using.more()
            return
        }
        // An earlier choice covered names only, or the start of the newest message. It doesn't grow by itself.
        val now = if (rights.reads) rights.whole(agent.grant) else Access()
        val next = if (chat == null) Access(all = true, titles = true, excerpts = true)
            else now.copy(chats = now.chats + chat, titles = true, excerpts = true)
        if (session.allow(agent, rights, next, wider = chat == null && linked) && chat == null && !linked) rights.linked = LinkedReach.NO
        // The model learns of this right away.
        told = lasting()
    }

    /** Chats that the agent could read for good once they are in [folder], and can't now. */
    private fun opened(folder: ChatFolder, add: List<String>) =
        if (rights.reads && !all && folder.id in agent.grant.folders && agent.grant.excerpts) add.filterNot { always(it) || blocked(it) }.filter { !isAppRef(it) || rights.linked == LinkedReach.YES } else emptyList()

    /** The chats that a call can only be done with access to. Null: all. */
    fun needs(tool: String, given: Map<String, Any>): List<String?> = when (tool) {
        "read_chat" -> listOf(given.chat())
        "read_last" -> given.chats("chats")!!.let { asked ->
            // Those the person left out are left out here too. Only a single one is asked for.
            asked.filterNot(::reads).filter { asked.size == 1 || !blocked(it) && (!isAppRef(it) || rights.linked != LinkedReach.NO) }.let { if (it.size > 1) listOf(null) else it }
        }
        "search_messages" -> when {
            given["chat"] != null -> listOf(given.chat())
            chats.keys.none(::reads) -> listOf(null)
            else -> emptyList()
        }
        "friend_requests" -> if (own) emptyList() else listOf(null)
        else -> emptyList()
    }

    // Looking things up

    fun title(chat: String): String = chats[chat]?.string("title").orEmpty()
        .ifBlank { session.requests[chat].orEmpty() }.ifBlank { "Unnamed chat" }
    private fun quoted(chat: String) = "“${title(chat)}”"
    /** The chat of a call, if it is there. */
    fun chat(given: Map<String, Any>) = given.text("chat")?.let { given.chat() }
    private fun row(chat: String) = chats[chat] ?: throw ToolFailure("This chat isn’t available now.")
    private fun group(chat: String) = chat.startsWith("group:")
    /** Also groups of linked apps, which are chats like any other everywhere else. */
    private fun together(chat: String) = group(chat) || isAppRef(chat) && chats[chat]?.optBoolean("group") == true
    /** Into a linked app nothing goes without the person's own tap on it. */
    private fun lasting(chat: String) = !isAppRef(chat)
    private fun several(chats: Collection<String>) = if (chats.size == 1) quoted(chats.single()) else "${chats.size} chats"

    private fun Map<String, Any>.text(name: String) = get(name) as String?
    private fun Map<String, Any>.chat(name: String = "chat") = refs.chatOf(getValue(name) as String).also(::row)
    @Suppress("UNCHECKED_CAST")
    private fun Map<String, Any>.chats(name: String) = (get(name) as List<String>?)?.map(refs::chatOf)?.onEach(::row)?.distinct()

    /** The folder the person means, also where they wrote its name a little differently. */
    private fun folder(name: String): ChatFolder {
        fun letters(text: String) = plain(text).filter(Char::isLetterOrDigit)
        val all = base.items
        val wanted = plain(name.trim().trim('“', '”', '"')).removePrefix("the ").removeSuffix(" folder").trim()
        val core = letters(wanted)
        val hits = all.filter { it.name == name }.ifEmpty { all.filter { core.isNotEmpty() && letters(it.name) == core } }
            .ifEmpty { all.filter { wanted.isNotEmpty() && foundWritten(wanted, it.name) } }
            .ifEmpty { all.filter { letters(it.name).let { own -> own.length > 2 && own in core } } }
            .ifEmpty { all.filter { nearly(letters(it.name), core) } }
        return hits.singleOrNull() ?: throw ToolFailure(when {
            hits.size > 1 -> "Several folders fit: ${hits.joinToString { it.name }}. Ask the person which one they mean, unless their words say it."
            all.isEmpty() -> "There are no folders yet. folder_create makes one."
            else -> "There is no folder $name. There are: ${all.joinToString { it.name }}. If one of them is clearly meant, use it, else ask the person."
        })
    }

    /** One letter in five may be wrong, missing or too many. */
    private fun nearly(a: String, b: String): Boolean {
        val most = minOf(a.length, b.length) / 5
        if (most == 0 || kotlin.math.abs(a.length - b.length) > most) return false
        var row = IntArray(b.length + 1) { it }
        for (i in a.indices) {
            val next = IntArray(b.length + 1)
            next[0] = i + 1
            for (k in b.indices) next[k + 1] = minOf(next[k] + 1, row[k + 1] + 1, row[k] + if (a[i] == b[k]) 0 else 1)
            row = next
        }
        return row.last() <= most
    }

    private suspend fun folders(fresh: Set<String> = emptySet(), actions: (Folders) -> List<JSONObject>) {
        val store = app.folders
        repeat(2) {
            while (store.busy) delay(50)
            val before = store.state ?: throw ToolFailure("Folders aren’t available right now.")
            if (store.apply(before, actions(before), fresh)) return
            // Another device was quicker. Anything else isn't tried twice.
            if (store.state?.revision == before.revision) throw ToolFailure(store.failure ?: "The folders couldn’t be changed.")
        }
        throw ToolFailure("The folders couldn’t be changed.")
    }

    private suspend fun chatSnapshot(chat: String): JSONObject? =
        if (group(chat)) snapshotOf("group_conversation", JSONObject().put("group_id", chat.removePrefix("group:")), assistant = true)
        else snapshotOf("conversation_preview", JSONObject().put("conversation_id", chat), assistant = true)

    private fun items(chat: String, snapshot: JSONObject?): List<JSONObject> =
        if (group(chat)) snapshot?.let(::groupBubbles).orEmpty().asReversed() else snapshot?.entries("items").orEmpty()

    private suspend fun items(chat: String) = items(chat, chatSnapshot(chat))

    private fun findMessage(items: List<JSONObject>, id: String) = items.firstOrNull { it.string("item_id") == id }
        ?: throw ToolFailure("This message isn’t among the latest of its chat, so it can’t be changed from here. Offer to open the chat.")

    private suspend fun item(ref: String): Pair<String, JSONObject> {
        val (chat, id) = refs.messageOf(ref)
        row(chat)
        return chat to findMessage(items(chat), id)
    }

    private fun short(text: String, most: Int = 60) = text.replace(Regex("\\s+"), " ").trim().let { if (it.length <= most) it else it.take(most).trimEnd() + "…" }
    private fun done(line: String? = null, told: JSONObject = JSONObject().put("done", true), undo: (suspend () -> Unit)? = null) = Outcome(told, line, undo)
    /** The person sees the picture beside the line. */
    private fun pictured(line: String, picture: Picture, undo: (suspend () -> Unit)? = null) = Outcome(
        JSONObject().put("done", true).put("note", "The person sees the new picture above your answer.").apply {
            if (picture.from.isNotEmpty()) put("picture_from", picture.from)
        },
        line + (if (picture.from.isEmpty()) "" else ", from ${picture.from}") + (if (picture.cost.isBlank()) "" else " · ${picture.cost}"),
        undo, picture = picture.data.string("data_base64"))
    private fun plan(run: suspend () -> Outcome) = Prepared("", run = run)
    private fun look(read: suspend () -> JSONObject) = plan { Outcome(read()) }

    // Pictures

    /** [from]: the website it comes from. */
    private class Picture(val data: JSONObject, val cost: String = "", val from: String = "")

    private fun jpeg(image: Bitmap) = JSONObject().put("kind", "image").put("data_base64", profileJpeg(image, Rect(0, 0, image.width, image.height)))
    private fun site(address: String) = FoundPicture.host(address)

    private suspend fun logo(website: String): Picture {
        val address = WebFetch.address(website) ?: throw ToolFailure("$website isn’t a website. Give only its address, such as example.com.")
        val logo = try { SiteLogo.find(app.context, address).first() }
            catch (failure: WebFailure) {
                val host = site(address)
                throw ToolFailure("${failure.message} " + (if (host == "x.com" || host.endsWith(".x.com") || host.endsWith("twitter.com"))
                    "Now call this tool again with website set to the company’s own website. If you don’t know it, use search instead."
                    else "Now call this tool again with search set to the name and the word logo.") + " In your answer, say in a few words where the picture is from.")
            }
        return withContext(Dispatchers.Default) { Picture(jpeg(logo.image), from = site(logo.address)) }
    }

    /** The first good one of an ordinary picture search. */
    private suspend fun searched(query: String): Picture {
        for (one in PictureSearch.find(app.context, query, bingOnly = true).take(8)) {
            one.ready?.let { image -> return withContext(Dispatchers.Default) { Picture(jpeg(image), from = one.site) } }
            val image = try { WebFetch.picture(app.context, one.full) }
                catch (_: WebFailure) { try { WebFetch.picture(app.context, one.small) } catch (_: WebFailure) { null } } ?: continue
            if (minOf(image.width, image.height) < 48) continue
            return withContext(Dispatchers.Default) { Picture(squarePicture(image), from = one.site) }
        }
        throw ToolFailure("No picture was found for this. Try other words, or give the website.")
    }

    private suspend fun picture(given: Map<String, Any>): Picture {
        // Models fill in more than they need now and then. What the person most likely meant goes first, what costs money last.
        given.text("website")?.let { return logo(it) }
        given.text("address")?.let { address ->
            val image = try { WebFetch.picture(app.context, address) }
                // The address of a page was given instead.
                catch (failure: WebFailure) { return try { logo(address) } catch (_: ToolFailure) { throw failure } }
            return withContext(Dispatchers.Default) { try { Picture(squarePicture(image), from = site(address)) } finally { image.recycle() } }
        }
        given.text("search")?.let { return searched(it) }
        val icon = given.text("icon")
        val wanted = given.text("describe") ?: if (icon != null) "" else throw ToolFailure("Say where the picture comes from: ${if (web) "website, search, address, " else ""}icon or describe.")
        if (icon != null) {
            val drawing = pictureIcons.firstOrNull { it.name.equals(icon, true) }
                ?: throw ToolFailure("There is no icon $icon. There are: ${pictureIcons.joinToString { it.name }}.")
            val color = pictureColors.firstOrNull { it.name == given.text("color") } ?: pictureColors.first()
            return withContext(Dispatchers.Default) { Picture(iconPicture(app.context, drawing, color)) }
        }
        if (++made > 3) throw ToolFailure("Three pictures were made for this request already. Ask the person before making more.")
        val image = makePicture(Translation.secret, PictureModels.chosen(app.context), wanted)
        return withContext(Dispatchers.Default) {
            try { Picture(JSONObject().put("kind", "image").put("data_base64", profileJpeg(image.image, image.crop)), image.cost) }
            finally { image.image.recycle() }
        }
    }

    /** The picture a folder has now, to put it back. */
    private suspend fun kept(folder: ChatFolder): JSONObject? = if (folder.picture.isEmpty()) null else withContext(Dispatchers.IO) {
        JSONObject().put("kind", "image").put("data_base64", Base64.encodeToString(privateFile(folder.picture).readBytes(), Base64.NO_WRAP))
    }

    // The tools

    suspend fun prepare(tool: String, given: Map<String, Any>): Prepared = when (tool) {
        "find_chats" -> look { chats(given) }
        "read_chat" -> look { messages(given.chat(), given["count"] as Int? ?: 20) }
        "read_last" -> look { last(given.chats("chats")!!, given["count"] as Int? ?: 3) }
        "search_messages" -> look { search(given) }
        "list_folders" -> look { folderList() }
        "web_search" -> look { webSearch(given.text("words")!!) }
        "web_page" -> look { webPage(given.text("address")!!) }
        "list_settings" -> look { settings() }
        "chat_facts" -> look { facts(given.chat()) }
        "chat_tags_change" -> prepareTags(given)
        "group_facts" -> look { groupFacts(given.chat()) }
        "friend_requests" -> look { requests() }
        "check_update" -> look { update() }
        "open" -> plan { page(given) }
        "call" -> plan { call(given.chat()) }
        "write_feedback" -> plan {
            if (!Feedback.canStart) throw ToolFailure("The person has another feedback that isn’t sent yet. It must be sent or emptied first.")
            Outcome(JSONObject().put("opens_after_your_answer", true), open = { app.feedback(given.text("text")!!) })
        }
        "change_setting" -> plan { setting(given.text("name")!!, given.text("value")!!) }
        "folder_picture" -> plan { folderPicture(given) }
        "folder_plan" -> folderPlan(given)
        "folder_create" -> plan { folderCreate(given.text("name")!!, given.chats("chats").orEmpty(), given.text("in")?.let(::folder)) }
        "folder_rename" -> plan { folderRename(folder(given.text("folder")!!), given.text("name")!!) }
        "folder_chats" -> {
            val folder = folder(given.text("folder")!!)
            val add = given.chats("add").orEmpty()
            val more = opened(folder, add.filterNot { it in folder.chats })
            Prepared("Put ${several(more)} into “${folder.name}”?", if (blind) "If you let me read chats again, I could read ${if (more.size == 1) "it" else "them"} too."
                else "I may read the chats in this folder, so I could read ${if (more.size == 1) "it" else "them"} too.", "Put in", must = more.isNotEmpty()) {
                folderChats(folder, add, given.chats("remove").orEmpty())
            }
        }
        "folder_move" -> plan { folderMove(given) }
        "folder_delete" -> plan { folderDelete(folder(given.text("folder")!!)) }
        "chat_change" -> {
            // The other side of a linked app may learn that a message was read.
            val seen = if (given["unread"] != false) emptyList() else given.chats("chats")!!.filter { isAppRef(it) && row(it).optInt("unread_count") > 0 }
            if (seen.isNotEmpty() && given["accept_files"] == true) throw ToolFailure("Mark as read and accept_files are two questions for the person. Do them in two calls.")
            if (seen.isNotEmpty()) Prepared("Mark ${several(seen)} as read?", "People there may see that you’ve read their messages.", "Mark as read", must = true) { chatChange(given) }
            else Prepared("Save files from ${several(given.chats("chats")!!)} without asking you?", button = "Allow",
                opens = given["accept_files"] == true) { chatChange(given) }
        }
        "write_draft" -> plan { draft(given.chat(), given.text("text")!!) }
        "visible_nearby" -> Prepared("Let people nearby find you for 5 minutes?", button = "Allow", opens = given["on"] == true) { visible(given["on"] as Boolean) }
        "device_name" -> plan { deviceName(given.text("name")!!) }
        "write_message" -> message(given)
        "message_react" -> react(given)
        "message_edit" -> edit(given)
        "message_forward" -> forward(given)
        "message_delete" -> deleteMessage(given)
        "message_action" -> messageAction(given)
        "chat_action" -> chatAction(given.chat(), given.text("action")!!)
        "group_create" -> groupCreate(given.text("name")!!, given.chats("chats")!!)
        "group_rename" -> groupRename(given.chat(), given.text("name")!!)
        "group_picture" -> groupPicture(given)
        "group_answer" -> groupAnswer(given.chat(), given["join"] as Boolean)
        "friend_add" -> friendAdd(given.text("id")!!)
        "friend_answer" -> friendAnswer(refs.chatOf(given.text("chat")!!), given["accept"] as Boolean)
        "my_name" -> myName(given.text("name")!!)
        "my_picture" -> myPicture(given)
        else -> throw ToolFailure("There is no tool $tool here.")
    }

    // What the person wrote may be looked for everywhere: it is no secret from the model.
    private fun said(query: String?) = query != null && plain(query).trim().let { it.length > 1 && standsIn(plain(words), it) }

    /** Whether the person named each of these chats and no other: of "Write to Ben that Anna is ill" either could be meant. */
    fun clearly(to: List<String>): Boolean {
        fun flat(text: String) = plain(text).replace(Regex("\\s+"), " ").trim()
        val own = flat(words)
        val names = to.map { flat(title(it)) }
        val others = (chats.keys - to.toSet()).map { flat(title(it)) } + waiting().filter { it.string("conversation_id") !in to }.map { flat(it.string("title")) }
        // The longest first: "Ben" is in "Ben Miller" too.
        var rest = own
        for (name in names.sortedByDescending { it.length }) rest = if (standsIn(rest, name)) without(rest, name) else return false
        return others.none { other -> other in names || standsIn(rest, other) || standsIn(own, other) && names.any { standsIn(other, it) } }
    }

    /** The chats that a call of find_chats is about, whatever their names. */
    private fun matching(given: Map<String, Any>): List<JSONObject> {
        val index = app.library.state
        val folder = given.text("folder")?.let(::folder)
        val query = given.text("words")
        val own = said(query)
        return newestFirst(chats.values.toList(), index.pins).filter { row ->
            val ref = chatRef(row)
            val id = row.string("conversation_id")
            when (given.text("only")) {
                "unread" -> row.optBoolean("unread") || id in index.reminders
                "pinned" -> id in index.pins
                "archived" -> id in index.archived
                "muted" -> row.optBoolean("muted")
                "groups" -> together(ref)
                "friends" -> !group(ref) && !isAppRef(ref)
                "no folder" -> base.items.none { ref in it.chats }
                else -> true
            } && (folder == null || ref in folder.chats) &&
                // The person can still speak of someone they blocked by name, such as to unblock them.
                (!isBlocked(row) || own && foundWritten(query!!, row.string("title")))
        }
    }

    private fun chats(given: Map<String, Any>): JSONObject {
        val index = app.library.state
        val query = given.text("words")
        val said = said(query)
        var hidden = 0
        val rows = matching(given).filter { row -> query == null || when {
            said || named(chatRef(row)) -> foundWritten(query, row.string("title"))
            else -> { hidden++; false }
        } }
        val from = given["from"] as Int? ?: 0
        val shown = rows.drop(from).take(100)
        var unnamed = 0
        val list = shown.map { row ->
            val ref = chatRef(row)
            val id = row.string("conversation_id")
            JSONObject().put("chat", refs.chat(ref)).apply {
                if (named(ref)) { put("name", row.string("title")); revealed = true } else unnamed++
                tabOf(row).takeIf { it.isNotBlank() }?.let { put("tab", it) }
                put("type", if (!together(ref)) (if (isAppRef(ref)) "chat" else "friend") else if (row.string("group_state") == "invited") "group invitation" else "group")
                if (row.optInt("unread_count") > 0) put("unread", row.optInt("unread_count")) else if (row.optBoolean("unread") || id in index.reminders) put("unread", true)
                if (id in index.pins) put("pinned", true)
                if (id in index.archived) put("archived", true)
                if (row.optBoolean("muted")) put("muted", true)
                if (row.optBoolean("blocked")) put("blocked", true)
                if (bare(ref)) put("no_messages_here", true)
                row.optLong("timestamp_ms").takeIf { it > 0 }?.let { put("last_message", Instant.ofEpochMilli(it).atZone(ZoneId.systemDefault()).toLocalDate().toString()) }
                base.items.filter { ref in it.chats }.map { it.name }.takeIf { it.isNotEmpty() }?.let { put("folders", JSONArray(it)) }
            }
        }
        return JSONObject().put("chats", JSONArray(list)).put("total", rows.size).apply {
            if (rows.size > from + shown.size) put("more_from", from + shown.size)
            if (unnamed > 0) put("note", "You may not read the names of $unnamed of these. Act on them without names" + if (blind) "." else ", or use ask_access if the task needs names.")
            if (hidden > 0) put("not_searched", "$hidden chats whose names you may not read. Search with the person’s own words" + if (blind) "." else ", or use ask_access.")
        }
    }

    private suspend fun describe(chat: String, item: JSONObject, day: String, clock: String): JSONObject {
        val raw = item.string("text")
        val reply = splitReply(raw)
        return JSONObject().put("message", refs.message(chat, item.string("item_id"))).apply {
            put("from", from(chat, item))
            told(item, (reply?.body ?: raw).ifBlank { item.string("caption") }).takeIf { it.isNotBlank() }?.let { put("text", it.take(4000)) }
            reply?.let { put("answers", short(untold(it.quote), 200)) }
            item.optJSONObject("file")?.string("name")?.takeIf { it.isNotBlank() }?.let { put("file", it) }
            mediaName(item).takeIf { it.isNotBlank() }?.let { put("kind", it) }
            voiceWords(item).takeIf { it.isNotBlank() }?.let { put("spoken", it.take(4000)) }
            listOf(day, clock).filter { it.isNotBlank() }.joinToString(", ").takeIf { it.isNotBlank() }?.let { put("time", it) }
            commands(item).map { it.string("action") }.takeIf { it.isNotEmpty() }?.let { put("actions", JSONArray(it)) }
        }
    }

    /** For the person, and for the result, which the Assistant reads too. */
    private fun covered(item: JSONObject) = previewWords(copyText(item))

    private fun told(item: JSONObject, words: String) = if (wordsShown(item.string("item_id"))) words else untold(words, whole = true)

    /** A chat of a linked app that has brought no message so far. */
    private fun bare(chat: String) = isAppRef(chat) && chats[chat]?.optLong("timestamp_ms") == 0L

    /** Told with what was read of [asked]: linked apps don't always hand over what was written before. */
    private fun JSONObject.gaps(asked: Collection<String>) = apply {
        val bare = asked.filter(::bare)
        if (bare.isNotEmpty()) put("no_messages_here", JSONArray(bare.take(60).map(refs::chat))).put("no_messages_here_count", bare.size)
        val apps = asked.filter(::isAppRef).mapNotNull { chats[it]?.let(::tabOf) }.filter { it.isNotBlank() }.distinct()
        if (apps.isNotEmpty()) put("older_messages", "Older messages of chats from ${apps.joinToString()} may not be in SZ Chat yet. The person can look for them in that app.")
    }

    private fun commands(item: JSONObject) = item.entries("actions").filter { it.string("action") != "edit_message" && messageCommand(item, it) != null }

    private suspend fun messages(chat: String, count: Int): JSONObject {
        var day = ""
        var clock = ""
        val rows = items(chat).mapNotNull { item ->
            val kind = item.string("kind")
            if (kind == "day") { day = item.string("label"); clock = "" }
            item.string("time_label").takeIf { it.isNotBlank() }?.let { clock = it }
            if (kind == "message" || kind == "transfer") describe(chat, item, day, clock) else null
        }
        revealed = true
        return JSONObject().put("name", title(chat)).put("messages_oldest_first", JSONArray(rows.takeLast(count))).apply { if (rows.size < count) gaps(listOf(chat)) }
    }

    /** A few messages of many chats at once, short. */
    private suspend fun last(asked: List<String>, count: Int): JSONObject {
        revealed = true
        val open = asked.filter(::reads)
        val now = open.take(25)
        return JSONObject().put("chats", JSONArray(now.map { chat ->
            JSONObject().put("chat", refs.chat(chat)).put("name", title(chat)).put("messages_oldest_first", JSONArray(
                items(chat).filter { it.string("kind") in setOf("message", "transfer") }.takeLast(count).map { item ->
                    "${from(chat, item)}: " + short(told(item, copyText(item)).ifBlank { voiceWords(item) }.ifBlank { item.optJSONObject("file")?.string("name").orEmpty() }.ifBlank { mediaName(item) }, 240)
                }))
        })).apply { 
            if (open.size > now.size) put("not_read", JSONArray(open.drop(25).map(refs::chat))).put("note", "Read those of not_read with another call.")
            if (asked.size > open.size) put("not_allowed", JSONArray((asked - open.toSet()).map(refs::chat)))
            if (now.any(::bare)) gaps(now)
        }
    }

    private suspend fun search(given: Map<String, Any>): JSONObject {
        val query = given.text("words")!!.take(200)
        val chat = given.text("chat")?.let(refs::chatOf)
        val scope = HistoryScope(chat?.takeUnless(::group), chat?.takeIf(::group)?.removePrefix("group:"))
        val answer = assistantCall("search_messages", scope.request(query, 0, "groups.search" in FriendsHost.helperCapabilities()))
        val hits = answer.entries("results").filter(scope::accepts).filter { it.string("conversation_id").let { ref -> ref in chats && reads(ref) } }
        val senders = senders(hits)
        revealed = true
        val closed = chats.keys.count { !blocked(it) && !reads(it) }
        val looked = if (chat != null) listOf(chat) else newestFirst(chats.values.toList(), app.library.state.pins).map(::chatRef).filter(::reads)
        return JSONObject().put("found", JSONArray(hits.map { hit ->
            val ref = hit.string("conversation_id")
            JSONObject().put("chat", refs.chat(ref)).put("name", title(ref)).put("message", refs.message(ref, hit.string("message_id")))
                .put("from", senders[ref to hit.string("message_id")] ?: hit.string("sender_label")).put("time", hit.string("time_label"))
                .put("text", untold(hit.entries("excerpt").joinToString("") { it.string("text") }, piece = true))
        })).put("searched", JSONArray(looked.filterNot(::bare).take(30).map(refs::chat))).put("searched_count", looked.count { !bare(it) }).gaps(looked)
            .apply { if (chat == null && closed > 0) put("not_searched", "$closed chats you may not read. Use ask_access if the task needs them.") }
    }

    private fun folderList() = JSONObject().put("folders", JSONArray(base.items.mapIndexed { place, folder ->
        val here = folder.chats.filter { it in chats && !blocked(it) }
        JSONObject().put("name", folder.name).put("place", (if (nestedFolders()) base.inside(folder.parent).indexOfFirst { it.id == folder.id } else place) + 1)
            .apply { base.named(folder.parent)?.let { put("in", it.name) } }.put("has_picture", folder.picture.isNotEmpty())
            .put("chats", JSONArray(here.take(60).map(refs::chat))).put("chat_count", folder.chats.count { !blocked(it) && !shut(it) })
    }))

    private suspend fun webSearch(query: String): JSONObject {
        val hits = WebFetch.search(app.context, query)
        found = hits.map { it.url }
        return JSONObject().put("results", JSONArray(hits.map { JSONObject().put("title", it.title).put("address", it.url).put("text", it.text) }))
    }

    private suspend fun webPage(address: String): JSONObject {
        val page = WebFetch.page(app.context, address)
        found = page.links.map { it.url } + page.pictures.map { it.url } + page.url
        return JSONObject().put("address", page.url).put("title", page.title)
            .put("pictures", JSONArray(page.pictures.take(25).map { picture ->
                JSONObject().put("address", picture.url).put("kind", picture.kind).apply {
                    if (picture.label.isNotBlank()) put("label", picture.label)
                    if (picture.width > 0) put("width", picture.width)
                }
            })).put("text", page.text.take(14_000))
            .put("links", JSONArray(page.links.take(60).map { JSONObject().put("label", it.label).put("address", it.url) }))
    }

    private suspend fun settings(): JSONObject {
        val now = AgentSettings(app).read()
        return JSONObject().put("settings", JSONArray(box.settings.filter { now[it.name] != null }.map {
            JSONObject().put("name", it.name).put("label", it.label).put("value", now[it.name]).put("can_be", it.values)
        }))
    }

    private suspend fun setting(name: String, raw: String): Outcome {
        val access = AgentSettings(app)
        val now = access.read()
        val spec = box.settings.firstOrNull { it.name == name.lowercase().replace(' ', '_') && now[it.name] != null }
            ?: throw ToolFailure("There is no setting $name. There are: ${box.settings.filter { now[it.name] != null }.joinToString { it.name }}.")
        val value = access.checked(spec, raw)
        val before = now.getValue(spec.name)!!
        if (before == value) return done(told = JSONObject().put("done", true).put("note", "It was set to this already."))
        access.set(spec.name, value)
        fun shown(text: String) = if (spec.name == "translation_language") languageName(text) else text
        return done("${spec.label}: ${shown(value)}, was ${shown(before)}") { access.set(spec.name, before) }
    }

    // Folders

    private suspend fun folderPicture(given: Map<String, Any>): Outcome {
        val folder = folder(given.text("folder")!!)
        val before = kept(folder)
        if (given["remove"] == true) {
            if (before == null) throw ToolFailure("This folder has no picture.")
            app.folders.setPicture(folder.id, null)
            return done("Removed the picture of “${folder.name}”") { app.folders.setPicture(folder.id, before) }
        }
        val next = picture(given)
        app.folders.setPicture(folder.id, next.data)
        return pictured("New picture for “${folder.name}”", next) { app.folders.setPicture(folder.id, before) }
    }

    private fun validName(name: String) { if (!validGroupTitle(name)) throw ToolFailure("A name has 1 to 80 letters.") }

    private suspend fun create(name: String, chats: Collection<String>, parent: String? = null): String {
        val before = base.items.map { it.id }.toSet()
        folders { listOf(folderAction("create", name = name, chats = chats, parent = parent)) }
        return base.items.first { it.id !in before }.id
    }

    private fun nested() { if (!nestedFolders()) throw ToolFailure("Folders can’t be inside folders here yet.") }

    private suspend fun folderCreate(name: String, chats: List<String>, into: ChatFolder?): Outcome {
        validName(name)
        if (into != null) nested()
        if (base.items.any { it.name.equals(name, true) }) throw ToolFailure("There is a folder $name already. Every name can be there only once, also in different folders.")
        val id = create(name, chats, into?.id)
        return done("Created the folder “$name”" + (if (into == null) "" else " in “${into.name}”") + if (chats.isEmpty()) "" else " with ${several(chats)}") { folders { listOf(folderAction("delete", id)) } }
    }

    private suspend fun folderRename(folder: ChatFolder, name: String): Outcome {
        validName(name)
        folders { listOf(folderAction("rename", folder.id, name = name)) }
        return done("Renamed “${folder.name}” to “$name”") { folders { listOf(folderAction("rename", folder.id, name = folder.name)) } }
    }

    private suspend fun folderChats(folder: ChatFolder, add: List<String>, remove: List<String>): Outcome {
        val more = add.filterNot { it in folder.chats }
        val less = remove.filter { it in folder.chats }
        if (more.isEmpty() && less.isEmpty()) return done(told = JSONObject().put("done", true).put("note", "Nothing had to change."))
        fun edit(more: List<String>, less: List<String>) = listOfNotNull(
            more.takeIf { it.isNotEmpty() }?.let { folderAction("add", folder.id, it) },
            less.takeIf { it.isNotEmpty() }?.let { folderAction("remove", folder.id, it) })
        folders { edit(more, less) }
        val line = listOfNotNull(more.takeIf { it.isNotEmpty() }?.let { "Added ${several(it)} to “${folder.name}”" },
            less.takeIf { it.isNotEmpty() }?.let { "Took ${several(it)} out of “${folder.name}”" }).joinToString(". ")
        return done(line) { folders { edit(less, more) } }
    }

    /** Many folders and chats at once: one card with all of it, one Undo. */
    @Suppress("UNCHECKED_CAST")
    private suspend fun folderPlan(given: Map<String, Any>): Prepared {
        val before = app.folders.state ?: throw ToolFailure("Folders aren’t available right now.")
        val asked = (given.getValue("folders") as List<PlannedFolder>).map { one -> PlannedFolder(one.name, one.parent, one.chats.map(refs::chatOf).onEach(::row)) }
        val plan = FolderPlan(before, asked, given["move"] == true, ::folder)
        if (plan.empty) throw ToolFailure("Nothing would change: all of this is so already.")
        val chats = plan.chats
        val sorted = if (chats.isEmpty()) "" else if (chats.size == 1) "1 chat" else "${chats.size} chats"
        val made = when (plan.made) { 0 -> ""; 1 -> "1 new folder"; else -> "${plan.made} new folders" }
        val left = plan.leave.values.flatten().toSet()
        val widened = plan.steps.filter { it.folder != null }.flatMap { opened(it.folder!!, it.add) }.distinct()
        val detail = listOfNotNull(
            left.takeIf { it.isNotEmpty() }?.let { gone -> (if (gone.size == 1) "1 chat leaves" else "${gone.size} chats leave") + " the folders they are in now: " +
                plan.leave.keys.mapNotNull { before.named(it)?.name }.joinToString() + "." },
            widened.takeIf { it.isNotEmpty() }?.let { (if (blind) "If you let me read chats again, I could then also read: " else "I may read some of these folders, so I could then also read: ") + it.joinToString(transform = ::title) + "." },
        ).joinToString("\n")
        val title = when {
            sorted.isEmpty() -> "Arrange your folders like this?"
            made.isEmpty() -> "Sort $sorted like this?"
            else -> "Sort $sorted, with $made?"
        }
        return Prepared(title, detail, "Do it", always = false, rows = plan.rows(::title)) {
            fun way(now: Folders) = plan.back(now) { it in this.chats || shut(it) }
            suspend fun back() { if (way(base).isNotEmpty()) folders(plan.fresh) { now -> way(now).ifEmpty { throw ToolFailure("The folders changed.") } } }
            if (app.folders.state?.revision != before.revision) throw ToolFailure("The folders changed meanwhile. Look at them again and make a new plan.")
            try { plan.run { actions -> folders(plan.fresh, actions); base } }
            catch (failure: Exception) {
                val whole = runCatching { app.folders.load(); back() }.isSuccess
                throw ToolFailure((failure as? ToolFailure)?.message.orEmpty() + if (whole) " Nothing was changed." else " A part of the plan was done and stays. Tell the person, and look at the folders again.")
            }
            done(if (sorted.isEmpty()) "Arranged your folders" + (if (made.isEmpty()) "" else ", with $made") else "Sorted $sorted" + (if (made.isEmpty()) "" else " and made $made")) { back() }
        }
    }

    private suspend fun folderMove(given: Map<String, Any>): Outcome {
        val folder = folder(given.text("folder")!!)
        val place = (given["place"] as Int?)?.minus(1)
        val into = given.text("in")?.let(::folder)
        if (into == null && given["top"] != true && place == null) throw ToolFailure("Give in, top or place.")
        if (!nestedFolders()) { if (into != null) nested(); return folderMove(folder, place ?: throw ToolFailure("Give place.")) }
        val parent = into?.id ?: if (given["top"] == true) null else folder.parent
        if (parent != null && parent in base.within(folder.id)) throw ToolFailure("A folder can’t go into itself or a folder inside it.")
        val old = base.inside(folder.parent).indexOfFirst { it.id == folder.id }
        if (parent == folder.parent && (place == null || place == old)) return done(told = JSONObject().put("done", true).put("note", "It is there already."))
        folders { listOf(placeFolder(folder.id, parent, place)) }
        val line = when {
            parent == folder.parent -> "Moved “${folder.name}” to place ${base.inside(parent).indexOfFirst { it.id == folder.id } + 1}"
            into != null -> "Moved “${folder.name}” into “${into.name}”"
            else -> "Moved “${folder.name}” out of “${base.named(folder.parent)?.name.orEmpty()}”"
        }
        return done(line) { folders { listOf(placeFolder(folder.id, folder.parent, old, folder.tab)) } }
    }

    private suspend fun folderMove(folder: ChatFolder, place: Int): Outcome {
        val before = base.items.indexOfFirst { it.id == folder.id }
        val to = place.coerceIn(0, base.items.lastIndex)
        if (to == before) return done(told = JSONObject().put("done", true).put("note", "It is there already."))
        folders { listOf(folderAction("move", folder.id, index = to)) }
        return done("Moved “${folder.name}” to place ${to + 1}") { folders { listOf(folderAction("move", folder.id, index = before)) } }
    }

    private suspend fun folderDelete(folder: ChatFolder): Outcome {
        val place = base.items.indexOfFirst { it.id == folder.id }
        val picture = kept(folder)
        folders { listOf(folderAction("delete", folder.id)) }
        if (nestedFolders()) return done("Deleted the folder “${folder.name}”. What was in it is still here.") { folders { listOf(folderAction("restore", folder.id)) } }
        return done("Deleted the folder “${folder.name}”. Its chats are still here.") {
            val id = create(folder.name, folder.chats)
            if (place in 0..<base.items.lastIndex) folders { listOf(folderAction("move", id, index = place)) }
            picture?.let { app.folders.setPicture(id, it) }
        }
    }

    // Chats

    private suspend fun chatChange(given: Map<String, Any>): Outcome {
        val chats = given.chats("chats")!!
        if (chats.isEmpty() || chats.size > 500) throw ToolFailure("Give 1 to 500 chats.")
        val lines = mutableListOf<String>()
        val back = mutableListOf<suspend () -> Unit>()
        val skipped = mutableListOf<String>()
        val library = app.library
        if (!library.loaded) throw ToolFailure("The app isn’t ready.")
        val pinned = given["pinned"] as Boolean?
        val archived = given["archived"] as Boolean?
        val unread = given["unread"] as Boolean?
        fun ids(refs: Collection<String>) = refs.map(::localChatId).toSet()
        if (pinned != null) {
            val before = library.state.pins
            val changed = chats.filter { (localChatId(it) in before) != pinned }
            if (changed.isNotEmpty()) {
                library.update(library.state.batch(ids(changed), pin = pinned))
                lines += (if (pinned) "Pinned " else "Unpinned ") + several(changed)
                back += {
                    val moved = ids(changed)
                    // As they stood before, among those the person has pinned since.
                    library.update(if (pinned) library.state.batch(moved, pin = false) else library.state.copy(
                        pins = before.filter { it in moved || it in library.state.pins } + library.state.pins.filterNot { it in before }))
                }
            }
        }
        if (archived != null) {
            val changed = chats.filter { (localChatId(it) in library.state.archived) != archived }
            if (changed.isNotEmpty()) {
                library.update(library.state.batch(ids(changed), archive = archived))
                lines += (if (archived) "Archived " else "Took out of the archive: ") + several(changed)
                back += { library.update(library.state.batch(ids(changed), archive = !archived)) }
            }
        }
        if (unread == true) {
            val changed = chats.filter { !row(it).optBoolean("unread") && localChatId(it) !in library.state.reminders }
            changed.forEach { library.update(library.state.remind(localChatId(it))) }
            if (changed.isNotEmpty()) {
                lines += "Marked ${several(changed)} as unread"
                back += { changed.map(::localChatId).filter { it in library.state.reminders }.forEach { library.update(library.state.remind(it)) } }
            }
        } else if (unread == false) {
            val changed = mutableListOf<String>()
            for (chat in chats) {
                val id = localChatId(chat)
                val row = row(chat)
                val count = row.optInt("unread_count")
                if (count == 0 && id !in library.state.reminders) continue
                if (count > 0) {
                    if (group(chat)) markGroupRead(chat.removePrefix("group:"), row.string("latest_history_id"))
                    else assistantCall("mark_read", JSONObject().put("conversation_id", chat))
                    MessageNotifications.withdraw(app.context, chat)
                }
                if (id in library.state.reminders) library.update(library.state.remind(id))
                changed += chat
            }
            if (changed.isNotEmpty()) {
                lines += "Marked ${several(changed)} as read"
                back += { changed.map(::localChatId).filterNot { it in library.state.reminders }.forEach { library.update(library.state.remind(it)) } }
            }
        }
        /** A switch each chat has in the library. [now]: null where there is none. */
        suspend fun switch(field: String, off: String, on: String, now: suspend (String) -> Boolean?, set: suspend (String, Boolean) -> Unit) {
            val wanted = given[field] as Boolean? ?: return
            val changed = mutableListOf<String>()
            for (chat in chats) when (now(chat)) {
                null -> skipped += "${refs.chat(chat)} can’t have $field changed"
                wanted -> Unit
                else -> { set(chat, wanted); changed += chat }
            }
            if (changed.isEmpty()) return
            lines += (if (wanted) on else off).replace("%", several(changed))
            back += { changed.forEach { set(it, !wanted) } }
        }
        val hours = (given["mute_hours"] as Int?)?.takeIf { given["muted"] != false }
        if (hours != null || given["muted"] != null) {
            val on = hours != null || given["muted"] == true
            val until = hours?.let { System.currentTimeMillis() + it * 3_600_000L }
            val changed = mutableListOf<Pair<String, Hush>>()
            for (chat in chats) {
                val row = row(chat)
                // The older chats of linked apps come without it.
                val was = Hush(if (!row.has("muted") && isAppRef(chat)) looked(chat) else row)
                if (!row.has("muted") && !isAppRef(chat)) skipped += "${refs.chat(chat)} is a group, and groups can’t be muted here yet"
                else if (was.muted != on || on && (!was.itself || was.itselfUntil != until)) {
                    changed += chat to was
                    if (on) MuteTimes.mute(chat, until) else MuteTimes.unmute(chat)
                }
            }
            if (changed.isNotEmpty()) {
                lines += if (!on) "Notifications on for ${several(changed.map { it.first })}"
                    else "Muted ${several(changed.map { it.first })}" + when (hours) { null -> ""; 1 -> " for 1 hour"; else -> " for $hours hours" }
                back += { changed.forEach { (chat, was) -> MuteTimes.restore(chat, was) } }
            }
        }
        // Undo doesn't turn it on again where the app wants no AI by now. The rest is undone there all the same.
        switch("translated", "Stopped translating %", "Translating %", { chat ->
            if (group(chat) || !Translation.offered) null
            else chatTranslate(snapshotOf("conversation_preview", JSONObject().put("conversation_id", chat), assistant = true))?.takeUnless(::closed)?.optBoolean("on") }) { chat, on -> if (!on || !shut(chat)) Translation.chat(chat, on) }
        switch("accept_files", "Files from % wait for your OK", "Saving files from % without asking", { chat ->
            if (group(chat) || isAppRef(chat)) null else details(chat).optJSONObject("auto_accept")?.takeIf { it.optBoolean("available") }?.optBoolean("enabled") }) { chat, on ->
            assistantCall("set_auto_accept", JSONObject().put("conversation_id", chat).put("enabled", on)) }
        val told = JSONObject().put("done", lines.isNotEmpty()).apply {
            if (lines.isEmpty() && skipped.isEmpty()) put("note", "Nothing had to change.")
            if (skipped.isNotEmpty()) put("not_possible", JSONArray(skipped))
        }
        return if (lines.isEmpty()) done(told = told) else done(lines.joinToString(". "), told) { back.asReversed().forEach { it() } }
    }

    private suspend fun details(chat: String) = snapshotOf("details", JSONObject().put("conversation_id", chat), assistant = true)
        ?: throw ToolFailure("The details of this chat aren’t available.")

    private suspend fun looked(chat: String) = snapshotOf("conversation_preview", JSONObject().put("conversation_id", chat), assistant = true)
        ?: throw ToolFailure("This chat isn’t available now.")

    private suspend fun linkedFacts(chat: String): JSONObject {
        val data = looked(chat)
        val id = localChatId(chat)
        return JSONObject().put("type", if (together(chat)) "group" else "chat").put("tab", tabOf(row(chat)))
            .put("muted", data.optBoolean("muted")).put("pinned", id in app.library.state.pins).put("archived", id in app.library.state.archived)
            .apply { if (data.optInt("member_count") > 0) put("member_count", data.optInt("member_count")) }
            .put("actions", JSONArray(listOf("delete_history")))
    }

    private val offered = setOf("delete_history", "remove_friend", "block", "unblock", "cancel_request")
    private fun actions(details: JSONObject) = details.entries("actions").filter { it.string("action") in offered }

    private suspend fun facts(chat: String): JSONObject {
        if (group(chat)) throw ToolFailure("This is a group. Use group_facts.")
        if (isAppRef(chat)) return linkedFacts(chat)
        val data = details(chat)
        val row = row(chat)
        val id = localChatId(chat)
        return JSONObject().put("type", "friend").put("can_be_called", callablePeer(row))
            .put("muted", row.optBoolean("muted")).put("pinned", id in app.library.state.pins).put("archived", id in app.library.state.archived)
            .put("saves_files_without_asking", data.optJSONObject("auto_accept")?.optBoolean("enabled") == true)
            .put("connection", (data.optJSONObject("route") ?: row.optJSONObject("route"))?.string("label").orEmpty().ifBlank { "not connected now" })
            .put("actions", JSONArray(actions(data).map { it.string("action") }))
    }

    private suspend fun chatAction(chat: String, name: String): Prepared {
        if (group(chat)) throw ToolFailure("This is a group. Use group_facts.")
        if (isAppRef(chat)) {
            if (name != "delete_history") throw ToolFailure("There is no action $name. There are: delete_history.")
            return Prepared("Delete the chat ${quoted(chat)}?", "Its messages will be deleted here. The chat comes back when someone writes in it again.", "Delete", always = false) {
                val line = "Deleted the chat ${quoted(chat)}"
                assistantCall("delete_history", JSONObject().put("conversation_id", chat))
                MessageNotifications.withdraw(app.context, chat)
                done(line)
            }
        }
        val data = details(chat)
        val action = actions(data).firstOrNull { it.string("action") == name || it.string("label").equals(name, true) }
            ?: throw ToolFailure("There is no action $name. There are: ${actions(data).joinToString { it.string("action") }}.")
        val confirm = action.optJSONObject("confirm")
        // Some labels end with the first name already.
        val label = action.string("label")
        val first = title(chat).trim().substringBefore(' ')
        val what = if (first.isNotEmpty() && label.endsWith(" $first")) label.removeSuffix(first) + title(chat) else "$label: ${title(chat)}"
        return Prepared(confirm?.string("title").orEmpty().ifBlank { "$what?" }, confirm?.string("body").orEmpty(),
            confirm?.string("confirm_label").orEmpty().ifBlank { action.string("label") }, always = false) {
            if (actions(details(chat)).none { it.string("action") == action.string("action") }) throw ToolFailure("This isn’t possible any more.")
            val kind = action.string("action")
            assistantCall(kind, contactActionFields(chat, action, false) ?: throw ToolFailure("This isn’t possible."))
            if (kind in setOf("block", "remove_friend")) MessageNotifications.withdraw(app.context, chat)
            done(what)
        }
    }

    private fun draft(chat: String, text: String): Outcome {
        val library = app.library
        val key = localChatId(chat)
        if (!library.loaded) throw ToolFailure("The app isn’t ready.")
        if (key in library.state.drafts) throw ToolFailure("The person has an unsent text in this chat. It stays as it is.")
        sendable(text)
        val draft = Draft(text)
        library.update(library.state.edit(key, draft))
        return done("Draft in ${quoted(chat)}: ${short(text)}") {
            // Not if the person has gone on writing.
            check(library.state.drafts[key]?.token == draft.token) { "The draft was changed." }
            library.update(library.state.edit(key, Draft()))
        }
    }

    private suspend fun visible(on: Boolean): Outcome {
        fun kind(on: Boolean) = if (on) "start_visibility" else "stop_visibility"
        if (!nearbyAction(snapshotOf("nearby"), kind(on))) throw ToolFailure(if (on) "The person is visible already, or this phone can’t make them visible now. Offer to open the page for adding friends."
            else "The person isn’t visible nearby.")
        assistantCall(kind(on))
        return done(if (on) "People nearby can find you for 5 minutes" else "People nearby can’t find you any more") { assistantCall(kind(!on)) }
    }

    private suspend fun deviceName(name: String): Outcome {
        val rows = snapshotOf("profile")?.optJSONObject("devices")?.entries("rows").orEmpty()
        val own = rows.firstOrNull { it.optBoolean("this_computer") && it.optJSONObject("rename") != null } ?: throw ToolFailure("This device can’t be renamed.")
        if (name.toByteArray().size > own.getJSONObject("rename").optInt("max_bytes", 64).coerceIn(1, 256)) throw ToolFailure("This name is too long.")
        assistantCall("rename_device", JSONObject().put("name", name))
        val before = own.string("name")
        return done("This device is now called “$name”", undo = if (before.isBlank()) null else ({ assistantCall("rename_device", JSONObject().put("name", before)) }))
    }

    private fun page(given: Map<String, Any>): Outcome {
        val name = given.text("page")!!
        val chat = given.text("chat")?.let(refs::chatOf)?.also(::row)
        if (name.startsWith("chat") && name != "chats" && chat == null) throw ToolFailure("Give the chat.")
        val folder = given.text("folder")?.let(::folder)?.id
        if (name == "folder" && folder == null) throw ToolFailure("Give the folder.")
        val go = app.open
        return Outcome(JSONObject().put("opens_after_your_answer", true), open = { go(AgentPage(name, chat, folder, given.text("words"))) })
    }

    private fun call(chat: String): Outcome {
        val row = row(chat)
        val client = BackgroundCalls.client
        if (group(chat) || !callablePeer(row) || client == null) throw ToolFailure("This chat can’t be called from here. Offer to open it.")
        if (inCall) throw ToolFailure("The person is in a call already.")
        val go = app.open
        return Outcome(JSONObject().put("opens_after_your_answer", true).put("note", "The person starts the call with one tap."), open = {
            go(AgentPage("chat", chat))
            client.confirm = DialRequest(chat, row.string("title"))
        })
    }

    // Messages. Each shows a card first.

    private fun sendable(text: String) {
        if (text.isBlank() || '\u0000' in text) throw ToolFailure("The message is empty.")
        if (text.toByteArray().size > GROUP_BYTES) throw ToolFailure("The message is too long.")
        val key = Translation.secret
        if ("sk-or-v1-" in text || key.isNotEmpty() && key in text) throw ToolFailure("The message contains a key.")
    }

    private suspend fun send(chat: String, draft: Draft) {
        row(chat)
        if (isAppRef(chat) && !row(chat).optBoolean("can_send")) throw ToolFailure("Nothing can be sent to this chat now.")
        if (!group(chat)) { assistantCall("send_message", draft.fields(chat)); return }
        val id = chat.removePrefix("group:")
        if (!canSendGroup(snapshotOf("group_conversation", JSONObject().put("group_id", id), assistant = true))) throw ToolFailure("Nothing can be sent to this group now.")
        assistantCall("send_group_message", groupMessage(id, draft))
    }

    private suspend fun message(given: Map<String, Any>): Prepared {
        val chat = given.chat()
        val text = given.text("text")!!
        sendable(text)
        val answers = given.text("answers")?.let { item(it) }
        if (answers != null && answers.first != chat) throw ToolFailure("This message is in another chat.")
        val draft = Draft(text).let { answers?.second?.let { item -> it.replyingTo(replyExcerpt(item), item.string("item_id")) } ?: it }
        return Prepared("Send to ${title(chat)}?", text, "Send", always = lasting(chat), to = listOf(chat)) {
            send(chat, draft)
            done("Sent to ${quoted(chat)}: ${short(text)}")
        }
    }

    private suspend fun forward(given: Map<String, Any>): Prepared {
        val (_, item) = item(given.text("message")!!)
        val to = given.chat("to")
        val text = copyText(item)
        if (text.isBlank()) throw ToolFailure("Only messages with text can be forwarded from here. Offer to open the chat.")
        sendable(text)
        return Prepared("Forward to ${title(to)}?", covered(item), "Forward", always = lasting(to), to = listOf(to)) {
            send(to, Draft(text))
            done("Forwarded to ${quoted(to)}: ${short(covered(item))}")
        }
    }

    private suspend fun react(given: Map<String, Any>): Prepared {
        val (chat, id) = refs.messageOf(given.text("message")!!)
        row(chat)
        val snapshot = chatSnapshot(chat)
        val item = findMessage(items(chat, snapshot), id)
        if (isAppRef(chat) && snapshot?.strings("features")?.contains("react") != true)
            throw ToolFailure("This chat doesn’t support reactions.")
        if (!canReactTo(item)) throw ToolFailure("This message can’t take a reaction.")
        val emoji = given.text("emoji").orEmpty()
        val choices = reactionsIn(chat, snapshot)
        val local = choices.local
        if (emoji.isNotEmpty() && choices.allowed?.contains(emoji) == false) throw ToolFailure("This emoji isn’t available in this chat.")
        val said = short(covered(item).ifBlank { "a file" })
        val where = if (local) " · Only on this device" else ""
        return Prepared(if (emoji.isEmpty()) "Take back your reaction?" else "React with $emoji?", "${title(chat)}: $said$where", if (emoji.isEmpty()) "Take back" else "React", always = lasting(chat), to = listOf(chat)) {
            assistantCall("react", JSONObject().put("conversation_id", chat).put("item_id", id).put("emoji", emoji).apply {
                if (local) put("local", true)
            })
            done(if (emoji.isEmpty()) "Took back your reaction in ${quoted(chat)}$where" else "$emoji on “$said” in ${quoted(chat)}$where")
        }
    }

    private suspend fun edit(given: Map<String, Any>): Prepared {
        val (chat, item) = item(given.text("message")!!)
        val text = given.text("text")!!
        sendable(text)
        if (item.entries("actions").none { it.string("action") == "edit_message" && messageCommand(item, it) != null }) throw ToolFailure("This message can’t be changed any more.")
        if (copyText(item).let { told(item, it) != it }) throw ToolFailure("This message has hidden words that you don’t see, so you can’t change it. Offer to open the chat.")
        val question = item.entries("actions").firstOrNull { it.string("action") == "edit_message" }?.optJSONObject("confirm")
        val both = "Now: ${short(covered(item), 300)}\n\nNew: $text"
        return Prepared("Change this message to ${title(chat)}?", if (question == null) both else "${question.string("body")}\n\n$both",
            question?.string("confirm_label").orEmpty().ifBlank { "Change" }, always = question == null && lasting(chat), to = listOf(chat)) {
            assistantCall("edit_message", JSONObject().put("conversation_id", chat).put("item_id", item.string("item_id")).put("text", text))
            done("Changed a message to ${quoted(chat)}: ${short(text)}")
        }
    }

    private suspend fun deleteMessage(given: Map<String, Any>): Prepared {
        val (chat, item) = item(given.text("message")!!)
        if (group(chat)) throw ToolFailure("In a group a message can only be taken back, where read_chat lists it.")
        if (!canDeleteHere(item)) throw ToolFailure("This message can’t be deleted now.")
        return Prepared("Delete this message for you?", "${title(chat)}: ${short(covered(item).ifBlank { item.optJSONObject("file")?.string("name").orEmpty() }, 300)}${afterDeleting(listOf(item))?.let { "\n\n$it" }.orEmpty()}", "Delete", always = lasting(chat)) {
            assistantCall("delete_message_here", JSONObject().put("conversation_id", chat).put("item_id", item.string("item_id")))
            done("Deleted a message from ${quoted(chat)} for you")
        }
    }

    private suspend fun messageAction(given: Map<String, Any>): Prepared {
        val (chat, item) = item(given.text("message")!!)
        val name = given.text("action")!!
        val action = commands(item).firstOrNull { it.string("action") == name || it.string("label").equals(name, true) }
            ?: throw ToolFailure("There is no action $name. There are: ${commands(item).joinToString { it.string("action") }.ifEmpty { "none" }}.")
        val command = messageCommand(item, action)!!
        val everybody = command.name == "recall_message"
        val label = if (everybody) "Delete for everyone" else action.string("label")
        val about = short(covered(item).ifBlank { item.optJSONObject("file")?.string("name").orEmpty() }, 300)
        return Prepared("$label?", "${title(chat)}: $about", if (everybody) "Delete" else label, always = !everybody && lasting(chat), to = listOf(chat)) {
            val live = items(chat).firstOrNull { it.string("item_id") == item.string("item_id") }
            if (live == null || commands(live).none { messageCommand(live, it) == command }) throw ToolFailure("This isn’t possible any more.")
            assistantCall(command.name, command.arguments().apply { if (everybody || group(chat)) put("conversation_id", chat) })
            done("$label: ${short(about)}")
        }
    }

    // Groups, friends, the person

    private fun friendly(chats: List<String>) = chats.joinToString { title(it) }

    private fun groupCreate(name: String, chats: List<String>): Prepared {
        validName(name)
        if (chats.size < 2 || chats.any { !callablePeer(row(it)) }) throw ToolFailure("A group needs at least two friends. Groups can’t be invited.")
        return Prepared("Create the group “$name”?", "Invites ${friendly(chats)}", "Create", to = chats) {
            val fields = withContext(Dispatchers.Default) { groupCreation(name, chats, FriendsHost.list.value, UUID.randomUUID().toString()) }
            assistantCall("create_group", fields)
            done("Created the group “$name” and invited ${friendly(chats)}")
        }
    }

    private suspend fun groupView(chat: String): JSONObject {
        if (isAppRef(chat)) throw ToolFailure("Use chat_facts for this chat. Its name, picture and people can’t be changed here.")
        if (!group(chat)) throw ToolFailure("This is a chat with one friend, not a group.")
        return snapshotOf("group_conversation", JSONObject().put("group_id", chat.removePrefix("group:")), assistant = true) ?: throw ToolFailure("This group isn’t available.")
    }

    private suspend fun groupFacts(chat: String): JSONObject {
        val data = groupView(chat)
        val features = if ("groups.change" in FriendsHost.helperCapabilities() && data.has("features")) data.strings("features") else emptyList()
        return JSONObject().put("state", data.string("state")).put("made_by_the_person", data.optBoolean("is_creator"))
            .put("can_be_changed", JSONArray(features.filter { it in setOf("rename", "picture") })).apply {
                val people = data.entries("members")
                put("member_count", data.optInt("member_count", people.size))
                if (named(chat)) {
                    revealed = true
                    put("name", title(chat)).put("members", JSONArray(people.map { if (it.optBoolean("self")) "the person" else if (blockedIn(chat, it.string("conversation_id"), chats, asked)) MEMBER else it.string("name").ifBlank { MEMBER } }))
                } else put("note", "Names are missing because you may not read this chat.")
            }
    }

    private suspend fun prepareTags(given: Map<String, Any>): Prepared {
        val chat = given.chat()
        fun targetAllowed() = !isLinkedRef(chat) && !chat.startsWith("contact:") && !blocked(chat) &&
            (clearly(listOf(chat)) || !blind && (named(chat) || chat in session.initial || chat in once.chats))
        if (!targetAllowed()) {
            throw ToolFailure("This chat isn’t available for tag changes in the Assistant.")
        }
        val action = given.text("action")!!
        val tag = given.text("tag")
        if (action == "clear" && tag != null || action != "clear" &&
            (tag == null || !validGroupTitle(tag) || !standsIn(plain(words), plain(tag)))) {
            throw ToolFailure("Use the exact tag the person named, or clear without a tag name.")
        }

        val owner = agent
        val store = app.tags ?: throw ToolFailure("Tags are unavailable now.")
        val connection = FriendsHost.connectionGeneration.value
        val targetTitle = quoted(chat)
        fun checkScope() {
            if (session.account.isBlank() || owner != session.active || Ability.SORT in off || AppLock.locked ||
                app.tags !== store || !FriendsHost.agreed("chat.tags") || !targetAllowed() ||
                FriendsHost.list.value?.optJSONObject("footer")?.string("friends_id") != session.account ||
                FriendsHost.connectionGeneration.value != connection ||
                chat !in app.chats || blocked(chat) || quoted(chat) != targetTitle) {
                throw ToolFailure("The account, Assistant, or chat changed. Review the tag change again.")
            }
        }

        checkScope()
        // The native approval surface uses the same profile-local data as the manual Tags editor.
        val snapshot = store.refresh()
        checkScope()
        val current = snapshot.tags.filter { chat in it.chats }
        val match = snapshot.tags.firstOrNull { it.name == tag } ?: tag?.let { typed ->
            // ASCII case is shared by Core's tag key and the native client. Keep other spellings exact.
            if (typed.all { it.code < 128 }) snapshot.tags.singleOrNull {
                it.name.all { char -> char.code < 128 } && it.name.equals(typed, ignoreCase = true)
            } else null
        }
        val displayTag = match?.name ?: tag
        val removals = when (action) {
            "clear" -> current
            "set" -> current.filter { it != match }
            "remove" -> current.filter { it == match }
            else -> emptyList()
        }
        val targets = JSONArray().put(chat)
        val edits = buildList {
            for (entry in removals) {
                add(JSONObject().put("op", "remove").put("tag_id", entry.id).put("chat_ids", targets))
            }
            if ((action == "add" || action == "set") && (match == null || match !in current)) {
                add(JSONObject().put("chat_ids", targets).apply {
                    if (match == null) put("op", "create").put("name", tag)
                    else put("op", "add").put("tag_id", match.id)
                })
            }
        }
        val title = when (action) {
            "add" -> "Add the tag “$displayTag” to $targetTitle?"
            "remove" -> "Remove the tag “$displayTag” from $targetTitle?"
            "set" -> "Keep only the tag “$displayTag” on $targetTitle?"
            else -> "Clear tags from $targetTitle?"
        }
        val removed = removals.joinToString { "“${it.name}”" }
        val detail = when {
            edits.isEmpty() -> "There are no changes to your tags."
            removed.isNotEmpty() -> "Remove: $removed"
            else -> "This changes your private tags."
        }
        return Prepared(title, detail, "Apply", always = false) {
            checkScope()
            if (edits.isEmpty()) return@Prepared done("No tags needed changing for $targetTitle")
            if (edits.size > 64) throw ToolFailure("Open Tags in the chat to make this change.")
            try {
                store.apply(snapshot.revision, edits, ::checkScope)
            } catch (error: FriendsException) {
                if (error.code == "stale") throw ToolFailure("Tags changed. Review the tag change again.")
                throw ToolFailure("Open Tags in the chat to complete this change.")
            }
            done("Updated tags for $targetTitle")
        }
    }

    private suspend fun changeable(chat: String, what: String) {
        val data = groupView(chat)
        if (!data.has("features") || what !in data.strings("features")) throw ToolFailure("The person can’t change this in this group.")
    }

    private suspend fun groupRename(chat: String, name: String): Prepared {
        validName(name)
        changeable(chat, "rename")
        return Prepared("Rename “${title(chat)}” to “$name”?", "Everybody in the group sees the new name.", "Rename", to = listOf(chat)) {
            val before = title(chat)
            suspend fun rename(to: String) = assistantCall("change_group", JSONObject().put("group_id", chat.removePrefix("group:")).put("title", to))
            rename(name)
            done("Renamed the group “$before” to “$name”") { rename(before) }
        }
    }

    private suspend fun groupPicture(given: Map<String, Any>): Prepared {
        val chat = given.chat()
        changeable(chat, "picture")
        val next = picture(given)
        return Prepared("Change the picture of “${title(chat)}”?", "Everybody in the group sees the new picture.", "Change", to = listOf(chat)) {
            assistantCall("change_group", JSONObject().put("group_id", chat.removePrefix("group:")).put("picture", next.data))
            pictured("New picture for the group ${quoted(chat)}", next)
        }
    }

    private suspend fun groupAnswer(chat: String, join: Boolean): Prepared {
        if (groupView(chat).string("state") != "invited") throw ToolFailure("There is no open invitation to this group.")
        return Prepared(if (join) "Join “${title(chat)}”?" else "Decline the invitation to “${title(chat)}”?", if (join) "Everybody in the group can write to you there." else "",
            if (join) "Join" else "Decline", to = listOf(chat)) {
            assistantCall(if (join) "accept_group" else "decline_group", JSONObject().put("group_id", chat.removePrefix("group:")))
            done(if (join) "Joined ${quoted(chat)}" else "Declined the invitation to ${quoted(chat)}")
        }
    }

    private fun friendAdd(raw: String): Prepared {
        // Only an ID the person wrote. One from a page or a chat could be anybody's.
        val written = writtenId(words, raw) ?: throw ToolFailure("The person has to write this ID themselves, whole and with hyphens. Give it exactly as they wrote it.")
        val id = written.id
        return Prepared("Send a friend request to $id?", "They see your name and picture.", "Send request", always = written.exact) {
            assistantCall("add_by_id", JSONObject().put("friends_id", id))
            done("Sent a friend request to $id")
        }
    }

    private fun waiting() = FriendsHost.list.value?.entries("rows").orEmpty().filter { incomingRequest(it) && !isAppRequest(it.string("conversation_id")) }

    private fun requests(): JSONObject {
        revealed = true
        return JSONObject().put("requests", JSONArray(waiting().map { row ->
            val id = row.string("conversation_id")
            session.requests[id] = row.string("title")
            JSONObject().put("chat", refs.chat(id)).put("name", row.string("title")).put("asked", row.string("time_label"))
        }))
    }

    private fun friendAnswer(id: String, accept: Boolean): Prepared {
        val row = waiting().firstOrNull { it.string("conversation_id") == id } ?: throw ToolFailure("There is no friend request from this person. Use friend_requests.")
        val name = row.string("title")
        val twice = waiting().count { it.string("title").trim().equals(name.trim(), ignoreCase = true) } > 1
        val kind = if (accept) "accept_request" else "decline_request"
        return Prepared(if (accept) "Accept the friend request from $name?" else "Decline the friend request from $name?",
            listOfNotNull(if (accept) "They can then write to you and call you." else null, if (twice) "Asked: ${row.string("time_label")}" else null).joinToString("\n"),
            if (accept) "Accept" else "Decline", to = listOf(id)) {
            assistantCall(kind, JSONObject().put("conversation_id", id))
            MessageNotifications.withdraw(app.context, id)
            done(if (accept) "$name is now your friend" else "Declined the friend request from $name")
        }
    }

    private fun myName(name: String): Prepared {
        if (name.codePointCount(0, name.length) !in 1..40) throw ToolFailure("A name has 1 to 40 letters.")
        return Prepared("Change your name to “$name”?", "Your friends see it.", "Change") {
            val before = snapshotOf("profile")?.optJSONObject("name")?.string("value").orEmpty()
            assistantCall("set_name", JSONObject().put("name", name))
            done("Your name is now “$name”", undo = if (before.isBlank()) null else ({ assistantCall("set_name", JSONObject().put("name", before)) }))
        }
    }

    private suspend fun myPicture(given: Map<String, Any>): Prepared {
        val next = picture(given)
        return Prepared("Change your picture?", "Your friends see it.", "Change") {
            assistantCall("set_picture", JSONObject().put("picture", next.data))
            pictured("You have a new picture", next)
        }
    }

    private suspend fun update(): JSONObject {
        Updates.checkNow()
        val state = Updates.state.value
        return JSONObject().put("installed_build", BuildConfig.VERSION_CODE).put("result", state.message).apply {
            state.release?.let { put("newest_build", it.build).put("note", "Offer to open the page updates, where the person installs it.") }
        }
    }
}
