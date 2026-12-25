package org.telegram.friends

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Icon
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.BlendMode
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.CompositingStrategy
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp

// The mark at the corner of a folder's own picture: a small disc with a folder. All shares are of the picture's width.

private const val DISC = 20f / 52
private const val CENTER = 43f / 52
private const val SIGN = 11f / 52
private val gap = 2.dp

/** Takes the place of the mark, and a gap around it, out of a picture. What is behind the picture shows there. */
internal fun Modifier.folderGap() = graphicsLayer { compositingStrategy = CompositingStrategy.Offscreen }.drawWithContent {
    drawContent()
    val x = if (layoutDirection == LayoutDirection.Rtl) 1 - CENTER else CENTER
    drawCircle(Color.Black, size.width * DISC / 2 + gap.toPx(), Offset(size.width * x, size.width * CENTER), blendMode = BlendMode.Clear)
}

/** The mark itself, on a picture of this [size]. */
@Composable
internal fun BoxScope.FolderBadge(size: Dp) {
    val out = size * (CENTER + DISC / 2 - 1)
    Box(Modifier.align(Alignment.BottomEnd).offset(out, out).size(size * DISC).background(Tones.folderBadge.now, CircleShape), Alignment.Center) {
        Icon(painterResource(R.drawable.list_folder), null, Modifier.size(size * SIGN, size * SIGN * 13 / 16), tint = Color.White)
    }
}

/** For the name of a folder among other things: the mark can only be seen. */
internal fun Modifier.folderName(name: String) = semantics { contentDescription = "Folder, $name" }
