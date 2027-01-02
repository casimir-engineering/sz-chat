package org.telegram.friends

import androidx.compose.runtime.*
import app.shenzhen.friends.plugin.FriendsException
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.TimeoutCancellationException
import org.json.JSONArray
import org.json.JSONObject

// Group drafts have a different namespace on Android. Never infer a group from its display name.
internal fun chatRef(row: JSONObject): String {
    val key = row.string("conversation_id")
    if (isLinkedRef(key)) return key
    return when (row.string("kind")) {
        "group" -> {
            val id = row.string("group_id")
            require(validGroupId(id) && key == groupKey(id))
            "group:$id"
        }
        else -> key.also { require(it.isNotBlank() && !it.startsWith("group:") && !it.startsWith("group/")) }
    }
}

internal fun localChatId(ref: String): String =
    if (ref.startsWith("group:")) groupKey(ref.removePrefix("group:")) else ref

internal fun chatDirectory(inbox: JSONObject?, groups: JSONObject?): Map<String, JSONObject> =
    dialogs(inboxWithGroups(inbox, groups), null).filterNot { incomingRequest(it) || isAppRequest(it.string("conversation_id")) }
        .mapNotNull { row -> runCatching { chatRef(row) to row }.getOrNull() }.toMap()

// Pinned chats first, then by time.
internal fun newestFirst(rows: List<JSONObject>, pins: List<String>): List<JSONObject> {
    val (pinned, others) = rows.partition { listKey(it) in pins }
    return pinned.sortedBy { pins.indexOf(listKey(it)) } + others.sortedByDescending { it.optLong("timestamp_ms") }
}

/**
 * [chats] are those directly in it, [all] also those of the folders in it. [parent] is the folder it is in.
 * [muted]: this folder itself, until [mutedUntil] if that ends. [mutedIn]: the muted folder around it that keeps it quiet.
 * [tab] is where the person put one that is in no folder: [IN_CHATS] or a linked app's ID. Null: they never said.
 */
internal data class ChatFolder(val id: String, val name: String, val chats: Set<String>, val picture: String = "",
                               val parent: String? = null, val all: Set<String> = chats, val tab: String? = null,
                               val muted: Boolean = false, val mutedUntil: Long? = null, val mutedIn: String? = null) {
    val quiet get() = muted || mutedIn != null
}

internal const val IN_CHATS = "chats"

/** Whether a folder can be in another one. */
internal fun nestedFolders() = "chat.folders.nested" in FriendsHost.helperCapabilities()

/** Whether the person can choose the tab that a folder is in. */
internal fun folderTabs() = "chat.folders.tabs" in FriendsHost.helperCapabilities()

/** The one of [apps] that all of [chats] come from. */
internal fun tabOf(chats: Set<String>, apps: List<String>): String? =
    if (chats.isEmpty()) null else apps.find { app -> "${appTab(app)}:".let { own -> chats.all { it.startsWith(own) } } }

internal data class Folders(val revision: Long, val items: List<ChatFolder>, val canUndo: Boolean) {
    fun named(id: String?) = items.find { it.id == id }
    /** The folder that makes [chat] quiet, now or once it is muted: a muted one if it is in one, otherwise the first it is in. */
    fun around(chat: String): ChatFolder? {
        val own = items.filter { chat in it.chats }
        return own.find { it.quiet }?.let { named(it.mutedIn) ?: it } ?: own.firstOrNull()
    }
    /** The folders directly in this one, or at the top. */
    fun inside(id: String?) = items.filter { it.parent == id }
    /** The folders that [folder] is in, the outermost first. */
    fun above(folder: ChatFolder) = generateSequence(named(folder.parent)) { named(it.parent) }.take(items.size).toList().asReversed()
    /**
     * The linked app in whose tab a folder is, with all that it is in. Null: it is in Chats. [apps] have a tab.
     * Unless the person has put it somewhere, it is in an app's tab if all the chats there are that app's.
     */
    fun tabOf(folder: ChatFolder, apps: List<String>) = (above(folder).firstOrNull() ?: folder).let { top ->
        if (top.tab != null) top.tab.takeIf { it in apps } else tabOf(top.all, apps)
    }
    /** All chats in the folders of the tab of [app]. */
    fun chatsUnder(app: String, apps: List<String>): Set<String> = shown(null, app, apps).flatMapTo(hashSetOf()) { it.all }
    /** The folders to show among the chats: those in [folder], or the top ones of Chats, or of the tab of [app]. */
    fun shown(folder: ChatFolder?, app: String?, apps: List<String>) =
        if (folder != null) inside(folder.id) else inside(null).filter { tabOf(it, apps) == app }
    /** The folders that a search for [query] finds, however deep they are: below [folder], in the tab of [app], or everywhere. */
    fun matching(query: String, folder: ChatFolder?, app: String?, apps: List<String>): List<ChatFolder> {
        if (query.isBlank()) return emptyList()
        val below = folder?.let { within(it.id) - it.id }
        return items.filter { found(query, it.name) && (below == null || it.id in below) && (app == null || tabOf(it, apps) == app) }
    }
    /** What to say of [folder]: "Muted", until when, or with which folder. */
    fun muteLine(folder: ChatFolder) = named(folder.mutedIn)?.let { "Muted with “${it.name}”" } ?: when {
        !folder.muted -> null
        folder.mutedUntil != null -> mutedUntil(folder.mutedUntil)
        else -> "Muted"
    }
    /** How many of [rows] go on notifying once [folder] is muted. */
    fun heardIn(folder: ChatFolder, rows: Collection<JSONObject>): Int {
        val muted = within(folder.id)
        return rows.count { row ->
            val chat = runCatching { chatRef(row) }.getOrNull()
            chat in folder.all && !row.optBoolean("muted") && !incomingRequest(row) &&
                (row.optBoolean("always_notify") || items.any { it.id !in muted && !it.quiet && chat in it.chats })
        }
    }
    fun path(folder: ChatFolder) = above(folder).joinToString(" › ") { it.name }
    /** This folder and all that are in it. Every folder is listed before what it holds. */
    fun within(id: String): Set<String> = items.fold(setOf(id)) { found, item -> if (item.parent in found) found + item.id else found }

