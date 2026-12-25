package org.telegram.friends

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.PixelFormat
import android.graphics.Point
import android.hardware.display.DisplayManager
import android.hardware.display.VirtualDisplay
import android.media.ImageReader
import android.media.projection.MediaProjection
import android.media.projection.MediaProjectionConfig
import android.media.projection.MediaProjectionManager
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.view.View
import android.view.inputmethod.InputMethodManager
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.delay
import kotlinx.coroutines.withTimeoutOrNull

// The keyboard is a window of another app. Only the system can take a picture of it, and it asks the person each time.

/** Where the keyboard begins on the screen, or null while it is closed. */
internal fun keyboardTop(windows: List<View>): Int? = windows.mapNotNull { window ->
    val height = ViewCompat.getRootWindowInsets(window)?.getInsets(WindowInsetsCompat.Type.ime())?.bottom ?: 0
    if (height <= 0) null else IntArray(2).also(window::getLocationOnScreen)[1] + window.height - height
}.minOrNull()

/** The field that the keyboard writes to, or null while the keyboard is closed. */
internal fun typingIn(windows: List<View>): View? =
    if (keyboardTop(windows) == null) null else windows.asReversed().firstNotNullOfOrNull { it.findFocus() }

/** The system's question. Not for a single app: its picture would leave out the keyboard. */
internal fun screenQuestion(context: Context): Intent {
    val manager = requireNotNull(context.getSystemService(MediaProjectionManager::class.java))
    return if (Build.VERSION.SDK_INT >= 34) manager.createScreenCaptureIntent(MediaProjectionConfig.createConfigForDefaultDisplay())
        else manager.createScreenCaptureIntent()
}

/**
 * After the person agreed: opens the keyboard again on [field], takes one picture and ends the access at once.
 * Null if the screen didn't come back as it was.
 */
internal suspend fun pictureWithKeyboard(activity: Activity, field: View, consent: Intent): FeedbackPicture? {
    if (!field.isAttachedToWindow || !keyboardBack(activity, field)) return null
    val frame = oneFrame(activity, consent) ?: return null
    val windows = shownWindows(activity)
    val top = keyboardTop(windows) ?: return null
    val whole = activity.getSystemService(InputMethodManager::class.java)?.isFullscreenMode == true
    return FeedbackPicture.withKeyboard(windows, frame, top, whole)
}

private suspend fun keyboardBack(activity: Activity, field: View): Boolean = withTimeoutOrNull(6000) {
    val input = activity.getSystemService(InputMethodManager::class.java)
    var steady = 0
    var last: Int? = null
    var round = 0
    // Until it stands still, and the system's question has left the screen.
    while (steady < 8) {
        if (field.hasWindowFocus()) {
            val top = keyboardTop(shownWindows(activity))
            if (top == null && round++ % 6 == 0) {
                field.requestFocus()
                input?.showSoftInput(field, 0)
            }
            steady = if (top != null && top == last) steady + 1 else 0
            last = top
        } else steady = 0
        delay(60)
    }
    true
} == true

private suspend fun oneFrame(activity: Activity, consent: Intent): Bitmap? {
    val size = Point()
    if (Build.VERSION.SDK_INT >= 30) activity.windowManager.maximumWindowMetrics.bounds.let { size.set(it.width(), it.height()) }
    else @Suppress("DEPRECATION") activity.windowManager.defaultDisplay.getRealSize(size)
    val taken = CompletableDeferred<Bitmap?>()
    val reader = ImageReader.newInstance(size.x, size.y, PixelFormat.RGBA_8888, 2)
    var display: VirtualDisplay? = null
    reader.setOnImageAvailableListener({ source ->
        val picture = try { source.acquireLatestImage()?.use(::bitmap) } catch (_: Exception) { null }
        // Some phones begin with an empty picture.
        if (picture != null && !empty(picture)) taken.complete(picture)
    }, Handler(Looper.getMainLooper()))
    val grant = ProjectionService.Grant(consent, { screen: MediaProjection ->
        display = screen.createVirtualDisplay("Feedback", size.x, size.y, activity.resources.configuration.densityDpi,
            DisplayManager.VIRTUAL_DISPLAY_FLAG_AUTO_MIRROR, reader.surface, null, null)
    }, { taken.complete(null) }, call = false)
    return try {
        ProjectionService.start(activity, grant)
        withTimeoutOrNull(4000) { taken.await() }
    } catch (_: IllegalArgumentException) { null } // The screen is being shared in a call.
    catch (_: IllegalStateException) { null }
    finally {
        ProjectionService.cancel(grant)
        display?.release()
        reader.close()
    }
}

private fun bitmap(image: android.media.Image): Bitmap {
    val plane = image.planes[0]
    val wide = Bitmap.createBitmap(plane.rowStride / plane.pixelStride, image.height, Bitmap.Config.ARGB_8888)
    wide.copyPixelsFromBuffer(plane.buffer)
    return if (wide.width == image.width) wide else Bitmap.createBitmap(wide, 0, 0, image.width, image.height)
}

private fun empty(picture: Bitmap): Boolean {
    val first = picture.getPixel(0, 0)
    for (y in 0 until picture.height step 16) for (x in 0 until picture.width step 16)
        if (picture.getPixel(x, y) != first) return false
    return true
}
