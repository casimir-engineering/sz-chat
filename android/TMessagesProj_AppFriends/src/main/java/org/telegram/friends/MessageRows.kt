package org.telegram.friends

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.InteractionSource
import androidx.compose.foundation.interaction.PressInteraction
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.LocalContentColor
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Outline
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalViewConfiguration
import androidx.compose.ui.platform.ViewConfiguration
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.DpSize
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import org.json.JSONObject

// How the messages of a chat stand together: what one person wrote in a row looks like one piece.

/** Where a message stands among those that the same person sent one after the other. */
internal enum class Place(val first: Boolean, val last: Boolean) { ALONE(true, true), FIRST(true, false), MIDDLE(false, false), LAST(false, true) }

private const val TOGETHER = 5 * 60_000L

internal fun writer(item: JSONObject): String? = when {
    item.string("kind") !in setOf("message", "transfer", "album") -> null
    item.string("direction") == "out" -> "out"
    else -> "in " + item.string("sender_id").ifEmpty { item.string("sender") }
}

private val clock = Regex("([0-9]{1,2}):([0-9]{2})")
internal fun minutes(item: JSONObject) = clock.matchEntire(item.string("time_label"))?.destructured?.let { (h, m) -> h.toInt() * 60 + m.toInt() }

/** The place of each message by its ID, for a chat with the newest message first. */
internal fun placesOf(history: List<JSONObject>): Map<String, Place> {
    // Whether each one goes on where the one before it, further down this list, ended.
    val joined = BooleanArray(history.size)
    var known: Int? = null
    for (at in history.indices.reversed()) {
        val item = history[at]
        val who = writer(item)
        val now = minutes(item)
        if (who == null) { known = null; continue }
        val before = history.getOrNull(at + 1)
        if (before != null && writer(before) == who) {
            val sent = item.optLong("sent_ms")
            val earlier = before.optLong("sent_ms")
            val last = known
            joined[at] = when {
                sent > 0 && earlier > 0 -> sent - earlier in 0..TOGETHER
                // The library leaves out the time of a message that came soon after another.
                now == null -> true
                else -> last != null && now - last in 0..5
            }
        }
        if (now != null) known = now
    }
    return buildMap(history.size) {
        history.forEachIndexed { at, item ->
            val first = !joined[at]
            val last = at == 0 || !joined[at - 1]
            put(item.string("item_id"), if (first) if (last) Place.ALONE else Place.FIRST else if (last) Place.LAST else Place.MIDDLE)
        }
    }
}

/** The space beside a bubble that its tail needs. Every bubble has it, so that all of them line up. */
internal val TAIL = 6.dp

/** The outline of a bubble: a tail on the last one of a person, and small corners where the next one follows. */
internal data class BubbleShape(val outgoing: Boolean, val place: Place, val radius: Dp) : Shape {
    override fun createOutline(size: Size, layoutDirection: LayoutDirection, density: Density): Outline = with(density) {
        val right = outgoing != (layoutDirection == LayoutDirection.Rtl)
        val round = minOf(radius.toPx(), size.height / 2)
        val near = minOf(Sizes.bubbleNear.toPx(), round)
        val above = if (place.first) round else near
        val edge = size.width - TAIL.toPx()
        // Drawn with the tail on the right.
        val path = Path()
        if (place.last) {
            path.moveTo(edge + 5.4f.dp.toPx(), size.height)
            path.lineTo(round, size.height)
        } else {
            path.moveTo(edge, size.height - near)
            path.arcTo(Rect(edge - 2 * near, size.height - 2 * near, edge, size.height), 0f, 90f, false)
            path.lineTo(round, size.height)
        }
        path.arcTo(Rect(0f, size.height - 2 * round, 2 * round, size.height), 90f, 90f, false)
        path.arcTo(Rect(0f, 0f, 2 * round, 2 * round), 180f, 90f, false)
        path.arcTo(Rect(edge - 2 * above, 0f, edge, 2 * above), 270f, 90f, false)
        if (place.last) path.arcTo(Rect(edge, size.height - 21.dp.toPx(), edge + 13.dp.toPx(), size.height - 1.dp.toPx()), 180f, -83f, false)
        path.close()
        if (!right) path.transform(androidx.compose.ui.graphics.Matrix().apply { translate(size.width, 0f); scale(-1f, 1f) })
        Outline.Generic(path)
    }
}

/** The ground of a message. It cuts nothing off along this outline, for that is costly to draw and only the mark of a [touch] goes that far. */
@Composable
internal fun Bubble(shape: Shape, color: Color, ink: Color, modifier: Modifier = Modifier, touch: InteractionSource? = null, held: @Composable () -> Unit) {
    val cut = remember { mutableStateOf(false) }
    if (touch != null) LaunchedEffect(touch) {
        touch.interactions.collectLatest {
            if (it is PressInteraction.Press) cut.value = true
            else if (it is PressInteraction) { delay(700); cut.value = false } // Until the mark has faded.
        }
    }
    CompositionLocalProvider(LocalContentColor provides ink) {
        Box(modifier.graphicsLayer { this.shape = shape; clip = cut.value }.background(color, shape), propagateMinConstraints = true) { held() }
    }
}

@Composable
internal fun bubbleShape(outgoing: Boolean, place: Place): Shape = BubbleShape(outgoing, place, LocalAppearance.current.radius.dp)

/** The space around what a bubble holds. */
internal fun bubblePadding(outgoing: Boolean, sticker: Boolean = false) =
    // A sticker has no bubble, so its own edge lines up with those of the others.
    if (sticker) PaddingValues(9.dp, 7.dp) else PaddingValues(start = if (outgoing) 11.dp else 11.dp + TAIL, top = 7.dp, end = if (outgoing) 11.dp + TAIL else 11.dp, bottom = 7.dp)

// Friends by their chat, so that a group finds their pictures.
private object Faces {
    private var from: JSONObject? = null
    private var all = emptyMap<String, JSONObject>()
    fun of(list: JSONObject?): Map<String, JSONObject> {
        if (list !== from) {
            all = list?.entries("rows").orEmpty().mapNotNull { row -> row.optJSONObject("avatar")?.let { row.string("conversation_id") to it } }.toMap()
            from = list
        }
        return all
    }
}

internal val SENDER = 38.dp

/** Takes only the touches on itself. Others also take those close by, here the ones meant for the message under a name. */
@Composable
internal fun OnlyItself(content: @Composable () -> Unit) {
    val usual = LocalViewConfiguration.current
    CompositionLocalProvider(LocalViewConfiguration provides remember(usual) {
        object : ViewConfiguration by usual { override val minimumTouchTargetSize get() = DpSize.Zero }
    }, content = content)
}

/** The picture of whoever wrote a message in a group. */
@Composable
internal fun SenderPicture(item: JSONObject, modifier: Modifier, open: (() -> Unit)?) {
    val name = item.string("sender")
    val own = item.optJSONObject("sender_avatar")
    val list by FriendsHost.list.collectAsState()
    val face = remember(own, list, name) { own ?: Faces.of(list)[item.string("sender_id")] ?: initialsAvatar(name) }
    Box(modifier.clip(CircleShape).then(if (open == null) Modifier else Modifier.clickable(onClickLabel = "Show profile", onClick = open))
        .semantics { contentDescription = name }) { FriendsAvatar(face, SENDER) }
}
