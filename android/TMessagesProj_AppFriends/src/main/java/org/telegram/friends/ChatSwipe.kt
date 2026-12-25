package org.telegram.friends

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.awaitHorizontalTouchSlopOrCancellation
import androidx.compose.foundation.gestures.horizontalDrag
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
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
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.launch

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
