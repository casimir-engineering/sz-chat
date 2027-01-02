package org.telegram.friends

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import org.json.JSONObject

internal fun readingEarlier(index: Int, offset: Int, nearEnd: Int) =
    index > 0 || offset > nearEnd

// With reverseLayout, stable item keys move the old first item to index 1
// during measurement. Capture the PREVIOUS position before that happens and
// opt out of key anchoring when following the tail or when its row key moved into an album.
@Composable
internal fun followMessages(
    list: LazyListState,
    history: List<JSONObject>,
    sent: Int,
    highlight: String = "",
    // A window that only follows the last one downwards. Nobody asked for its message.
    quiet: String? = null,
    height: Dp = 0.dp,
): Boolean {
    val density = LocalDensity.current
    val threshold = with(density) { 40.dp.roundToPx() }
    val away by remember(list, threshold) {
        derivedStateOf { readingEarlier(list.firstVisibleItemIndex, list.firstVisibleItemScrollOffset, threshold) }
    }
    val newest = history.firstOrNull()?.string("item_id")
    val cursor = remember(list) { ChatCursor() }
    // The line above the new messages goes to the top, with a little of what was read before.
    val below = with(density) { (height - 10.dp - NEW_LINE - 64.dp).coerceAtLeast(0.dp).roundToPx() }
    DisposableEffect(list, history, sent, highlight) {
        val scrolling = list.isScrollInProgress
        val target = cursor.move(newest, sent, highlight, away || scrolling, cursor.atEntry && history.any(::isNewLine), quiet)
        if (target != null) {
            val index = if (target.isEmpty()) 0 else history.indexOfFirst { row -> row.string("item_id") == target || row.entries("items").any { it.string("item_id") == target } }
            if (index >= 0) list.requestScrollToItem(index, if (target == NEW) -below else 0)
        } else if (away && !scrolling) {
            val index = list.firstVisibleItemIndex
            val key = list.layoutInfo.visibleItemsInfo.firstOrNull { it.index == index }?.key as? String
            if (key != null && history.getOrNull(index)?.string("item_id") != key) {
                val moved = rowOf(history, key)
                // An older photo can become the first in this album and give the row a new key.
                if (moved >= 0 && history[moved].string("item_id") != key)
                    list.requestScrollToItem(moved, list.firstVisibleItemScrollOffset)
            }
        }
        onDispose {}
    }
    return away
}

internal class ChatCursor {
    private var latest: String? = null
    private var submissions = 0
    private var highlighted = ""
    val atEntry get() = latest == null

    // Empty is the newest item. Null lets stable keys preserve a reader's
    // position. A search result is jumped to once, not on every update.
    // A chat with new messages opens at the first of them, wherever it was left.
    fun move(newest: String?, sent: Int, highlight: String, reading: Boolean, new: Boolean = false, quiet: String? = null): String? {
        val jump = when {
            latest == null && new && highlight.isBlank() && sent == submissions -> NEW
            sent != submissions -> ""
            highlight.isNotBlank() && highlight != highlighted -> highlight.takeIf { it != quiet }
            newest != null && newest != latest && !reading -> ""
            else -> null
        }
        highlighted = highlight
        latest = newest
        submissions = sent
        return jump
    }
}

private const val NEW = "new/"
private val NEW_LINE = 30.dp
private val line = JSONObject().put("kind", "new").put("item_id", NEW)

internal fun isNewLine(row: JSONObject) = row.string("kind") == "new"

/** So many messages are looked through for the first new one. A chat with more opens at the oldest of these. */
private const val MOST_NEW = 1000

/** What is new in an open chat: what was unread when the person came, and what arrived further down since. */
@Stable
internal class ChatPlace(private val unread: Int, private val most: Int) {
    private var from: String? = null
    private var first: String? = null
    private var whole = false
    private var known = emptySet<String>()
    private var later = false
    private var below by mutableStateOf(emptyMap<String, Int>())
    private var ids = emptyList<String>()

