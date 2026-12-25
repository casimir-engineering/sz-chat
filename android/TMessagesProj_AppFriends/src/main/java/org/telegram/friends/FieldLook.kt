package org.telegram.friends

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.layout
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp

/** What stands over both ends of a chat. The chat goes on behind it: [behind] makes it that much longer. */
@Stable
internal class OverChat {
    // Written while the lower part is measured, which is before the chat, and read only while that is.
    internal var height by mutableStateOf(0.dp)
    internal var top by mutableStateOf(0.dp)

    /** The strips behind the clock and behind the buttons of the phone. The chat goes on there too. */
    internal var clock by mutableStateOf(0.dp)
    internal var edge by mutableStateOf(0.dp)
    internal val above get() = clock + top
    internal val below get() = height + edge

    /** Room around the messages, so that the newest one stands above what covers the chat. */
    fun padding(side: Dp, end: Dp): PaddingValues = Around(this, side, end)
}

private data class Around(val over: OverChat, val side: Dp, val end: Dp) : PaddingValues {
    override fun calculateLeftPadding(layoutDirection: LayoutDirection) = side
    override fun calculateRightPadding(layoutDirection: LayoutDirection) = side
    override fun calculateTopPadding() = over.above + end
    override fun calculateBottomPadding() = over.below + end
}

/** For what fills the chat's place and goes on above and below it. The place itself stays as it is, also for what is aligned in it. */
internal fun Modifier.behind(over: OverChat) = layout { measurable, room ->
    val above = over.above.roundToPx()
    val height = room.maxHeight + above + over.below.roundToPx()
    val placeable = measurable.measure(room.copy(minHeight = height, maxHeight = height))
    layout(placeable.width, room.maxHeight) { placeable.place(0, -above) }
}

/** Belongs below the chat in the same column. Is there also when it is empty, so that the chat ends where it should. */
@Composable
internal fun OverChatColumn(over: OverChat, content: @Composable ColumnScope.() -> Unit) =
    Column(Modifier.fillMaxWidth().layout { measurable, room ->
        val placeable = measurable.measure(room)
        over.height = placeable.height.toDp()
        layout(placeable.width, placeable.height) { placeable.place(0, 0) }
    }, content = content)

/** A part that floats over the chat. Touches between its buttons don't reach the messages behind it. */
@Composable
internal fun Modifier.floating(shape: Shape, color: Color = Tones.field.now): Modifier {
    val dark = LocalAppearance.current.dark
    return shadow(if (dark) 0.dp else 2.dp, shape, clip = false, ambientColor = Color(0x60000000), spotColor = Color(0x60000000))
        .background(color, shape)
        .border(.5.dp, if (dark) Color(0x20FFFFFF) else Color(0x11000000), shape)
        .pointerInput(Unit) { }
}
