package org.telegram.friends

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Rect
import android.util.Base64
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
    val context: Context, val style: Appearance, val folders: FolderStore, val library: ChatLibrary,
    /** All chats but those of linked apps and feedback channels, also groups the person is invited to. */
    val chats: Map<String, JSONObject>, val open: (AgentPage) -> Unit, val feedback: (String) -> Unit,
)

/** A view's present state. This changes nothing in the account, not even what is unread. */
internal suspend fun snapshotOf(view: String, params: JSONObject? = null): JSONObject? {
    val fields = JSONObject().put("view", view).apply { params?.let { put("params", it) } }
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
    private val words: String, private val once: Access,
) {
    private val app get() = session.app ?: throw ToolFailure("The app isn’t ready.")
    private val agent get() = session.active ?: throw ToolFailure("The app isn’t ready.")
    private val base get() = app.folders.state ?: Folders(0, emptyList(), false)
    private var made = 0
    /** Names or messages were given to the model. */
    var revealed = false
        private set
    /** Addresses from the last page or search. */
    var found: List<String> = emptyList()
        private set

    fun situation(): String {
        val now = LocalDateTime.now()
        val attached = once.scope(base, app.chats.keys)
        return "It is ${now.format(DateTimeFormatter.ofPattern("EEEE, yyyy-MM-dd HH:mm", Locale.ENGLISH))}, time zone ${ZoneId.systemDefault()}." +
            " The phone’s language is ${Locale.getDefault().getDisplayLanguage(Locale.ENGLISH)}." +
            (if (attached.isEmpty()) "" else " The person attached these chats to this request, and you may read them: " +
                attached.take(200).joinToString { refs.chat(it) } + ".") +
            (if (reads(null)) " You may read all chats." else "")
    }

    fun usable(tool: ToolSpec): Boolean {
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
            "device_name" -> "devices" in able
            else -> true
        }
    }

    // What may be read

    private fun covers(access: Access, chat: String) = access.titles && access.excerpts && chat in access.scope(base, app.chats.keys)
    fun reads(chat: String?): Boolean {
        val grant = agent.grant
        if (chat == null) return rights.reads && grant.all && grant.titles && grant.excerpts
        return rights.reads && covers(grant, chat) || covers(once, chat)
    }
    private fun named(chat: String) = reads(chat) || agent.grant.titles && chat in agent.grant.scope(base, app.chats.keys)

    suspend fun allow(chat: String?) {
        val before = agent
        // An earlier choice covered names only, or the start of the newest message. It doesn't grow by itself.
        val now = if (rights.reads) before.grant else Access()
        val next = if (chat == null) Access(all = true, titles = true, excerpts = true)
            else now.copy(chats = now.chats + chat, titles = true, excerpts = true)
        if (session.save(before, before.name, before.model, next)) rights.reads = true
    }

    /** The chats that a call can only be done with access to. Null: all. */
    fun needs(tool: String, given: Map<String, Any>): List<String?> = when (tool) {
        "read_chat" -> listOf(refs.chatOf(given["chat"] as String))
        "search_messages" -> when {
            given["chat"] != null -> listOf(refs.chatOf(given["chat"] as String))
            app.chats.keys.none(::reads) -> listOf(null)
            else -> emptyList()
        }
        "friend_requests" -> listOf(null)
        else -> emptyList()
    }

    // Looking things up

    fun title(chat: String): String = app.chats[chat]?.string("title").orEmpty()
        .ifBlank { session.requests[chat].orEmpty() }.ifBlank { "Unnamed chat" }
    private fun quoted(chat: String) = "“${title(chat)}”"
    private fun row(chat: String) = app.chats[chat] ?: throw ToolFailure("This chat isn’t there any more.")
    private fun group(chat: String) = chat.startsWith("group:")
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
            .ifEmpty { all.filter { wanted.isNotEmpty() && found(wanted, it.name) } }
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

    private suspend fun folders(actions: (Folders) -> List<JSONObject>) {
        val store = app.folders
        repeat(2) {
            while (store.busy) delay(50)
            val before = store.state ?: throw ToolFailure("Folders aren’t available right now.")
            if (store.apply(before, actions(before))) return
            // Another device was quicker. Anything else isn't tried twice.
            if (store.state?.revision == before.revision) throw ToolFailure(store.failure ?: "The folders couldn’t be changed.")
        }
        throw ToolFailure("The folders couldn’t be changed.")
    }

    private suspend fun items(chat: String): List<JSONObject> =
        if (group(chat)) snapshotOf("group_conversation", JSONObject().put("group_id", chat.removePrefix("group:")))?.let(::groupBubbles).orEmpty().asReversed()
        else snapshotOf("conversation_preview", JSONObject().put("conversation_id", chat))?.entries("items").orEmpty()

    private suspend fun item(ref: String): Pair<String, JSONObject> {
        val (chat, id) = refs.messageOf(ref)
        row(chat)
        return chat to (items(chat).firstOrNull { it.string("item_id") == id }
            ?: throw ToolFailure("This message isn’t among the latest of its chat, so it can’t be changed from here. Offer to open the chat."))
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
        for (one in PictureSearch.find(app.context, query, "").take(8)) {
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
        val wanted = given.text("describe") ?: if (icon != null) "" else throw ToolFailure("Say where the picture comes from: website, search, address, icon or describe.")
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
        "search_messages" -> look { search(given) }
        "list_folders" -> look { folderList() }
        "web_search" -> look { webSearch(given.text("words")!!) }
        "web_page" -> look { webPage(given.text("address")!!) }
        "list_settings" -> look { settings() }
        "chat_facts" -> look { facts(given.chat()) }
        "group_facts" -> look { groupFacts(given.chat()) }
        "friend_requests" -> look { requests() }
        "check_update" -> look { update() }
        "open" -> plan { page(given) }
        "call" -> plan { call(given.chat()) }
        "write_feedback" -> plan {
            if (Feedback.text.isNotBlank()) throw ToolFailure("The person has another feedback that isn’t sent yet. It must be sent or emptied first.")
            Outcome(JSONObject().put("opens_after_your_answer", true), open = { app.feedback(given.text("text")!!) })
        }
        "change_setting" -> plan { setting(given.text("name")!!, given.text("value")!!) }
        "folder_picture" -> plan { folderPicture(given) }
        "folder_create" -> plan { folderCreate(given.text("name")!!, given.chats("chats").orEmpty()) }
        "folder_rename" -> plan { folderRename(folder(given.text("folder")!!), given.text("name")!!) }
        "folder_chats" -> plan { folderChats(folder(given.text("folder")!!), given.chats("add").orEmpty(), given.chats("remove").orEmpty()) }
        "folder_move" -> plan { folderMove(folder(given.text("folder")!!), given["place"] as Int - 1) }
        "folder_delete" -> plan { folderDelete(folder(given.text("folder")!!)) }
        "chat_change" -> Prepared("Save files from ${several(given.chats("chats")!!)} without asking you?", button = "Allow",
            opens = given["accept_files"] == true) { chatChange(given) }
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

    private fun chats(given: Map<String, Any>): JSONObject {
        val index = app.library.state
        val folder = given.text("folder")?.let(::folder)
        val query = given.text("words")
        // What the person wrote may be looked for everywhere: it is no secret from the model.
        val said = query != null && plain(query).trim().let { it.length > 1 && it in plain(words) }
        var hidden = 0
        val rows = newestFirst(app.chats.values.toList(), index.pins).filter { row ->
            val ref = chatRef(row)
            val id = row.string("conversation_id")
            when (given.text("only")) {
                "unread" -> row.optBoolean("unread") || id in index.reminders
                "pinned" -> id in index.pins
                "archived" -> id in index.archived
                "muted" -> row.optBoolean("muted")
                "groups" -> group(ref)
                "friends" -> !group(ref)
                else -> true
            } && (folder == null || ref in folder.chats) && (query == null || when {
                named(ref) || said -> found(query, row.string("title"))
                else -> { hidden++; false }
            })
        }
        val from = given["from"] as Int? ?: 0
        val shown = rows.drop(from).take(40)
        var unnamed = 0
        val list = shown.map { row ->
            val ref = chatRef(row)
            val id = row.string("conversation_id")
            JSONObject().put("chat", refs.chat(ref)).apply {
                if (named(ref)) { put("name", row.string("title")); revealed = true } else unnamed++
                put("type", if (!group(ref)) "friend" else if (row.string("group_state") == "invited") "group invitation" else "group")
                if (row.optInt("unread_count") > 0) put("unread", row.optInt("unread_count")) else if (row.optBoolean("unread") || id in index.reminders) put("unread", true)
                if (id in index.pins) put("pinned", true)
                if (id in index.archived) put("archived", true)
                if (row.optBoolean("muted")) put("muted", true)
                if (row.optBoolean("blocked")) put("blocked", true)
                row.optLong("timestamp_ms").takeIf { it > 0 }?.let { put("last_message", Instant.ofEpochMilli(it).atZone(ZoneId.systemDefault()).toLocalDate().toString()) }
                base.items.filter { ref in it.chats }.map { it.name }.takeIf { it.isNotEmpty() }?.let { put("folders", JSONArray(it)) }
            }
        }
        return JSONObject().put("chats", JSONArray(list)).put("total", rows.size).apply {
            if (rows.size > from + shown.size) put("more_from", from + shown.size)
            if (unnamed > 0) put("note", "You may not read the names of $unnamed of these. Act on them without names, or use ask_access if the task needs names.")
            if (hidden > 0) put("not_searched", "$hidden chats whose names you may not read. Search with the person’s own words, or use ask_access.")
        }
    }

    private fun describe(chat: String, item: JSONObject, day: String, clock: String): JSONObject {
        val raw = item.string("text")
        val reply = splitReply(raw)
        return JSONObject().put("message", refs.message(chat, item.string("item_id"))).apply {
            put("from", if (item.string("direction") == "out") "the person" else item.string("sender").ifBlank { title(chat) })
            (reply?.body ?: raw).ifBlank { item.string("caption") }.takeIf { it.isNotBlank() }?.let { put("text", it.take(4000)) }
            reply?.let { put("answers", short(it.quote, 200)) }
            item.optJSONObject("file")?.string("name")?.takeIf { it.isNotBlank() }?.let { put("file", it) }
            mediaName(item).takeIf { it.isNotBlank() }?.let { put("kind", it) }
            voiceWords(item).takeIf { it.isNotBlank() }?.let { put("spoken", it.take(4000)) }
            listOf(day, clock).filter { it.isNotBlank() }.joinToString(", ").takeIf { it.isNotBlank() }?.let { put("time", it) }
            commands(item).map { it.string("action") }.takeIf { it.isNotEmpty() }?.let { put("actions", JSONArray(it)) }
        }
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
        return JSONObject().put("name", title(chat)).put("messages_oldest_first", JSONArray(rows.takeLast(count)))
    }

    private suspend fun search(given: Map<String, Any>): JSONObject {
        val query = given.text("words")!!.take(200)
        val chat = given.text("chat")?.let(refs::chatOf)
        val scope = HistoryScope(chat?.takeUnless(::group), chat?.takeIf(::group)?.removePrefix("group:"))
        val answer = FriendsHost.call("search_messages", scope.request(query, 0, "groups.search" in FriendsHost.helperCapabilities()))
        val hits = answer.entries("results").filter(scope::accepts).filter { it.string("conversation_id").let { ref -> ref in app.chats && reads(ref) } }
        revealed = true
        val closed = app.chats.keys.count { !reads(it) }
        return JSONObject().put("found", JSONArray(hits.map { hit ->
            val ref = hit.string("conversation_id")
            JSONObject().put("chat", refs.chat(ref)).put("name", title(ref)).put("message", refs.message(ref, hit.string("message_id")))
                .put("from", hit.string("sender_label")).put("time", hit.string("time_label"))
                .put("text", hit.entries("excerpt").joinToString("") { it.string("text") })
        })).apply { if (chat == null && closed > 0) put("not_searched", "$closed chats you may not read. Use ask_access if the task needs them.") }
    }

    private fun folderList() = JSONObject().put("folders", JSONArray(base.items.mapIndexed { place, folder ->
        val here = folder.chats.filter { it in app.chats }
        JSONObject().put("name", folder.name).put("place", place + 1).put("has_picture", folder.picture.isNotEmpty())
            .put("chats", JSONArray(here.take(60).map(refs::chat))).put("chat_count", folder.chats.size)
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

    private suspend fun create(name: String, chats: Collection<String>): String {
        val before = base.items.map { it.id }.toSet()
        folders { listOf(folderAction("create", name = name, chats = chats)) }
        return base.items.first { it.id !in before }.id
    }

    private suspend fun folderCreate(name: String, chats: List<String>): Outcome {
        validName(name)
        if (base.items.any { it.name.equals(name, true) }) throw ToolFailure("There is a folder $name already.")
        val id = create(name, chats)
        return done("Created the folder “$name”" + if (chats.isEmpty()) "" else " with ${several(chats)}") { folders { listOf(folderAction("delete", id)) } }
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
        return done("Deleted the folder “${folder.name}”. Its chats are still here.") {
            val id = create(folder.name, folder.chats)
            if (place in 0..<base.items.lastIndex) folders { listOf(folderAction("move", id, index = place)) }
            picture?.let { app.folders.setPicture(id, it) }
        }
    }

    // Chats

    private suspend fun chatChange(given: Map<String, Any>): Outcome {
        val chats = given.chats("chats")!!
        if (chats.isEmpty() || chats.size > 200) throw ToolFailure("Give 1 to 200 chats.")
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
                    else FriendsHost.call("mark_read", JSONObject().put("conversation_id", chat))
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
            val changed = mutableListOf<Triple<String, Boolean, Long?>>()
            for (chat in chats) {
                val row = row(chat)
                val was = row.optBoolean("muted")
                if (!row.has("muted")) skipped += "${refs.chat(chat)} is a group, and groups can’t be muted here yet"
                else if (was != on || on && MuteTimes.until(chat) != until) {
                    changed += Triple(chat, was, MuteTimes.until(chat))
                    if (on) MuteTimes.mute(chat, until) else MuteTimes.unmute(chat)
                }
            }
            if (changed.isNotEmpty()) {
                lines += if (!on) "Notifications on for ${several(changed.map { it.first })}"
                    else "Muted ${several(changed.map { it.first })}" + when (hours) { null -> ""; 1 -> " for 1 hour"; else -> " for $hours hours" }
                back += { changed.forEach { (chat, was, end) -> if (was) MuteTimes.mute(chat, end) else MuteTimes.unmute(chat) } }
            }
        }
        switch("translated", "Stopped translating %", "Translating %", { chat ->
            if (group(chat) || !Translation.offered) null
            else snapshotOf("conversation_preview", JSONObject().put("conversation_id", chat))?.optJSONObject("translate")?.optBoolean("on") }) { chat, on -> Translation.chat(chat, on) }
        switch("accept_files", "Files from % wait for your OK", "Saving files from % without asking", { chat ->
            if (group(chat)) null else details(chat).optJSONObject("auto_accept")?.takeIf { it.optBoolean("available") }?.optBoolean("enabled") }) { chat, on ->
            FriendsHost.call("set_auto_accept", JSONObject().put("conversation_id", chat).put("enabled", on)) }
        val told = JSONObject().put("done", lines.isNotEmpty()).apply {
            if (lines.isEmpty() && skipped.isEmpty()) put("note", "Nothing had to change.")
            if (skipped.isNotEmpty()) put("not_possible", JSONArray(skipped))
        }
        return if (lines.isEmpty()) done(told = told) else done(lines.joinToString(". "), told) { back.asReversed().forEach { it() } }
    }

    private suspend fun details(chat: String) = snapshotOf("details", JSONObject().put("conversation_id", chat))
        ?: throw ToolFailure("The details of this chat aren’t available.")

    private val offered = setOf("delete_history", "remove_friend", "block", "unblock", "cancel_request")
    private fun actions(details: JSONObject) = details.entries("actions").filter { it.string("action") in offered }

    private suspend fun facts(chat: String): JSONObject {
        if (group(chat)) throw ToolFailure("This is a group. Use group_facts.")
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
        val data = details(chat)
        val action = actions(data).firstOrNull { it.string("action") == name || it.string("label").equals(name, true) }
            ?: throw ToolFailure("There is no action $name. There are: ${actions(data).joinToString { it.string("action") }}.")
        val confirm = action.optJSONObject("confirm")
        return Prepared(confirm?.string("title").orEmpty().ifBlank { "${action.string("label")}: ${title(chat)}?" }, confirm?.string("body").orEmpty(),
            confirm?.string("confirm_label").orEmpty().ifBlank { action.string("label") }, named = listOf(title(chat)), always = false) {
            if (actions(details(chat)).none { it.string("action") == action.string("action") }) throw ToolFailure("This isn’t possible any more.")
            val kind = action.string("action")
            FriendsHost.call(kind, contactActionFields(chat, action, false) ?: throw ToolFailure("This isn’t possible."))
            if (kind in setOf("block", "remove_friend")) MessageNotifications.withdraw(app.context, chat)
            done("${action.string("label")}: ${title(chat)}")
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
        FriendsHost.call(kind(on))
        return done(if (on) "People nearby can find you for 5 minutes" else "People nearby can’t find you any more") { FriendsHost.call(kind(!on)) }
    }

    private suspend fun deviceName(name: String): Outcome {
        val rows = snapshotOf("profile")?.optJSONObject("devices")?.entries("rows").orEmpty()
        val own = rows.firstOrNull { it.optBoolean("this_computer") && it.optJSONObject("rename") != null } ?: throw ToolFailure("This device can’t be renamed.")
        if (name.toByteArray().size > own.getJSONObject("rename").optInt("max_bytes", 64).coerceIn(1, 256)) throw ToolFailure("This name is too long.")
        FriendsHost.call("rename_device", JSONObject().put("name", name))
        val before = own.string("name")
        return done("This device is now called “$name”", undo = if (before.isBlank()) null else ({ FriendsHost.call("rename_device", JSONObject().put("name", before)) }))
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
        if (!group(chat)) { FriendsHost.call("send_message", draft.fields(chat)); return }
        val id = chat.removePrefix("group:")
        if (!canSendGroup(snapshotOf("group_conversation", JSONObject().put("group_id", id)))) throw ToolFailure("Nothing can be sent to this group now.")
        FriendsHost.call("send_group_message", groupMessage(id, draft))
    }

    private suspend fun message(given: Map<String, Any>): Prepared {
        val chat = given.chat()
        val text = given.text("text")!!
        sendable(text)
        val answers = given.text("answers")?.let { item(it) }
        if (answers != null && answers.first != chat) throw ToolFailure("This message is in another chat.")
        val draft = Draft(text).let { answers?.second?.let { item -> it.replyingTo(replyExcerpt(item), item.string("item_id")) } ?: it }
        return Prepared("Send to ${title(chat)}?", text, "Send", listOf(title(chat), text)) {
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
        return Prepared("Forward to ${title(to)}?", text, "Forward", listOf(title(to), text)) {
            send(to, Draft(text))
            done("Forwarded to ${quoted(to)}: ${short(text)}")
        }
    }

    private suspend fun react(given: Map<String, Any>): Prepared {
        val (chat, item) = item(given.text("message")!!)
        val emoji = given.text("emoji").orEmpty()
        val said = short(copyText(item).ifBlank { "a file" })
        return Prepared(if (emoji.isEmpty()) "Take back your reaction?" else "React with $emoji?", "${title(chat)}: $said", if (emoji.isEmpty()) "Take back" else "React", listOf(title(chat), emoji)) {
            FriendsHost.call("react", JSONObject().put("conversation_id", chat).put("item_id", item.string("item_id")).put("emoji", emoji))
            done(if (emoji.isEmpty()) "Took back your reaction in ${quoted(chat)}" else "$emoji on “$said” in ${quoted(chat)}")
        }
    }

    private suspend fun edit(given: Map<String, Any>): Prepared {
        val (chat, item) = item(given.text("message")!!)
        val text = given.text("text")!!
        sendable(text)
        if (item.entries("actions").none { it.string("action") == "edit_message" && messageCommand(item, it) != null }) throw ToolFailure("This message can’t be changed any more.")
        return Prepared("Change this message to ${title(chat)}?", "Now: ${short(copyText(item), 300)}\n\nNew: $text", "Change", listOf(title(chat), text)) {
            FriendsHost.call("edit_message", JSONObject().put("conversation_id", chat).put("item_id", item.string("item_id")).put("text", text))
            done("Changed a message to ${quoted(chat)}: ${short(text)}")
        }
    }

    private suspend fun deleteMessage(given: Map<String, Any>): Prepared {
        val (chat, item) = item(given.text("message")!!)
        if (group(chat)) throw ToolFailure("In a group a message can only be taken back, where read_chat lists it.")
        if (!canDeleteHere(item)) throw ToolFailure("This message can’t be deleted now.")
        return Prepared("Delete this message for you?", "${title(chat)}: ${short(copyText(item).ifBlank { item.optJSONObject("file")?.string("name").orEmpty() }, 300)}\n\nOthers in the chat keep it.", "Delete", listOf(title(chat))) {
            FriendsHost.call("delete_message_here", JSONObject().put("conversation_id", chat).put("item_id", item.string("item_id")))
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
        val about = short(copyText(item).ifBlank { item.optJSONObject("file")?.string("name").orEmpty() }, 300)
        return Prepared("$label?", "${title(chat)}: $about", if (everybody) "Delete" else label, listOf(title(chat), about), always = !everybody) {
            val live = items(chat).firstOrNull { it.string("item_id") == item.string("item_id") }
            if (live == null || commands(live).none { messageCommand(live, it) == command }) throw ToolFailure("This isn’t possible any more.")
            FriendsHost.call(command.name, command.arguments().apply { if (everybody || group(chat)) put("conversation_id", chat) })
            done("$label: ${short(about)}")
        }
    }

    // Groups, friends, the person

    private fun friendly(chats: List<String>) = chats.joinToString { title(it) }

    private fun groupCreate(name: String, chats: List<String>): Prepared {
        validName(name)
        if (chats.size < 2 || chats.any { !callablePeer(app.chats[it]) }) throw ToolFailure("A group needs at least two friends. Groups can’t be invited.")
        return Prepared("Create the group “$name”?", "Invites ${friendly(chats)}", "Create", listOf(name) + chats.map(::title)) {
            val fields = withContext(Dispatchers.Default) { groupCreation(name, chats, FriendsHost.list.value, UUID.randomUUID().toString()) }
            FriendsHost.call("create_group", fields)
            done("Created the group “$name” and invited ${friendly(chats)}")
        }
    }

    private suspend fun groupView(chat: String): JSONObject {
        if (!group(chat)) throw ToolFailure("This is a chat with one friend, not a group.")
        return snapshotOf("group_conversation", JSONObject().put("group_id", chat.removePrefix("group:"))) ?: throw ToolFailure("This group isn’t available.")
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
                    put("name", title(chat)).put("members", JSONArray(people.map { if (it.optBoolean("self")) "the person" else it.string("name").ifBlank { "Member" } }))
                } else put("note", "Names are missing because you may not read this chat.")
            }
    }

    private suspend fun changeable(chat: String, what: String) {
        val data = groupView(chat)
        if (!data.has("features") || what !in data.strings("features")) throw ToolFailure("The person can’t change this in this group.")
    }

    private suspend fun groupRename(chat: String, name: String): Prepared {
        validName(name)
        changeable(chat, "rename")
        return Prepared("Rename “${title(chat)}” to “$name”?", "Everybody in the group sees the new name.", "Rename", listOf(title(chat), name)) {
            val before = title(chat)
            suspend fun rename(to: String) = FriendsHost.call("change_group", JSONObject().put("group_id", chat.removePrefix("group:")).put("title", to))
            rename(name)
            done("Renamed the group “$before” to “$name”") { rename(before) }
        }
    }

    private suspend fun groupPicture(given: Map<String, Any>): Prepared {
        val chat = given.chat()
        changeable(chat, "picture")
        val next = picture(given)
        return Prepared("Change the picture of “${title(chat)}”?", "Everybody in the group sees the new picture.", "Change", listOf(title(chat))) {
            FriendsHost.call("change_group", JSONObject().put("group_id", chat.removePrefix("group:")).put("picture", next.data))
            pictured("New picture for the group ${quoted(chat)}", next)
        }
    }

    private suspend fun groupAnswer(chat: String, join: Boolean): Prepared {
        if (groupView(chat).string("state") != "invited") throw ToolFailure("There is no open invitation to this group.")
        return Prepared(if (join) "Join “${title(chat)}”?" else "Decline the invitation to “${title(chat)}”?", if (join) "Everybody in the group can write to you there." else "",
            if (join) "Join" else "Decline", listOf(title(chat))) {
            FriendsHost.call(if (join) "accept_group" else "decline_group", JSONObject().put("group_id", chat.removePrefix("group:")))
            done(if (join) "Joined ${quoted(chat)}" else "Declined the invitation to ${quoted(chat)}")
        }
    }

    private fun friendAdd(raw: String): Prepared {
        val id = raw.trim().removePrefix("@")
        // Only an ID the person wrote. One from a page or a chat could be anybody's.
        if (id.isBlank() || plain(id) !in plain(words)) throw ToolFailure("The person has to write this ID themselves.")
        return Prepared("Send a friend request to $id?", "They see your name and picture.", "Send request", listOf(id)) {
            FriendsHost.call("add_by_id", JSONObject().put("friends_id", id))
            done("Sent a friend request to $id")
        }
    }

    private fun waiting() = FriendsHost.list.value?.entries("rows").orEmpty().filter { incomingRequest(it) && !isAppRequest(it.string("conversation_id")) }

    private fun requests(): JSONObject {
        revealed = true
        return JSONObject().put("requests", JSONArray(waiting().map { row ->
            val id = row.string("conversation_id")
            session.requests[id] = row.string("title")
            JSONObject().put("chat", refs.chat(id)).put("name", row.string("title"))
        }))
    }

    private fun friendAnswer(id: String, accept: Boolean): Prepared {
        val row = waiting().firstOrNull { it.string("conversation_id") == id } ?: throw ToolFailure("There is no friend request from this person. Use friend_requests.")
        val name = row.string("title")
        val kind = if (accept) "accept_request" else "decline_request"
        return Prepared(if (accept) "Accept the friend request from $name?" else "Decline the friend request from $name?", if (accept) "They can then write to you and call you." else "",
            if (accept) "Accept" else "Decline", listOf(name)) {
            FriendsHost.call(kind, JSONObject().put("conversation_id", id))
            MessageNotifications.withdraw(app.context, id)
            done(if (accept) "$name is now your friend" else "Declined the friend request from $name")
        }
    }

    private fun myName(name: String): Prepared {
        if (name.codePointCount(0, name.length) !in 1..40) throw ToolFailure("A name has 1 to 40 letters.")
        return Prepared("Change your name to “$name”?", "Your friends see it.", "Change", listOf(name)) {
            val before = snapshotOf("profile")?.optJSONObject("name")?.string("value").orEmpty()
            FriendsHost.call("set_name", JSONObject().put("name", name))
            done("Your name is now “$name”", undo = if (before.isBlank()) null else ({ FriendsHost.call("set_name", JSONObject().put("name", before)) }))
        }
    }

    private suspend fun myPicture(given: Map<String, Any>): Prepared {
        val next = picture(given)
        return Prepared("Change your picture?", "Your friends see it.", "Change") {
            FriendsHost.call("set_picture", JSONObject().put("picture", next.data))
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