    /** False until the first new message is among those loaded: then the chat can be shown at it. */
    var ready by mutableStateOf(unread == 0)
        private set

    fun show() { ready = true }

    /** How many incoming messages of the unread ones aren't loaded yet. */
    fun missing(items: List<JSONObject>) = if (whole || unread == 0) 0 else
        (minOf(unread, most) - items.filter(::incoming).sumOf(::messages)).coerceAtLeast(0)

    /** The rows to show, newest first, with the line above the first new message. */
    fun rows(items: List<JSONObject>, more: Boolean, line: Boolean): List<JSONObject> {
        if (unread == 0 || items.isEmpty()) return items
        if (!whole) {
            if (from == null) from = items.firstOrNull(::incoming)?.string("item_id")
            val start = items.indexOfFirst { it.string("item_id") == from }.coerceAtLeast(0)
            var left = unread
            for (item in items.drop(start)) if (incoming(item)) {
                first = item.string("item_id")
                left -= messages(item)
                if (left <= 0) break
            }
            whole = left <= 0 || !more
        }
        if (whole || missing(items) == 0) ready = true
        val at = items.indexOfFirst { it.string("item_id") == first }
        return if (!line || !ready || at < 0) items else items.take(at + 1) + org.telegram.friends.line + items.drop(at + 1)
    }

    /** [hasLater]: newer messages exist that aren't loaded, after a search for example. */
    fun arrived(rows: List<JSONObject>, hasLater: Boolean) {
        ids = rows.map { it.string("item_id") }
        val fresh = when {
            hasLater || later -> emptyList()
            known.isEmpty() -> rows.takeWhile { !isNewLine(it) }.takeIf { it.size < rows.size }.orEmpty()
            else -> rows.takeWhile { it.string("item_id") !in known }.takeIf { it.size < rows.size }.orEmpty()
        }.filter(::incoming).associate { it.string("item_id") to messages(it) }
        known = ids.toSet()
        below = if (hasLater) emptyMap() else (below + fresh).filterKeys(known::contains)
        later = hasLater
    }

    /** Everything from [key] up has been on screen. */
    fun seen(key: Any?) {
        if (below.isEmpty()) return
        val at = ids.indexOf(key)
        if (at >= 0) below = ids.take(at).toSet().let { newer -> below.filterKeys(newer::contains) }
    }

    val count get() = below.values.sum()

    private fun incoming(item: JSONObject) = item.string("direction") == "in" && item.string("kind") in setOf("message", "transfer", "album")

    // Several photos can be one row.
    private fun messages(row: JSONObject) = row.optJSONArray("items")?.length() ?: 1
}

/** [unread]: how many messages the list of chats says are new. Counts only when the chat is opened, not when the person
 *  comes back from a page over it. */
@Composable
internal fun rememberChatPlace(id: String, unread: Int, most: Int = MOST_NEW): ChatPlace {
    val place = remember(id) { ChatPlace(unread, most) }
    if (!place.ready) LaunchedEffect(place) {
        delay(4000)
        place.show()
    }
    return place
}

/** Follows what is on screen, for the number on the button. */
@Composable
internal fun ChatPlace.Follow(list: LazyListState, rows: List<JSONObject>, hasLater: Boolean, depth: ChatDepth?) {
    LaunchedEffect(this, list, rows, hasLater) {
        arrived(rows, hasLater)
        snapshotFlow { list.layoutInfo.visibleItemsInfo.run { firstOrNull { it.offset + it.size > 0 }?.key to lastOrNull()?.index } }.collect { (key, row) ->
            seen(key)
            if (row != null) depth?.reads(row, hasLater)
        }
    }
}

/** Loads the messages before those shown, well before the person gets there. */
internal class Earlier {
    var failed by mutableStateOf(false)

    suspend fun load(pages: Int, page: suspend () -> Unit) {
        try { repeat(pages) { page() } }
        catch (cancel: CancellationException) { throw cancel }
        catch (_: Exception) { failed = true }
    }
}

private const val PAGE = 50

