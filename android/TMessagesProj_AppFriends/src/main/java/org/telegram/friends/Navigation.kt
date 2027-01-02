package org.telegram.friends

import androidx.compose.animation.AnimatedContentTransitionScope
import androidx.compose.animation.ContentTransform
import androidx.compose.animation.EnterTransition
import androidx.compose.animation.ExitTransition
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
 * The incoming page slides over the old one. Back takes it away again. See [PageChange].
 * [chatSide] selects the logical edge for full-width chat slides.
 */
internal fun <S> AnimatedContentTransitionScope<S>.screenChange(back: Boolean, chatSide: Int?): ContentTransform {
    // Each new page lies above all before it, and each one that is gone back to lies below.
    changes++
    if (chatSide != null) {
        // Move only the opaque chat surface. The page beneath it stays in place until the slide finishes.
        return if (back) ContentTransform(EnterTransition.None,
            slideOutHorizontally(tween(Motion.PAGE_MS, easing = slow)) { chatSide * it }, -changes, null)
        else ContentTransform(slideInHorizontally(tween(Motion.PAGE_MS, easing = slow)) { chatSide * it },
            ExitTransition.KeepUntilTransitionsFinished, changes, null)
    }
    val way = (Motion.pageShift.value * android.content.res.Resources.getSystem().displayMetrics.density).toInt()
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