    /**
     * [actions], and before them what keeps the folders in their tabs: whatever goes into a folder or out of it, it stays where it is.
     * Only one that was empty still goes by its first chats, or one that [actions] places. [fresh] were just made by the same plan. [apps] have a tab.
     */
    fun staying(actions: List<JSONObject>, apps: List<String>, fresh: Set<String> = emptySet()): List<JSONObject> {
        if (apps.isEmpty() || !folderTabs()) return actions
        val parents = items.associateTo(LinkedHashMap()) { it.id to it.parent }
        val chats = items.associateTo(HashMap()) { it.id to it.chats }
        fun chatsIn(top: String): Set<String> {
            val seen = linkedSetOf(top)
            var next = setOf(top)
            while (next.isNotEmpty()) next = parents.filter { it.value in next }.keys.filterTo(mutableSetOf(), seen::add)
            return seen.flatMapTo(hashSetOf()) { chats[it].orEmpty() }
        }
        val before = inside(null).associate { it.id to chatsIn(it.id) }
        val placed = fresh.toMutableSet()
        // Deleted, while the folders in it stay.
        val left = mutableSetOf<String>()
        actions.forEachIndexed { number, action ->
            val id = action.string("folder_id")
            val named = if (action.has("chat_ids")) action.strings("chat_ids").toSet() else emptySet()
            when (action.string("op")) {
                "create" -> "new $number".let { parents[it] = action.string("parent_id").ifEmpty { null }; chats[it] = named }
                "place" -> if (id in parents) { parents[id] = action.string("parent_id").ifEmpty { null }; placed += id }
                "add" -> chats[id]?.let { chats[id] = it + named }
                "remove" -> chats[id]?.let { chats[id] = it - named }
                "set" -> if (id in chats) chats[id] = named
                "delete" -> if (id in parents) {
                    val outer = parents.remove(id)
                    chats -= id
                    val inner = parents.filterValues { it == id }.keys.toList()
                    if (outer == null && inner.isNotEmpty()) left += id
                    inner.forEach { parents[it] = outer }
                }
            }
        }
        val stay = inside(null).mapIndexedNotNull { place, folder ->
            if (folder.tab != null || folder.all.isEmpty() || folder.id in placed) return@mapIndexedNotNull null
            val here = tabOf(folder.all, apps)
            // The library may know of chats in it that this list doesn't name.
            val goes = if (folder.id in parents) tabOf(folder.all - before[folder.id].orEmpty() + chatsIn(folder.id), apps) != here else folder.id in left
            if (goes) placeFolder(folder.id, null, place, here ?: IN_CHATS) else null
        }
        // The library takes so many at once.
        return stay.take((512 - actions.size).coerceAtLeast(0)) + actions
    }
    fun request(actions: List<JSONObject>, agent: Boolean) = JSONObject()
        .put("revision", revision).put("actions", JSONArray(actions)).put("agent", agent)