/**
 * How far back a chat was loaded. Each time the app or the chat comes back, the library starts again with the newest
 * messages. Until as much is loaded as before, those stay away, or the person would lose their place.
 */
internal class ChatDepth(private val pages: MutableIntState) {
    private var later = false
    private var until = 0L
    /** While less is loaded than before. */
    var waiting by mutableStateOf(pages.intValue > 0)
        private set

    suspend fun page(load: suspend () -> Unit) {
        load()
        if (later) pages.intValue++
    }

    /** Only as far as the person reads now: at the newest message nothing has to be loaded again. */
    fun reads(row: Int, hasLater: Boolean) {
        later = hasLater
        if (!waiting && !hasLater) pages.intValue = (row + 10) / PAGE
    }

    fun reset() { pages.intValue = 0; waiting = false }

    val loaded get() = pages.intValue

    /** After a jump that led nowhere: as much as before it. */
    fun back(before: Int) { pages.intValue = before }

    fun begin() {
        waiting = pages.intValue > 0
        until = android.os.SystemClock.uptimeMillis() + 2500
    }

    /** Loads what was there before, with the last frame that came meanwhile if that fails. */
    suspend fun again(load: suspend () -> Unit, show: () -> Unit) {
        if (!waiting) return
        try {
            repeat(pages.intValue) { load() }
            delay((until - android.os.SystemClock.uptimeMillis()).coerceAtLeast(0))
        } catch (cancel: CancellationException) { throw cancel }
        catch (_: Exception) { /* Then with what there is. */ }
        if (waiting) { waiting = false; show() }
    }

    /** Whether to show this frame. */
    fun accept(rows: org.json.JSONArray?, more: Boolean): Boolean {
        if (!waiting) return true
        val count = (0 until (rows?.length() ?: 0)).count { rows?.optJSONObject(it)?.string("kind") != "day" }
        val enough = pages.intValue * PAGE + 1
        if (more && count < if (later) minOf(enough, 290) else enough) return false
        waiting = false
        return true
    }
}

@Composable
internal fun rememberChatDepth(id: String): ChatDepth {
    val pages = androidx.compose.runtime.saveable.rememberSaveable(id) { mutableIntStateOf(0) }
    return remember(id) { ChatDepth(pages) }
}

/** [missing]: how many new messages aren't loaded yet. */
@Composable
internal fun rememberEarlier(list: LazyListState, rows: List<JSONObject>, more: Boolean, missing: Int, page: suspend () -> Unit): Earlier {
    val earlier = remember(list) { Earlier() }
    val near by remember(list) {
        derivedStateOf { list.layoutInfo.run { totalItemsCount > 0 && (visibleItemsInfo.lastOrNull()?.index ?: 0) >= totalItemsCount - 25 } }
    }
    // What was loaded shows as a new oldest message, and then it looks again.
    LaunchedEffect(earlier, earlier.failed, near, more, missing > 0, rows.lastOrNull { it.string("kind") != "day" }?.string("item_id")) {
        if (more && !earlier.failed) {
            if (missing > 0) earlier.load((missing + PAGE - 1) / PAGE, page)
            else if (near) earlier.load(2, page)
        }
    }
    return earlier
}

/** After a jump to an older message, the newer ones follow while the person scrolls down to them. */
@Composable
internal fun LoadLater(list: LazyListState, rows: List<JSONObject>, more: Boolean, around: (String) -> Unit) {
    val near by remember(list) {
        derivedStateOf { list.isScrollInProgress && list.layoutInfo.run { totalItemsCount > 0 && (visibleItemsInfo.firstOrNull()?.index ?: 9) < 6 } }
    }
    val show by rememberUpdatedState(around)
    val newest = rows.firstOrNull()?.string("item_id")
    LaunchedEffect(near, more, newest) { if (near && more && newest != null) show(newest) }
}

/** On the way to the message [to], until its part of the chat is there: where the person was, with as many [pages] loaded. */
internal class Jump(val to: String, val from: String?, val pages: Int)

