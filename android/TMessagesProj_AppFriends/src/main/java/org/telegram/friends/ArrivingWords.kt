package org.telegram.friends

import androidx.compose.animation.core.*
import androidx.compose.material3.LocalContentColor
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.unit.sp

/**
 * While [on], lines stand where the words of a message are, as many and as wide, with a light that moves over them.
 * The words fade in afterwards. For a message of [size] sp whose translation is on the way.
 */
internal fun Modifier.arriving(on: Boolean, size: Int): Modifier = composed {
    // A message that was there before doesn't fade in.
    val shown = remember { Animatable(if (on) 0f else 1f) }
    LaunchedEffect(on) { if (on) shown.snapTo(0f) else shown.animateTo(1f, tween(180)) }
    if (!on) return@composed if (shown.value < 1f) graphicsLayer { alpha = shown.value } else this
    val ink = LocalContentColor.current
    val moving = rememberInfiniteTransition(label = "arriving")
    val place by moving.animateFloat(-1f, 2f, infiniteRepeatable(tween(1300, easing = LinearEasing)), label = "place")
    clearAndSetSemantics { contentDescription = "Translating" }.drawWithContent {
        val line = (size + 5).sp.toPx()
        val count = (this.size.height / line).toInt().coerceAtLeast(1)
        val thick = line * .5f
        val width = this.size.width
        val light = Brush.horizontalGradient(listOf(ink.copy(alpha = .13f), ink.copy(alpha = .28f), ink.copy(alpha = .13f)),
            startX = width * (place - .5f), endX = width * (place + .5f))
        for (n in 0 until count) drawRoundRect(light, Offset(0f, n * line + (line - thick) / 2),
            Size(if (count > 1 && n == count - 1) width * .6f else width, thick), CornerRadius(thick / 2))
    }
}