    companion object {
        fun read(data: JSONObject): Folders {
            val items = data.entries("folders").map {
                ChatFolder(it.getString("id"), it.getString("name"), it.strings("chat_ids").toSet(),
                    it.optJSONObject("avatar")?.takeIf { face -> face.string("kind") == "image" }?.string("path").orEmpty(),
                    it.string("parent_id").ifEmpty { null }, if (it.has("all_chat_ids")) it.strings("all_chat_ids").toSet() else it.strings("chat_ids").toSet(),
                    it.string("tab").ifEmpty { null }, it.optBoolean("muted"), it.optLong("muted_until_ms").takeIf { end -> end > 0 }, it.string("muted_in").ifEmpty { null })
            }
            return Folders(data.getLong("revision"), items, data.getBoolean("can_undo"))
        }
    }
}

internal fun JSONObject.strings(field: String): List<String> {
    val array = getJSONArray(field)
    return List(array.length()) { array.getString(it) }
}

internal fun folderAction(op: String, id: String? = null, chats: Collection<String>? = null,
                          name: String? = null, index: Int? = null, parent: String? = null, tab: String? = null) = JSONObject().put("op", op).apply {
    id?.let { put("folder_id", it) }
    chats?.let { put("chat_ids", JSONArray(it)) }
    name?.let { put("name", it.trim()) }
    index?.let { put("index", it) }
    // One that is in a folder is where that folder is.
    if (parent != null) put("parent_id", parent) else tab?.let { put("tab", it) }
}

/**
 * Into [parent], or to the top, there into [tab]. Without it, one that was at the top stays in its tab.
 * [index] counts among the folders there, without this one.
 */
internal fun placeFolder(id: String, parent: String?, index: Int? = null, tab: String? = null) = folderAction("place", id, index = index, parent = parent, tab = tab)

internal fun editFolder(folder: ChatFolder?, name: String, chats: Set<String>, parent: String? = null, tab: String? = null): List<JSONObject> = buildList {
    require(validGroupTitle(name))
    if (folder == null) add(folderAction("create", name = name, chats = chats, parent = parent, tab = tab))
    else {
        if (folder.name != name.trim()) add(folderAction("rename", folder.id, name = name))
        // The conversations of an unlinked app stay in the folder unseen, and a channel this phone has left. Name only what the person changed.
        if (folder.chats.any(::isLinkedRef)) {
            (chats - folder.chats).takeIf { it.isNotEmpty() }?.let { add(folderAction("add", folder.id, it)) }
            (folder.chats - chats).takeIf { it.isNotEmpty() }?.let { add(folderAction("remove", folder.id, it)) }
        } else if (folder.chats != chats) add(folderAction("set", folder.id, chats))
    }
}

internal fun Set<String>.toggleChat(key: String) = if (key in this) this - key else this + key

internal fun ChatIndex.batch(ids: Set<String>, pin: Boolean? = null, archive: Boolean? = null): ChatIndex = copy(
    pins = when (pin) {
        true -> (ids - pins.toSet()).toList() + pins
        false -> pins.filterNot { it in ids }
        null -> pins
    },
    archived = when (archive) {
        true -> archived + ids
        false -> archived - ids
        null -> archived
    },
)

internal data class InboxSearchPosition(
    val over: String?, val under: String?, val history: HistoryReturn,
    val key: String?, val index: Int, val offset: Int, val linkedApps: Set<String>,
)