/** Marks the message somebody was taken to for a moment. If the mark stayed, the message would look selected. */
internal class JumpMark {
    /** The message whose mark is over. */
    var over by mutableStateOf<String?>(null)
        private set
    private var turn by mutableIntStateOf(0)
    private var done = 0

    /** To the message where the chat already is: there is nothing to load, only to show again. */
    fun again() { turn++ }

    @Composable
    fun Follow(list: LazyListState, rows: List<JSONObject>, target: String) {
        LaunchedEffect(target, turn) {
            if (target.isEmpty()) return@LaunchedEffect
            over = null
            delay(2000)
            over = target
        }
        LaunchedEffect(turn) {
            if (turn == done) return@LaunchedEffect
            done = turn
            val at = rowOf(rows, target)
            if (at >= 0) list.animateScrollToItem(at)
        }
    }
}

/** Without the mark of a message that was found, for the one [LoadLater] asked for. */
internal fun unmarked(items: List<JSONObject>, quiet: String?) = if (quiet == null) items else
    items.map { if (it.string("item_id") == quiet && it.optBoolean("highlighted")) JSONObject(it.toString()).put("highlighted", false) else it }

/** Above the oldest message shown, while there are earlier ones. */
@Composable
internal fun EarlierRow(earlier: Earlier) {
    Box(Modifier.fillMaxWidth().height(48.dp), Alignment.Center) {
        if (earlier.failed) TextButton({ earlier.failed = false }, Modifier.onPhoto()) { Text("Show earlier messages") }
        else CircularProgressIndicator(Modifier.onPhoto().size(22.dp), strokeWidth = 2.dp)
    }
}

@Composable
internal fun NewMessagesLine() {
    Box(Modifier.fillMaxWidth().height(NEW_LINE).background(Tones.service.now), Alignment.Center) {
        Text("New messages", style = Texts.dateLine, color = Tones.serviceText.now, maxLines = 1)
    }
}

/** The day of the topmost message, while the person scrolls. The day's own row takes its place when it gets there. */
@Composable
internal fun BoxScope.DayAtTop(list: LazyListState, rows: List<JSONObject>) {
    val days = remember(rows) {
        val found = HashMap<Any, Pair<String, String>>()
        var day: Pair<String, String>? = null
        for (row in rows.asReversed()) {
            if (row.string("kind") == "day") day = row.string("item_id") to row.string("label")
            day?.let { found[row.string("item_id")] = it }
        }
        found
    }
    val current by rememberUpdatedState(days)
    val day by remember(list) {
        derivedStateOf {
            val shown = list.layoutInfo.visibleItemsInfo
            // What is behind the name of the chat doesn't count.
            val end = list.layoutInfo.run { viewportEndOffset - afterContentPadding }
            val top = shown.lastOrNull { it.key in current && it.offset < end } ?: return@derivedStateOf null
            val (key, label) = current.getValue(top.key)
            val itself = shown.lastOrNull { it.key == key }
            label.takeIf { itself == null || itself.offset + itself.size > end }
        }
    }
    var moving by remember { mutableStateOf(false) }
    LaunchedEffect(list) {
        snapshotFlow { list.isScrollInProgress }.collectLatest {
            if (!it) delay(1200)
            moving = it
        }
    }
    var label by remember { mutableStateOf("") }
    day?.let { label = it }
    AnimatedVisibility(moving && day != null, Modifier.align(Alignment.TopCenter).padding(top = 4.dp).clearAndSetSemantics { }, fadeIn(), fadeOut()) {
        ServiceLine(label.asLabel())
    }
}

/** Back to the newest message, with the number of new ones further down. */
@Composable
internal fun BoxScope.NewestMessages(count: Int = 0, show: () -> Unit) {
    RoundChatButton(R.drawable.pagedown, when (count) {
        0 -> "Newest messages"
        1 -> "Newest messages, 1 new"
        else -> "Newest messages, $count new"
    }, Modifier.align(Alignment.BottomEnd).keepClear(), count, show)
}
