package org.telegram.friends

import androidx.compose.animation.ContentTransform
import androidx.compose.animation.core.Easing
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import org.telegram.ui.Components.CubicBezierInterpolator

internal val ease = Easing { CubicBezierInterpolator.EASE_OUT.getInterpolation(it) }

/** How one screen follows another, the same everywhere in the app. */
internal fun screenChange(back: Boolean): ContentTransform {
    val direction = if (back) -1 else 1
    return ContentTransform(slideInHorizontally(tween(185, easing = ease)) { direction * it / 7 } + fadeIn(tween(125)),
        slideOutHorizontally(tween(170, easing = ease)) { -direction * it / 12 } + fadeOut(tween(115)), sizeTransform = null)
}

/** How long a tab takes to follow another. It crosses the whole screen, where a page only comes a short way. */
internal const val TAB_MS = 260

/** The archive as a page over Chats, next to the ids of the folders. */
internal const val ARCHIVE = "archive/"