// The owner is the activity, not a screen. Finish approved operations through transitions
// and refresh before retrying an out-of-date edit.
internal class FolderStore(val account: String, private val dispatch: suspend (String, JSONObject) -> JSONObject = { op, request ->
    require(account.isNotBlank() && FriendsHost.list.value?.optJSONObject("footer")?.string("friends_id") == account)
    FriendsHost.call(op, request)
}) {
    var state by mutableStateOf<Folders?>(null)
        private set
    var busy by mutableStateOf(false)
        private set
    var failure by mutableStateOf<String?>(null)
        private set
    private var place by mutableStateOf<String?>(null)
    /** The tab that is open, or that the open folder was opened from: a linked app's, or null for Chats. */
    var under by mutableStateOf<String?>(null)
        private set
    /** The open tab as in [under], or the open folder. */
    var tab: String?
        get() = place
        set(value) {
            if (place != value) discardSearchReturn()
            place = value
            if (value == null || isAppRef(value)) under = value
        }
    var search by mutableStateOf<String?>(null)
    var resumedSearch by mutableStateOf<InboxSearchPosition?>(null)
    private var folderSearch: Pair<String, InboxSearchPosition>? = null

    fun discardSearchReturn() {
        folderSearch = null
        resumedSearch = null
    }

    fun openSearchFolder(id: String, origin: InboxSearchPosition?) {
        tab = id
        folderSearch = origin?.let { id to it }
    }

    fun resumeSearch(origin: InboxSearchPosition) {
        val originTab = origin.under
        val linked = apps()
        if ((originTab != null && linked.none { appTab(it) == originTab }) || !linked.containsAll(origin.linkedApps)) return
        val originFolder = origin.over?.takeUnless { it == ARCHIVE }
        if (originFolder != null && state?.named(originFolder) == null) return
        tab = originTab
        if (originFolder != null) tab = originFolder
        archive = origin.over == ARCHIVE
        resumedSearch = origin
    }
    var archive by mutableStateOf(false)
    /** What was just done with folders. It stays here until the chats are on screen again. */
    var changed by mutableStateOf<FolderChange?>(null)

    fun openApp(id: String) {
        tab = appTab(id)
        archive = false
    }

    /** The place of a new folder that is made in the open tab. Null: nothing to say, as there is only Chats. [apps] have a tab. */
    fun here(apps: List<String>): String? =
        if (!folderTabs() || apps.isEmpty()) null else apps.find { appTab(it) == under } ?: IN_CHATS

    /** Opens a folder from elsewhere than its row in a list. Back then leads to where it is. [apps] have a tab. */
    fun openFolder(id: String?, apps: List<String>) {
        tab = state?.let { now -> now.named(id)?.let { now.tabOf(it, apps) } }?.let(::appTab)
        tab = id
    }

    /** Out of [folder], into the one it is in, or back to the tab. */
    fun leave(folder: ChatFolder?) {
        val origin = folderSearch?.takeIf { it.first == folder?.id }?.second
        tab = folder?.parent ?: under
        if (origin != null) resumeSearch(origin)
    }

    /** The folders had changed since the last request read them. */
    private var outdated = false

    private suspend fun request(kind: String, fields: JSONObject): Boolean {
        if (busy) return false
        busy = true
        failure = null
        outdated = false
        try {
            state = Folders.read(dispatch(kind, fields))
            // The tab of a linked app is no folder of the library.
            if (tab?.let(::isAppRef) != true && state?.named(tab) == null) tab = under
            return true
        } catch (_: TimeoutCancellationException) {
            failure = "Check your folders before trying again."
        } catch (cancel: CancellationException) {
            throw cancel
        } catch (e: Exception) {
            val stale = (e as? FriendsException)?.code == "conflict"
            outdated = stale
            failure = when ((e as? FriendsException)?.code) {
                "conflict" -> "Folders changed. Review your selection again."
                // The library says these so that the person can read them.
                "folder_loop", "name_taken", "not_found" -> e.message
                else -> null
            } ?: "Couldn’t update folders. Try again."
            if (stale) try { state = Folders.read(dispatch("chat_folders", JSONObject())) }
            catch (cancel: CancellationException) { throw cancel } catch (_: Exception) { }
        } finally { busy = false }
        return false
    }

    suspend fun load() = request("chat_folders", JSONObject())
    /** The linked apps that have a tab. */
    var apps: () -> List<String> = { emptyList() }
    /** [fresh]: folders that the same plan has just made. They still go by their chats. */
    suspend fun apply(base: Folders, actions: List<JSONObject>, fresh: Set<String> = emptySet()): Boolean =
        request("chat_folders_apply", base.request(base.staying(actions, apps(), fresh), agent = false))
    enum class Placed { YES, NO, CHANGED }
    /**
     * Moves folders on their own page, which itself says what didn't work. [actions] are for the newest folders; null if there is no such
     * place any more. It waits its turn, and is sent once more if the folders had just changed.
     */
    suspend fun place(actions: (Folders) -> List<JSONObject>?): Placed {
        repeat(2) {
            while (busy) kotlinx.coroutines.delay(20)
            val base = state ?: return Placed.NO
            if (apply(base, actions(base) ?: return Placed.CHANGED)) return Placed.YES
            failure = null
            if (!outdated) return Placed.NO
        }
        return Placed.CHANGED
    }
    /** Null [picture] takes it away. */
    suspend fun setPicture(folder: String, picture: JSONObject?) {
        dispatch("set_folder_picture", JSONObject().put("folder_id", folder).put("picture", picture ?: JSONObject().put("kind", "none")))
        while (busy) kotlinx.coroutines.delay(100)
        load()
    }
    /** [until] null: for good. */
    suspend fun mute(folder: String, muted: Boolean, until: Long? = null) {
        dispatch("set_folder_muted", JSONObject().put("folder_id", folder).put("muted", muted).apply { until?.let { put("until_ms", it) } })
        while (busy) kotlinx.coroutines.delay(100)
        load()
    }
    suspend fun undo(base: Folders) =
        request("chat_folders_undo", JSONObject().put("revision", base.revision))
}
