package org.telegram.friends

import android.content.Context
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.CubicBezierEasing
import androidx.compose.animation.core.tween
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.runtime.*
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.lifecycleScope
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import org.json.JSONObject
import kotlin.math.roundToInt

// The folders as one list that is sorted and nested by dragging: what it shows, where a held folder would go, and the moves
// on their way to the library. How it looks is in FolderTreePage.kt.

/** How far each level is set in. Below the fifth one it is less, so that the names keep their room. */
internal val INDENT = 24.dp
private const val LEVELS = 5
/** From the edge of the card to the picture of a folder that is in no other one. */
internal val PICTURE_AT = 44.dp
/** So near the edge, the list goes on while a folder is held there; at the edge itself this fast, in a second. */
private val EDGE = 64.dp
private val FASTEST = 900.dp
/** So far beyond the list, a folder isn't put anywhere. */
private val OUTSIDE = 40.dp

/** One line of the list: a folder, the name of a tab, or that there is no folder in it. */
internal data class TreeLine(val tab: String, val folder: ChatFolder? = null, val level: Int = 0, val filled: Boolean = false, val open: Boolean = false,
                             val heading: String? = null, val first: Boolean = false, val last: Boolean = false) {
    val key get() = folder?.id ?: if (heading != null) "tab/$tab" else "none/$tab"
}

/** A place for a folder: [index] counts among those in [parent] without this one, or among those at the top of [tab]. */
internal data class FolderSpot(val tab: String, val parent: String?, val index: Int)

/** Where the held folder would go. A line at [line] shows it, set in to [level], unless it goes [into] a folder. */
internal data class DropTarget(val spot: FolderSpot, val level: Int, val line: Float, val into: String?)

/** The folder that is held. [folders] are kept as they are until it is let go. Those in it are closed meanwhile, which leaves [room]. */
internal class HeldFolder(val folders: Folders, val folder: ChatFolder, val level: Int, val count: Int, val room: Float, val from: Offset)

/** The held folder on its way into its row. */
internal class Landing(val folder: ChatFolder, val count: Int, val way: Animatable<Float, *>)

/**
 * Folder [id] goes into [parent], or to the top, there into [tab] if that has to be said. It goes before [next], or after [prev], so
 * that this still holds when other folders have moved meanwhile.
 */
private class Move(val id: String, val parent: String?, val next: String?, val prev: String?, val tab: String?) {
    /** What to ask the library for. Null: there is no such place any more. */
    fun actions(now: Folders, tabs: Boolean): List<JSONObject>? {
        if (now.named(id) == null || parent != null && (now.named(parent) == null || parent in now.within(id))) return null
        val there = now.inside(parent).map { it.id } - id
        val index = there.indexOf(next).takeIf { it >= 0 } ?: there.indexOf(prev).takeIf { it >= 0 }?.plus(1) ?: there.size
        if (!nestedFolders()) return listOf(folderAction("move", id, index = index))
        // An empty folder is in Chats without a word. It stays there, whatever the first chats in it are.
        val top = now.named(parent)?.let { now.above(it).firstOrNull() ?: it }?.takeIf { tabs && it.tab == null && it.all.isEmpty() }
        return listOfNotNull(top?.let { placeFolder(it.id, null, now.inside(null).indexOf(it), IN_CHATS) }, placeFolder(id, parent, index, tab))
    }
}

/** These folders after [actions], which only place some, as the library will have them. */
internal fun Folders.placing(actions: List<JSONObject>): Folders = actions.fold(this) { now, action ->
    val own = now.named(action.string("folder_id")) ?: return@fold now
    val parent = action.string("parent_id").ifEmpty { null }
    val tab = action.string("tab").ifEmpty { null }
    val rest = now.items - own
    val next = rest.filter { it.parent == parent }.getOrNull(action.optInt("index", Int.MAX_VALUE))
    val placed = own.copy(parent = parent, tab = if (parent != null) null else tab ?: own.tab.takeIf { own.parent == null })
    now.copy(items = arranged(if (next == null) rest + placed else rest.flatMap { if (it === next) listOf(placed, it) else listOf(it) }))
}

