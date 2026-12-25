package org.telegram.friends

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.awaitHorizontalTouchSlopOrCancellation
import androidx.compose.foundation.gestures.horizontalDrag
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.*
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.zIndex
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.launch
import kotlin.math.abs

/** What a swipe does. With [leaves], the chat goes off the list. */
internal class SwipeChoice(val icon: Int, val label: String, val color: Color, val leaves: Boolean = false, val act: () -> Unit)

internal val SwipePin = Color(0xFF3E8E5A)
internal val SwipeArchive = Color(0xFF5B7086)
private val NEAR = 72.dp
private val FAR = 176.dp

/**
 * A chat that can be pushed to the right: a short way for [near], further for [far]. Pushing to the left stays with the
 * tabs. Letting go before the first mark does nothing.
 */
@Composable
internal fun SwipeRow(near: SwipeChoice?, far: SwipeChoice?, modifier: Modifier = Modifier, content: @Composable () -> Unit) {
    if (near == null || far == null) { Box(modifier) { content() }; return }
    val offset = remember { Animatable(0f) }
    val haptic = LocalHapticFeedback.current
    val first by rememberUpdatedState(near)
    val second by rememberUpdatedState(far)
    var reached by remember { mutableIntStateOf(0) }
    val gesture = Modifier.pointerInput(Unit) {
        val marks = listOf(NEAR.toPx(), FAR.toPx())
        coroutineScope { awaitEachGesture {
            val down = awaitFirstDown(requireUnconsumed = false)
            var way = 0f
            // Only to the right is taken. What isn't goes on to the tabs, or to scrolling.
            val start = awaitHorizontalTouchSlopOrCancellation(down.id) { change, over ->
                if (over > 0) { change.consume(); way = over }
            } ?: return@awaitEachGesture
            fun move(by: Float) {
                way = (way + by).coerceAtLeast(0f)
                val at = marks.count { way >= it }
                if (at != reached) haptic.performHapticFeedback(HapticFeedbackType.GestureThresholdActivate)
                reached = at
                val shown = way.coerceAtMost(size.width.toFloat())
                launch { offset.snapTo(shown) }
            }
            move(0f)
            val ended = horizontalDrag(start.id) { move(it.positionChange().x); it.consume() }
            val choice = if (!ended) null else when (reached) { 0 -> null; 1 -> first; else -> second }
            launch {
                if (choice?.leaves == true) offset.animateTo(size.width.toFloat(), tween(160))
                else offset.animateTo(0f, tween(180))
                reached = 0
                choice?.act?.invoke()
            }
        } }
    }
    Box(modifier.clipToBounds().then(gesture)) {
        val moved by remember { derivedStateOf { offset.value > 0f } }
        if (moved) {
            val choice = if (reached == 2) far else near
            val color = if (reached == 0) MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = .55f) else choice.color
            Row(Modifier.matchParentSize().background(color).padding(start = 22.dp).clearAndSetSemantics { },
                Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
                Icon(painterResource(choice.icon), null, Modifier.size(26.dp), tint = Color.White)
                // Uncovered as the row moves away.
                Text(choice.label, color = Color.White, fontSize = 15.sp, fontWeight = FontWeight.Medium, maxLines = 1)
            }
        }
        Column(Modifier.graphicsLayer { translationX = offset.value }
            .then(if (moved) Modifier.background(MaterialTheme.colorScheme.surface) else Modifier)) { content() }
    }
}

/** Puts pinned chats into another order: hold one, then move it. */
@Stable
internal class PinDrag(private val list: LazyListState) {
    var key by mutableStateOf<String?>(null)
        private set
    private var from = 0
    private var top by mutableFloatStateOf(0f)

    private fun row(key: Any?) = list.layoutInfo.visibleItemsInfo.firstOrNull { it.key == key }

    fun at(y: Float) = list.layoutInfo.visibleItemsInfo.firstOrNull { y >= it.offset && y < it.offset + it.size }?.key as? String

    fun begin(id: String) {
        from = row(id)?.offset ?: return
        top = from.toFloat()
        key = id
    }

    /** The pinned chat whose place it takes now. */
    fun move(by: Float, pins: Collection<String>): String? {
        val own = row(key) ?: return null
        top = from + by
        val bottom = top + own.size
        val others = list.layoutInfo.visibleItemsInfo.filter { it.key != key && it.key in pins }
        return (others.lastOrNull { it.index > own.index && bottom > it.offset + it.size * .6f }
            ?: others.firstOrNull { it.index < own.index && top < it.offset + it.size * .4f })?.key as? String
    }

    fun end() { key = null }

    /** How far the held chat is from its place in the list. */
    fun shift() = row(key)?.let { top - it.offset } ?: 0f
}

/** On the list itself, whose rows move while one is dragged. */
internal fun Modifier.dragPins(drag: PinDrag, pins: List<String>, enabled: Boolean, begin: () -> Unit, move: (String, String) -> Unit, end: () -> Unit): Modifier = composed {
    val order by rememberUpdatedState(pins)
    val on by rememberUpdatedState(enabled)
    val started by rememberUpdatedState(begin)
    val moved by rememberUpdatedState(move)
    val ended by rememberUpdatedState(end)
    pointerInput(drag) {
        awaitEachGesture {
            val down = awaitFirstDown(requireUnconsumed = false, PointerEventPass.Initial)
            val id = drag.at(down.position.y)
            if (!on || id == null || id !in order || order.size < 2) return@awaitEachGesture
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
                    val way = change.position.y - down.position.y
                    if (drag.key == null && abs(way) > viewConfiguration.touchSlop) {
                        drag.begin(id)
                        started()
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
    .background(MaterialTheme.colorScheme.surface)

/** Gives [id] the place of [other] among the pinned chats. */
internal fun ChatIndex.movePin(id: String, other: String): ChatIndex {
    val from = pins.indexOf(id)
    val to = pins.indexOf(other)
    if (from < 0 || to < 0 || from == to) return this
    return copy(pins = pins.toMutableList().apply { add(to, removeAt(from)) })
}
