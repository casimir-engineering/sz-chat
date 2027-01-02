package org.telegram.friends

import android.view.View
import android.widget.Toast
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.CubicBezierEasing
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.geometry.lerp
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.graphics.drawscope.withTransform
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInWindow
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.toSize
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.io.File

/** As in the original. */
internal val growth = CubicBezierEasing(.23f, 1f, .32f, 1f)

/** The round place on a page that a picture grows out of, and goes back to. */
internal class PicturePlace(private val view: View) {
    internal var coordinates: LayoutCoordinates? = null
    /** The large one is on its way or there. */
    var away by mutableStateOf(false)

    /** Where it is now, for something in [other], which can be in another window. */
    fun within(other: View, fullyVisible: Boolean = false): Rect? {
        val here = coordinates?.takeIf { it.isAttached } ?: return null
        if (fullyVisible) {
            val visible = here.boundsInWindow()
            if (visible.width + 1f < here.size.width || visible.height + 1f < here.size.height) return null
        }
        val window = IntArray(2); val screen = IntArray(2); val there = IntArray(2)
        view.getLocationInWindow(window); view.getLocationOnScreen(screen); other.getLocationOnScreen(there)
        return Rect(here.positionInWindow() + Offset((screen[0] - window[0] - there[0]).toFloat(), (screen[1] - window[1] - there[1]).toFloat()),
            here.size.toSize())
    }
}

private fun Rect.around(image: ImageBitmap, crop: Boolean = false): Rect {
    val across = width / image.width
    val down = height / image.height
    val by = if (crop) maxOf(across, down) else minOf(across, down)
    val size = Size(image.width * by, image.height * by)
    return Rect(Offset(center.x - size.width / 2f, center.y - size.height / 2f), size)
}

/** The picture on its way: at 0 in its round [place], at 1 in the middle of the screen, changed by [zoom] and [by]. */
internal fun DrawScope.growing(image: ImageBitmap, place: Rect?, zoom: Float, by: Offset, at: Float, cropRadius: Float? = null) {
    val fit = Rect(Offset.Zero, size).around(image)
    val large = Size(fit.width * zoom, fit.height * zoom).let { Rect(fit.center + by - Offset(it.width / 2f, it.height / 2f), it) }
    val round = place ?: large
    val frame = lerp(round, large, at)
    val picture = lerp(round.around(image, crop = cropRadius != null), large, at)
    val corner = if (place == null) 0f else (cropRadius ?: round.minDimension / 2f) * (1f - at)
    clipPath(Path().apply { addRoundRect(RoundRect(frame, CornerRadius(corner))) }) {
        withTransform({
            translate(picture.left, picture.top)
            scale(picture.width / image.width, picture.height / image.height, Offset.Zero)
        }) {
            val whole = IntSize(image.width, image.height)
            drawImage(image, srcSize = whole, dstSize = whole, alpha = if (place == null) at else 1f, filterQuality = FilterQuality.Medium)
        }
    }
}

/** The file of a photo. Empty for letters, animals and drawn signs, which don't get better by being large. */
@Composable
internal fun photoPath(avatar: JSONObject?): String {
    val path = avatar?.string("path").takeIf { avatar?.string("kind") == "image" }.orEmpty()
    return remember(path) { path.takeIf { it.isNotBlank() && File(it).isFile }.orEmpty() }
}

/** A picture that can be large. Remembered by the page: the place it grows out of can be drawn anew meanwhile. */
internal class LargePicture(view: View) {
    internal val place = PicturePlace(view)
    internal var wanted by mutableStateOf(false)
    internal var page by mutableStateOf<ViewerPage?>(null)
    internal val signs = Animatable(1f)

    internal fun close() {
        place.away = false
        page = null
        wanted = false
    }
}

@Composable
internal fun rememberLargePicture(): LargePicture {
    val view = LocalView.current
    return remember(view) { LargePicture(view) }
}

/**
 * The picture on an info page. A tap lets a photo grow to the whole screen. [picture] draws it in its place.
 * [sign] lies over its corner and doesn't come along. [change]: a button for it there too.
 */
@Composable
internal fun GrowingPicture(path: String, name: String, change: (() -> Unit)? = null, enabled: Boolean = true,
                            sign: @Composable BoxScope.() -> Unit = {}, picture: @Composable () -> Unit) {
    val large = rememberLargePicture()
    GrowingPlace(large, path, enabled, sign, picture)
    LargePictureViewer(large, path, name, change)
}

/** Only the round place of it. The page itself has the [LargePictureViewer]. */
@Composable
internal fun GrowingPlace(large: LargePicture, path: String, enabled: Boolean = true,
                          sign: @Composable BoxScope.() -> Unit = {}, picture: @Composable () -> Unit) {
    val place = large.place
    Box {
        Box(Modifier.onGloballyPositioned { place.coordinates = it }.graphicsLayer { alpha = if (place.away) 0f else 1f }.clip(CircleShape)
            .then(if (path.isBlank()) Modifier else Modifier.clickable(enabled, "Show picture", Role.Button) { large.wanted = true })) { picture() }
        Box(Modifier.matchParentSize().graphicsLayer { alpha = large.signs.value }) { sign() }
    }
}

@Composable
internal fun LargePictureViewer(large: LargePicture, path: String, name: String, change: (() -> Unit)? = null) {
    val context = LocalContext.current
    // Read first, so that it is sharp from the first moment. A better one that comes meanwhile takes its place.
    LaunchedEffect(large, large.wanted, path) {
        if (!large.wanted) {
            large.signs.animateTo(1f, tween(120))
            return@LaunchedEffect
        }
        val read = if (path.isBlank()) null else withContext(Dispatchers.IO) {
            runCatching { File(path).let { ViewerPage(it, pictureName(it, name), ready = decodePrivateImage(it)) } }.getOrNull()
        }
        if (read != null) {
            if (large.page == null) large.signs.animateTo(0f, tween(90))
            large.page = read
        } else if (large.page == null || path.isBlank()) {
            if (path.isNotBlank()) Toast.makeText(context, "This photo can’t be shown.", Toast.LENGTH_SHORT).show()
            large.close()
        }
    }
    large.page?.let { shown -> MediaViewer(listOf(shown), 0, name, place = large.place, change = change) { large.close() } }
}

/** Under this name it is saved: files of pictures have none that says anything. */
private fun pictureName(file: File, name: String): String {
    val kind = android.graphics.BitmapFactory.Options().apply { inJustDecodeBounds = true }
        .also { android.graphics.BitmapFactory.decodeFile(file.path, it) }.outMimeType
    val form = android.webkit.MimeTypeMap.getSingleton().getExtensionFromMimeType(kind) ?: "jpg"
    return "${name.replace(Regex("[\\\\/:*?\"<>|\\p{Cntrl}]"), " ").trim().takeCodePoints(60).ifEmpty { "Picture" }}.$form"
}

/** The sign that the picture can be changed, at its corner. */
@Composable
internal fun BoxScope.ChangeSign(size: Dp, label: String, enabled: Boolean = true, change: () -> Unit) {
    Box(Modifier.align(Alignment.BottomEnd).size(size).clip(CircleShape).background(MaterialTheme.colorScheme.primary)
        .clickable(enabled, label, Role.Button, onClick = change), Alignment.Center) {
        Icon(painterResource(R.drawable.msg_addphoto), label, Modifier.size(size * 2 / 3), tint = MaterialTheme.colorScheme.onPrimary)
    }
}
