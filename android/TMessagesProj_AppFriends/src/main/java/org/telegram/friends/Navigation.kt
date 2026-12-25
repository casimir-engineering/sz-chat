package org.telegram.friends

import androidx.compose.animation.ContentTransform
import androidx.compose.animation.EnterTransition
import androidx.compose.animation.core.Easing
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import org.telegram.ui.Components.CubicBezierInterpolator

internal val ease = Easing { CubicBezierInterpolator.EASE_OUT.getInterpolation(it) }

private var changes = 0f
private val slow = Motion.decelerate(1.5f)

/**
 * How one screen follows another, the same everywhere in the app: the new one comes in a short way from the right, over the
 * old one, which stands still. Going back takes it away again the same way. See [PageChange].
 */
internal fun screenChange(back: Boolean): ContentTransform {
    val way = (Motion.pageShift.value * android.content.res.Resources.getSystem().displayMetrics.density).toInt()
    // Each new page lies above all before it, and each one that is gone back to lies below.
    changes++
    return if (back) ContentTransform(EnterTransition.None,
        slideOutHorizontally(tween(Motion.PAGE_MS, easing = slow)) { way } + fadeOut(tween(Motion.PAGE_MS, easing = slow)), -changes, null)
    else ContentTransform(slideInHorizontally(tween(Motion.PAGE_MS, easing = slow)) { way } + fadeIn(tween(Motion.PAGE_MS, easing = slow)),
        // Hardly a fade: it keeps the old page in place until the new one covers it.
        fadeOut(tween(Motion.PAGE_MS), targetAlpha = .999f), changes, null)
}

/** How long a tab takes to follow another. It crosses the whole screen, where a page only comes a short way. */
internal const val TAB_MS = 260

/** The archive as a page over Chats, next to the ids of the folders. */
internal const val ARCHIVE = "archive/"
