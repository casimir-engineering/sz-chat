package org.telegram.friends

import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.*
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.zIndex
import kotlin.math.abs

// The order of the pinned chats, which the person makes: hold one, then move it. The hold selects the chat, as everywhere in
// the list, so this also works while others are selected. The order is the one of ChatIndex.pins, and is kept with it.

/** How fast the list follows a chat that is held beyond its edge, in a second. */
private val FOLLOW = 900.dp

/** Puts pinned chats into another order: hold one, then move it. */
@Stable
internal class PinDrag(private val list: LazyListState) {
    var key by mutableStateOf<String?>(null)
        private set
    private var from = 0
    private var way = 0f
    private var asked: Pair<Int, String>? = null
    private var top by mutableFloatStateOf(0f)

    private fun row(key: Any?) = list.layoutInfo.visibleItemsInfo.firstOrNull { it.key == key }

    fun at(y: Float) = list.layoutInfo.visibleItemsInfo.firstOrNull { y >= it.offset && y < it.offset + it.size }?.key as? String

    fun begin(id: String) {
        from = row(id)?.offset ?: return
        top = from.toFloat()
        way = 0f
        asked = null
        key = id
    }

    /** The pinned chat whose place it takes now. */
    fun move(by: Float, pins: Collection<String>): String? {
        val own = row(key) ?: return null
        way = by
        top = from + by
        val bottom = top + own.size
        val others = list.layoutInfo.visibleItemsInfo.filter { it.key != key && it.key in pins }
        val other = (others.lastOrNull { it.index > own.index && bottom > it.offset + it.size * .6f }
            ?: others.firstOrNull { it.index < own.index && top < it.offset + it.size * .4f })?.key as? String ?: return null
        // Until the list shows the change, asking again would undo it.
        val step = own.index to other
        if (step == asked) return null
        asked = step
        // The list would otherwise go along with its topmost chat, and leave the held one behind.
        list.requestScrollToItem(list.firstVisibleItemIndex, list.firstVisibleItemScrollOffset)
        return other
    }

    /** Scrolls while the chat is held beyond the edge and pinned ones follow there. [most]: how far at once. */
    fun follow(most: Float, pins: List<String>): String? {
        val own = row(key) ?: return null
        val info = list.layoutInfo
        val above = info.viewportStartOffset - top
        val below = top + own.size - (info.viewportEndOffset - info.afterContentPadding)
        val by = when {
            above > 0 && key != pins.firstOrNull() -> -above
            below > 0 && key != pins.lastOrNull() -> below
            else -> return null
        }
        list.dispatchRawDelta((by / own.size).coerceIn(-1f, 1f) * most)
        return move(way, pins)
    }

    fun end() { key = null }

    /** How far the held chat is from its place in the list. */
    fun shift() = row(key)?.let { top - it.offset } ?: 0f
}

/**
 * On the list itself, whose rows move while one is dragged. [touch] is called as a pinned chat is touched. What it returns is
 * called when the chat begins to move, and says whether it may.
 */
internal fun Modifier.dragPins(drag: PinDrag, pins: List<String>, enabled: Boolean, touch: () -> () -> Boolean, move: (String, String) -> Unit, end: () -> Unit): Modifier = composed {
    val order by rememberUpdatedState(pins)
    val on by rememberUpdatedState(enabled)
    val touched by rememberUpdatedState(touch)
    val moved by rememberUpdatedState(move)
    val ended by rememberUpdatedState(end)
    val speed = with(LocalDensity.current) { FOLLOW.toPx() }
    val held = drag.key
    if (held != null) LaunchedEffect(drag, held, speed) {
        var last = withFrameNanos { it }
        while (true) {
            val now = withFrameNanos { it }
            drag.follow(speed * ((now - last) / 1e9f).coerceAtMost(.05f), order)?.let { moved(held, it) }
            last = now
        }
    }
    // The list itself moves as the hold selects the chat, since the tabs above it go. The finger is measured in the window.
    val place = remember { arrayOfNulls<LayoutCoordinates>(1) }
    onGloballyPositioned { place[0] = it }.pointerInput(drag) {
        fun height(change: PointerInputChange) =
            place[0]?.takeIf { it.isAttached }?.localToWindow(change.position)?.y ?: change.position.y
        awaitEachGesture {
            val down = awaitFirstDown(requireUnconsumed = false, PointerEventPass.Initial)
            val id = drag.at(down.position.y)
            if (!on || id == null || id !in order || order.size < 2) return@awaitEachGesture
            val start = height(down)
            val begin = touched()
            val left = withTimeoutOrNull(viewConfiguration.longPressTimeoutMillis) {
                while (true) {
                    val event = awaitPointerEvent(PointerEventPass.Initial)
                    val change = event.changes.firstOrNull { it.id == down.id }
                    if (change == null || !change.pressed || event.changes.size > 1 ||
                        (change.position - down.position).getDistance() > viewConfiguration.touchSlop) break
                }
                true
            }
            if (left != null) return@awaitEachGesture
            try {
                while (true) {
                    val change = awaitPointerEvent(PointerEventPass.Initial).changes.firstOrNull { it.id == down.id }
                    if (change == null || !change.pressed) break
                    val way = height(change) - start
                    if (drag.key == null && abs(way) > viewConfiguration.touchSlop) {
                        if (!begin()) break
                        drag.begin(id)
                    }
                    if (change.positionChanged()) change.consume()
                    if (drag.key != null) drag.move(way, order)?.let { moved(id, it) }
                }
            } finally {
                if (drag.key != null) {
                    drag.end()
                    ended()
                }
            }
        }
    }
}

/** How the held chat looks. */
@Composable
internal fun Modifier.held(drag: PinDrag) = zIndex(1f).graphicsLayer { translationY = drag.shift() }.shadow(6.dp)
    .background(MaterialTheme.colorScheme.surface)

/** The same for who can't drag: a pinned chat offers to change places with the one above or below it. */
internal fun Modifier.pinMoves(id: String, pins: List<String>, move: (String, String) -> Unit): Modifier {
    val at = pins.indexOf(id)
    if (at < 0 || pins.size < 2) return this
    return semantics {
        customActions = listOfNotNull(
            pins.getOrNull(at - 1)?.let { CustomAccessibilityAction("Move up") { move(id, it); true } },
            pins.getOrNull(at + 1)?.let { CustomAccessibilityAction("Move down") { move(id, it); true } })
    }
}

/** Gives [id] the place of [other] among the pinned chats. Those that aren't in this list keep theirs. */
internal fun ChatIndex.movePin(id: String, other: String): ChatIndex {
    val from = pins.indexOf(id)
    val to = pins.indexOf(other)
    if (from < 0 || to < 0 || from == to) return this
    return copy(pins = pins.toMutableList().apply { add(to, removeAt(from)) })
}