/** Each folder before those in it, with the chats of all below and the muted folder around it. */
private fun arranged(items: List<ChatFolder>): List<ChatFolder> {
    val inside = items.groupBy { it.parent }
    val found = mutableListOf<ChatFolder>()
    fun go(parent: String?, quiet: String?) {
        for (folder in inside[parent].orEmpty()) {
            val at = found.size
            found += folder
            go(folder.id, if (folder.muted) folder.id else quiet)
            val chats = found.subList(at + 1, found.size).filter { it.parent == folder.id }.flatMapTo(folder.chats.toMutableSet()) { it.all }
            found[at] = folder.copy(all = chats, mutedIn = quiet)
        }
    }
    go(null, null)
    return found
}

@Composable
internal fun rememberFolderTree(store: FolderStore, plugins: PluginStore): FolderTree {
    val context = LocalContext.current.applicationContext
    val frames = rememberCoroutineScope()
    // A move goes on when the page is left.
    val scope = LocalLifecycleOwner.current.lifecycleScope
    val list = androidx.compose.foundation.lazy.rememberLazyListState()
    return remember(store) { FolderTree(store, plugins, list, frames, scope, context) }
}

@Stable
internal class FolderTree(val store: FolderStore, private val plugins: PluginStore, val list: LazyListState,
                          private val frames: CoroutineScope, private val scope: CoroutineScope, context: Context) {
    private val kept = context.getSharedPreferences("folder_tree", Context.MODE_PRIVATE)
    private var closed by mutableStateOf(kept.getStringSet(store.account, null).orEmpty().toSet())

    /** The moves that the library hasn't answered yet, the oldest first. */
    private val moves = mutableStateListOf<Move>()
    private val turn = Mutex()

    var held by mutableStateOf<HeldFolder?>(null)
        private set
    var target by mutableStateOf<DropTarget?>(null)
        private set
    /** In the list, as the finger is seen from there. */
    var finger by mutableStateOf(Offset.Zero)
        private set
    /** It has left the place where it took the folder. */
    var moved = false
        private set
    var landing by mutableStateOf<Landing?>(null)
        private set
    /** The folder that was just let go. It is in its new place at once, while the others glide. */
    var still by mutableStateOf<String?>(null)
        private set
    /** Why a folder is back in its place. */
    var notice by mutableStateOf<String?>(null)
    var query by mutableStateOf("")
    val searching get() = query.isNotBlank()

    // Given by the page.
    var density = Density(1f)
    var backwards = false
    var slop = 0f
    var feel: (Feel) -> Unit = {}

    enum class Feel { LIFT, TARGET, DROP }

    /** The folders with all that was moved here, whether or not the library has answered. */
    private val latest by derivedStateOf {
        store.state?.let { state -> moves.fold(state) { now, move -> now.after(move) } }
    }
    val folders get() = held?.folders ?: latest
    private val headings get() = folderTabs() && plugins.tabs.isNotEmpty()
    private val tabs get() = if (headings) listOf(IN_CHATS) + plugins.tabs else listOf(IN_CHATS)

    private fun Folders.after(move: Move) = move.actions(this, headings)?.let { placing(staying(it, plugins.tabs)) } ?: this
    private fun Folders.tab(folder: ChatFolder) = if (headings) tabOf(folder, plugins.tabs) ?: IN_CHATS else IN_CHATS
    /** Those in [parent], or at the top of [tab]. */
    private fun Folders.there(parent: String?, tab: String) = inside(parent).filter { parent != null || tab(it) == tab }
    private fun name(tab: String) = plugins.apps.find { it.id == tab }?.name ?: "Chats"

    val lines by derivedStateOf(structuralEqualityPolicy()) {
        val now = folders ?: return@derivedStateOf emptyList()
        if (now.items.isEmpty() && !headings) return@derivedStateOf emptyList()
        val kids = now.items.groupBy { it.parent }
        tabs.flatMap { tab ->
            val rows = mutableListOf<TreeLine>()
            fun add(folders: List<ChatFolder>, level: Int): Unit = folders.forEach { folder ->
                val inner = kids[folder.id].orEmpty()
                val open = folder.id !in closed && folder.id != held?.folder?.id
                rows += TreeLine(tab, folder, level, inner.isNotEmpty(), open)
                if (open) add(inner, level + 1)
            }
            add(now.there(null, tab), 0)
            if (rows.isEmpty()) rows += TreeLine(tab)
            rows[0] = rows[0].copy(first = true)
            rows[rows.lastIndex] = rows.last().copy(last = true)
            if (headings) listOf(TreeLine(tab, heading = name(tab))) + rows else rows
        }
    }

    /** How far a level is set in. */
    val step by derivedStateOf {
        val deepest = folders?.run { items.maxOfOrNull { above(it).size } } ?: 0
        if (deepest < LEVELS) INDENT else INDENT * (LEVELS - 1) / deepest
    }

    fun open(id: String, open: Boolean) {
        closed = if (open) closed - id else closed + id
        val there = store.state?.items.orEmpty().mapTo(hashSetOf()) { it.id }
        kept.edit().putStringSet(store.account, closed.filterTo(hashSetOf()) { it in there }).apply()
    }

    // Holding a folder

    private fun shown(key: String) = list.layoutInfo.visibleItemsInfo.find { it.key == key }

    /** The middle of a row on screen. */
    fun middle(key: String) = shown(key)?.let { it.offset - list.layoutInfo.viewportStartOffset + it.size / 2f } ?: 0f

    /** The folder at [y] in the list. */
    fun at(y: Float): String? {
        val item = list.layoutInfo.run { visibleItemsInfo.find { y + viewportStartOffset >= it.offset && y + viewportStartOffset < it.offset + it.size } }
        val key = (item?.key as? String)?.removePrefix(FOUND) ?: return null
        return key.takeIf { folders?.named(it) != null }
    }

    fun lift(id: String, at: Offset): Boolean {
        val now = latest ?: return false
        val line = lines.find { it.key == id } ?: return false
        val folder = line.folder ?: return false
        val inner = now.within(id)
        val room = lines.count { it.folder != null && it.key != id && it.key in inner } * (shown(id)?.size ?: 0)
        moved = false
        finger = at
        notice = null
        store.changed = null
        landing = null
        target = null
        held = HeldFolder(now, folder, line.level, inner.size, room.toFloat(), at)
        feel(Feel.LIFT)
        return true
    }

    fun move(to: Offset) {
        val from = held?.from ?: return
        finger = to
        if (!moved && (to - from).getDistance() > slop) moved = true
    }

    /** For each frame while a folder is held, [seconds] after the last one. */
    fun follow(seconds: Float) {
        if (held == null || !moved) return
        val edge = with(density) { EDGE.toPx() }
        val height = list.layoutInfo.viewportSize.height
        val by = when {
            finger.y < edge -> finger.y - edge
            finger.y > height - edge -> finger.y - height + edge
            else -> 0f
        }
        if (by != 0f) list.dispatchRawDelta((by / edge).coerceIn(-1f, 1f) * with(density) { FASTEST.toPx() } * seconds)
        val now = aim()
        if (now?.spot != target?.spot && now != null) feel(Feel.TARGET)
        target = now
    }

    /** Whether [spot] is where the held folder is already. */
    fun own(spot: FolderSpot) = held?.let { held ->
        val folder = held.folder
        spot.parent == folder.parent && (spot.parent != null || spot.tab == held.folders.tab(folder)) &&
            held.folders.there(folder.parent, spot.tab).indexOfFirst { it.id == folder.id } == spot.index
    } == true

    /** The place for the held folder where the finger is. All is measured with the rows in their final places. */
    private fun aim(): DropTarget? {
        val held = held ?: return null
        val info = list.layoutInfo
        val outside = with(density) { OUTSIDE.toPx() }
        if (finger.y < -outside || finger.y > info.viewportSize.height + outside) return null
        val byKey = lines.associateBy { it.key }
        val shown = info.visibleItemsInfo.mapNotNull { item -> byKey[item.key]?.let { it to item } }
        val y = finger.y + info.viewportStartOffset
        val (line, item) = shown.firstOrNull { (_, item) -> y < item.offset + item.size } ?: shown.lastOrNull() ?: return null
        val rows = lines.filter { it.tab == line.tab && it.folder != null && it.folder.id != held.folder.id }
        fun without(parent: String?) = held.folders.there(parent, line.tab).filter { it.id != held.folder.id }
        val top = item.offset.toFloat()
        val bottom = top + item.size
        val part = (y - top) / item.size
        val before: Int
        val at: Float
        when {
            line.folder == null -> { before = 0; at = if (line.heading != null) bottom else top }
            line.folder.id == held.folder.id -> {
                before = lines.filter { it.tab == line.tab && it.folder != null }.indexOf(line)
                at = bottom
            }
            nestedFolders() && part in .25f..(.75f) ->
                return DropTarget(FolderSpot(line.tab, line.folder.id, without(line.folder.id).size), line.level + 1, 0f, line.folder.id)
            else -> {
                val after = part > if (nestedFolders()) .75f else .5f
                before = rows.indexOf(line) + if (after) 1 else 0
                at = if (after) bottom else top
            }
        }
        val prev = rows.getOrNull(before - 1)
        val least = rows.getOrNull(before)?.level ?: 0
        val most = if (prev == null || !nestedFolders()) 0 else if (prev.filled && !prev.open) prev.level else prev.level + 1
        val way = (finger.x - held.from.x) * if (backwards) -1 else 1
        val level = (held.level + (way / with(density) { step.toPx() }).roundToInt()).coerceIn(least, maxOf(least, most))
        val parent = if (level == 0) null else rows.take(before).last { it.level < level }.key
        val index = rows.take(before).count { it.level == level && it.folder?.parent == parent }
        return DropTarget(FolderSpot(line.tab, parent, index), level, at - info.viewportStartOffset, null)
    }

    fun cancel() {
        val was = held ?: return
        held = null
        target = null
        land(was)
    }

    fun drop() {
        val was = held ?: return
        val spot = (if (moved) aim() else null)?.spot?.takeUnless(::own) ?: return cancel()
        val top = top()
        held = null
        target = null
        if (!place(was.folders, was.folder, spot, top)) return land(was)
        still = was.folder.id
        frames.launch {
            repeat(2) { withFrameNanos { } }
            still = null
        }
        feel(Feel.DROP)
        land(was)
    }

    /** The topmost row on screen, and how much is in the list before the first line. */
    private fun top(): Pair<Any, Int>? {
        val shown = list.layoutInfo.visibleItemsInfo
        val keys = lines.map { it.key }
        val row = shown.find { it.key in keys } ?: return null
        return shown.first().key to row.index - keys.indexOf(row.key)
    }

    /** The list would go along with its topmost row when that is the one that moves, and hide one that comes right before it. */
    private fun stay(id: String, before: Pair<Any, Int>?) {
        val (top, fixed) = before ?: return
        val now = lines.map { it.key }
        val at = now.indexOf(id)
        val inner = folders?.within(id).orEmpty()
        if (top == id) list.requestScrollToItem(list.firstVisibleItemIndex, list.firstVisibleItemScrollOffset)
        else if (at >= 0 && now.indexOf(top) > at && (at until now.indexOf(top)).all { now[it] in inner })
            list.requestScrollToItem(at + fixed, list.firstVisibleItemScrollOffset)
    }

    private fun land(was: HeldFolder) {
        val next = Landing(was.folder, was.count, Animatable(0f))
        landing = next
        frames.launch {
            next.way.animateTo(1f, tween(180, easing = CubicBezierEasing(.2f, 0f, 0f, 1f)))
            if (landing === next) landing = null
        }
    }

    // Moving it

    /** Moves [folder], as it is in [folders], to [spot], and offers to undo it. False: that can't be any more. */
    private fun place(folders: Folders, folder: ChatFolder, spot: FolderSpot, top: Pair<Any, Int>?): Boolean {
        val there = folders.there(spot.parent, spot.tab).filter { it.id != folder.id }
        val tab = folders.tab(folder)
        val change = headings && spot.parent == null && (folder.parent != null || tab != spot.tab)
        val move = Move(folder.id, spot.parent, there.getOrNull(spot.index)?.id, there.getOrNull(spot.index - 1)?.id, spot.tab.takeIf { change })
        if (latest?.let { move.actions(it, headings) } == null) {
            notice = CHANGED
            return false
        }
        val siblings = folders.inside(folder.parent).map { it.id }
        val at = siblings.indexOf(folder.id)
        val back = Move(folder.id, folder.parent, siblings.getOrNull(at + 1), siblings.getOrNull(at - 1),
            if (folder.parent != null) null else folder.tab ?: tab.takeIf { change })
        val name = folders.named(spot.parent)?.name ?: name(spot.tab).takeIf { headings && tab != spot.tab }
        val said = FolderChange(when {
            spot.parent == folder.parent && (spot.parent != null || tab == spot.tab) -> "Order changed"
            name != null -> "Moved to “$name”"
            else -> "Moved out of “${folders.named(folder.parent)?.name}”"
        }, waits = true) { send(back, top()) == null }
        spot.parent?.let { open(it, true) }
        notice = null
        store.changed = said
        scope.launch(start = CoroutineStart.UNDISPATCHED) {
            val problem = send(move, top) ?: return@launch
            if (store.changed === said) store.changed = null
            notice = problem
        }
        return true
    }

    /** It shows at once, and is sent when those before it are done. Null: it is moved. Otherwise what to say. */
    private suspend fun send(move: Move, top: Pair<Any, Int>?): String? {
        moves += move
        stay(move.id, top)
        try {
            return turn.withLock {
                when (store.place { move.actions(it, headings) }) {
                    FolderStore.Placed.YES -> null
                    FolderStore.Placed.CHANGED -> CHANGED
                    FolderStore.Placed.NO -> "Couldn’t move the folder. Try again."
                }
            }
        } finally { moves -= move }
    }

    /** What can be done with a folder without dragging it. */
    fun steps(line: TreeLine): List<Step> {
        val now = folders ?: return emptyList()
        val folder = line.folder ?: return emptyList()
        val siblings = now.there(folder.parent, line.tab)
        val at = siblings.indexOfFirst { it.id == folder.id }
        fun step(way: Way, says: String, parent: String?, index: Int) = Step(way, says, folder, FolderSpot(line.tab, parent, index))
        return buildList {
            if (at > 0) add(step(Way.UP, "Move up", folder.parent, at - 1))
            if (at in 0 until siblings.lastIndex) add(step(Way.DOWN, "Move down", folder.parent, at + 1))
            if (nestedFolders()) {
                siblings.getOrNull(at - 1)?.let { add(step(Way.IN, "Move into “${it.name}”", it.id, now.inside(it.id).size)) }
                now.named(folder.parent)?.let { parent ->
                    add(step(Way.OUT, "Move out of “${parent.name}”", parent.parent, now.there(parent.parent, line.tab).indexOf(parent) + 1))
                }
            }
        }
    }

    fun go(step: Step) {
        if (held != null || !place(folders ?: return, step.folder, step.spot, top())) return
        frames.launch {
            withFrameNanos { }
            delay(250)
            // It is the one that the person has before them.
            val info = list.layoutInfo
            val row = shown(step.folder.id)
            val index = lines.indexOfFirst { it.key == step.folder.id }
            if (index >= 0 && (row == null || row.offset < 0 || row.offset + row.size > info.viewportEndOffset - info.afterContentPadding))
                list.animateScrollToItem(info.totalItemsCount - 1 - lines.size + index, -info.viewportSize.height / 3)
        }
    }

    enum class Way { UP, DOWN, IN, OUT }
    class Step(val way: Way, val says: String, val folder: ChatFolder, val spot: FolderSpot)

    companion object {
        const val FOUND = "found/"
        private const val CHANGED = "Your folders have just changed. Try again."
    }
}
