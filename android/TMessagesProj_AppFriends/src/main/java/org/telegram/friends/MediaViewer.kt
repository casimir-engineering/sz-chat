package org.telegram.friends

import android.app.Activity
import android.content.Context
import android.content.ContextWrapper
import android.content.pm.ActivityInfo
import android.graphics.Bitmap
import android.os.Build
import android.view.View
import android.view.WindowManager
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.PointerEvent
import androidx.compose.ui.input.pointer.PointerInputChange
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChanged
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.util.fastAny
import androidx.compose.ui.util.fastForEach
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.window.DialogWindowProvider
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File
import kotlin.math.abs


/** A photo or video over the whole screen. [small]: a small picture of it, for the first moment. [ready]: already read. */
internal class ViewerPage(val file: File, val name: String, val small: MessagePicture? = null, val ready: Bitmap? = null,
                          val loadSmall: (suspend () -> MessagePicture?)? = null) {
    val video = file.extension.lowercase() in videoForms
}

@Composable
private fun viewerSmall(page: ViewerPage): MessagePicture? {
    val load = page.loadSmall ?: return page.small
    if (!LocalGalleryRouteActive.current()) return null
    return key(page) {
        produceState<MessagePicture?>(null) {
            value = load()
        }.value
    }
}

internal class BubblePicture(val place: PicturePlace, val image: ImageBitmap)

private class BubbleFrame(val bounds: Rect, val image: ImageBitmap)

/** What is done to a photo while it is looked at. */
internal class PhotoState {
    var bitmap by mutableStateOf<Bitmap?>(null)
    var failed by mutableStateOf(false)
    var rotation by mutableIntStateOf(0)
    var scale by mutableFloatStateOf(1f)
    var pan by mutableStateOf(Offset.Zero)
    fun reset() { scale = 1f; pan = Offset.Zero }
    /** Zooms and moves with the fingers of [event], on a page of this size. */
    fun move(event: PointerEvent, width: Int, height: Int): Offset {
        val by = event.calculatePan()
        val next = (scale * event.calculateZoom()).coerceIn(1f, 6f)
        val factor = next / scale
        val center = event.calculateCentroid().let { if (it == Offset.Unspecified) Offset.Zero else it - Offset(width / 2f, height / 2f) }
        scale = next
        pan = inside((pan - center) * factor + center + by, width, height)
        return by
    }
}

/** [title]: for a person's picture, which is only shown. */
@Composable
internal fun PrivateImageViewer(file: File, title: String? = null, name: String = file.name, close: () -> Unit) =
    MediaViewer(listOf(ViewerPage(file, name)), 0, title, close = close)

/** Photos and videos, one after the other. [forward] and [elsewhere] are for the page with that number.
 *  [place]: where a picture that is [ViewerPage.ready] grows out of. A tap lets it go back. [change] is a button for it. */
@Composable
internal fun MediaViewer(pages: List<ViewerPage>, start: Int, title: String? = null, forward: ((Int) -> Unit)? = null,
                         elsewhere: ((Int) -> Unit)? = null, place: PicturePlace? = null, change: (() -> Unit)? = null,
                         sticker: (Int) -> (() -> Unit)? = { null }, bubble: BubblePicture? = null, close: () -> Unit) {
    val context = LocalContext.current
    val pager = rememberPagerState(start) { pages.size }
    val photos = remember { List(pages.size) { PhotoState() } }
    val page = pages[pager.settledPage]
    val photo = photos[pager.settledPage]
    val player = rememberVideoPlayer(page.file.takeIf { page.video })
    var chrome by remember { mutableStateOf(true) }
    var reading by remember { mutableStateOf(false) }
    var handing by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    LaunchedEffect(pager.settledPage) { reading = false; photos.forEachIndexed { at, state -> if (at != pager.settledPage) state.reset() } }
    // A video that plays has the screen for itself after a moment.
    LaunchedEffect(player?.playing, chrome) {
        if (player?.playing == true && chrome) { kotlinx.coroutines.delay(3000); chrome = false }
    }
    LaunchedEffect(player?.broken, player?.playing) { if (player?.broken == true || player?.playing == false) chrome = true }
    // From the first video on, it turns with the phone, also when the phone keeps its screen upright.
    var turns by remember { mutableStateOf(false) }
    LaunchedEffect(page) { if (page.video) turns = true }
    if (turns) DisposableEffect(Unit) {
        val activity = context.activity()
        val before = activity?.requestedOrientation
        activity?.requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_SENSOR
        onDispose { if (before != null) activity.requestedOrientation = before }
    }

    val source = bubble?.place ?: place
    val grown = remember { Animatable(if (source == null) 1f else 0f) }
    var leaving by remember { mutableStateOf(false) }
    val moving by remember { derivedStateOf { source != null && (leaving || grown.value < 1f) } }
    var bubbleFrame by remember { mutableStateOf<BubbleFrame?>(null) }
    var viewerWindow by remember { mutableStateOf<View?>(null) }
    if (bubble != null) DisposableEffect(bubble) { onDispose { bubble.place.away = false } }
    fun returnToSource(then: () -> Unit = {}): Boolean {
        if (source == null) return false
        if (leaving) return true
        if (bubble != null) {
            if (pager.currentPage != start || pager.settledPage != start || pager.isScrollInProgress || photo.rotation != 0 ||
                !android.animation.ValueAnimator.areAnimatorsEnabled()) return false
            val bounds = viewerWindow?.let { source.within(it, fullyVisible = true) } ?: return false
            // Reverse an interrupted opening using the same bitmap and geometry.
            if (grown.value < 1f) {
                if (bubbleFrame?.bounds != bounds) return false
            } else {
                bubbleFrame = BubbleFrame(bounds, photo.bitmap?.asImageBitmap() ?: bubble.image)
            }
        }
        leaving = true
        if (bubble != null) source.away = true
        scope.launch {
            grown.animateTo(0f, tween(if (bubble == null) 280 else 200, easing = growth))
            // The one on the page is there again before this one goes.
            source.away = false
            repeat(2) { withFrameNanos { } }
            close()
            then()
        }
        return true
    }

    fun leave(then: () -> Unit = {}) {
        if (!returnToSource(then)) close()
    }

    Dialog(onDismissRequest = { if (reading) reading = false else leave() },
        properties = DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false)) {
        FullScreen(chrome || !page.video, still = source != null, before = remember { derivedStateOf { grown.value < .5f } }.value)
        if (source != null) {
            val here = LocalView.current
            LaunchedEffect(Unit) {
                // The dialog needs a frame before its window origin can be measured.
                repeat(2) { withFrameNanos { } }
                if (leaving) return@LaunchedEffect
                if (bubble != null) {
                    viewerWindow = here
                    val bounds = source.within(here, fullyVisible = true)
                    if (bounds == null) {
                        grown.snapTo(1f)
                        return@LaunchedEffect
                    }
                    bubbleFrame = BubbleFrame(bounds, bubble.image)
                    withFrameNanos { }
                    if (leaving) return@LaunchedEffect
                }
                source.away = true
                grown.animateTo(1f, tween(if (bubble == null) 380 else 230, easing = growth))
                if (bubble != null) source.away = false
            }
        }
        val pictureMoving = bubble != null && moving
        val pull = remember { Animatable(0f) }
        var height by remember { mutableIntStateOf(1) }
        val far = with(LocalDensity.current) { 110.dp.toPx() }
        val fast = with(LocalDensity.current) { 900.dp.toPx() }
        val gone = (pull.value / height).coerceIn(0f, 1f)
        Box(Modifier.fillMaxSize().onSizeChanged { height = it.height.coerceAtLeast(1) }
            .graphicsLayer { alpha = 1f }.drawBehind { drawRect(Color.Black.copy(alpha = (1f - gone) * grown.value)) }
            .draggable(rememberDraggableState { by -> scope.launch { pull.snapTo((pull.value + by).coerceAtLeast(0f)) } }, Orientation.Vertical,
                enabled = photo.scale <= 1f && !reading && !moving, onDragStopped = { speed ->
                    scope.launch {
                        if (pull.value > far || pull.value > 0f && speed > fast) {
                            if (!returnToSource()) {
                                pull.animateTo(height.toFloat(), tween(180))
                                close()
                            }
                        } else pull.animateTo(0f)
                    }
                })) {
            HorizontalPager(pager, Modifier.fillMaxSize().graphicsLayer {
                translationY = pull.value
                if (moving) alpha = 0f
            }, pageSpacing = 16.dp,
                userScrollEnabled = photo.scale <= 1f && !reading && !pictureMoving, key = { it }) { at ->
                val shown = pages[at]
                Box(Modifier.fillMaxSize().pointerInput(at, pictureMoving) {
                    if (pictureMoving) return@pointerInput
                    detectTapGestures(onTap = { if (place != null) leave() else chrome = !chrome }, onDoubleTap = if (shown.video) null else ({ place ->
                        val state = photos[at]
                        if (state.scale > 1f) state.reset() else {
                            state.scale = 2.5f
                            state.pan = state.inside(Offset(size.width / 2f - place.x, size.height / 2f - place.y) * 1.5f, size.width, size.height)
                        }
                    }))
                }) {
                    if (shown.video) VideoPicture(player.takeIf { at == pager.settledPage }, viewerSmall(shown), elsewhere?.let { { it(at) } })
                    else Photo(shown, photos[at], bubble?.image?.takeIf { at == start }, pictureMoving)
                }
            }
            if (moving) {
                val here = LocalView.current
                val frame = bubbleFrame
                val image = if (bubble == null) page.ready?.let { remember(it) { it.asImageBitmap() } } else frame?.image
                if (image != null) Canvas(Modifier.fillMaxSize()) {
                    val bounds = if (bubble == null) place?.within(here) else frame?.bounds
                    growing(image, bounds, photo.scale, photo.pan + Offset(0f, pull.value), grown.value,
                        cropRadius = if (bubble != null) messagePictureCorner.toPx() else null)
                }
            }
            val signs = Modifier.graphicsLayer { alpha = ((grown.value - .7f) / .3f).coerceIn(0f, 1f) }
            if (chrome && !reading && pull.value == 0f && !pictureMoving) {
                if (player != null && !player.broken) PlayButton(player, Modifier.align(Alignment.Center))
                Row(Modifier.align(Alignment.TopCenter).then(signs).fillMaxWidth().background(Color(0xCC101820))
                    .windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Top + WindowInsetsSides.Horizontal))
                    .keepClear().padding(horizontal = 8.dp, vertical = 4.dp),
                    verticalAlignment = Alignment.CenterVertically) {
                    IconButton(onClick = { leave() }, modifier = Modifier.size(48.dp).semantics { contentDescription = "Back" }) {
                        Icon(painterResource(R.drawable.msg_arrow_back), "Back", tint = Color.White)
                    }
                    Text(title ?: page.name, Modifier.weight(1f).padding(horizontal = 8.dp), color = Color.White,
                        maxLines = 1, overflow = TextOverflow.Ellipsis, fontWeight = FontWeight.Medium)
                    if (photo.bitmap != null && place == null) TextButton(onClick = {
                        photo.rotation = (photo.rotation + 90) % 360
                        photo.reset()
                    }, modifier = Modifier.sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                        .semantics { contentDescription = "Rotate image" }) { Text("Rotate", color = Color.White) }
                }
                Column(Modifier.align(Alignment.BottomCenter).then(signs).fillMaxWidth()
                    .then(if (player == null) Modifier else Modifier.background(Color(0x99101820)))
                    .windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Bottom + WindowInsetsSides.Horizontal))) {
                    if (player != null && !player.broken) VideoBar(player)
                    if ((page.video || photo.bitmap != null) && (title == null || place != null)) FlowRow(Modifier.fillMaxWidth().padding(8.dp),
                        Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally), Arrangement.spacedBy(8.dp)) {
                        fun hand(failure: String, done: String? = null, run: suspend () -> Unit) {
                            if (handing) return
                            handing = true
                            scope.launch {
                                val said = try { run(); done }
                                    catch (cancel: CancellationException) { throw cancel }
                                    catch (_: Exception) { failure }
                                    finally { handing = false }
                                said?.let { android.widget.Toast.makeText(context, it, android.widget.Toast.LENGTH_SHORT).show() }
                            }
                        }
                        ViewerButton("Save", !handing) { hand("Couldn’t save it. Try again.", "Saved to your photos") { saveFile(context, page.file, page.name) } }
                        // The picture of a person or a group is there to be looked at and saved.
                        if (place == null) ViewerButton("Share", !handing) {
                            player?.pause()
                            hand("Couldn’t share it. Try again.") { shareFile(context, page.file, page.name) }
                        }
                        if (forward != null) ViewerButton("Forward") { forward(pager.settledPage) }
                        if (!page.video) sticker(pager.settledPage)?.let { ViewerButton("Add to stickers", run = it) }
                        if (change != null) ViewerButton("Change picture") { leave(change) }
                        if (!page.video && place == null) ViewerButton("Text & QR") { reading = true }
                    }
                }
            }
            photo.bitmap?.let { if (reading) ReadPhoto(it, photo) { reading = false } }
        }
    }
}

@Composable
internal fun ViewerButton(title: String, enabled: Boolean = true, run: () -> Unit) = Button(run, Modifier.heightIn(min = 48.dp), enabled,
    shape = RoundedCornerShape(24.dp), contentPadding = PaddingValues(horizontal = 16.dp),
    colors = ButtonDefaults.buttonColors(containerColor = Color(0xCC152431), contentColor = Color.White)) { Text(title, fontSize = 16.sp) }

private tailrec fun Context.activity(): Activity? = when (this) { is Activity -> this; is ContextWrapper -> baseContext.activity(); else -> null }

/** The window up to the edges, without the phone's bars while [bars] is off. [still]: it comes and goes without a movement or
 *  shadow of its own. [before]: the page behind it still shows through, so the phone's signs keep its color. */
@Composable
private fun FullScreen(bars: Boolean, still: Boolean = false, before: Boolean = false) {
    val view = LocalView.current
    val window = (view.parent as? DialogWindowProvider)?.window ?: return
    if (still) remember(window) { window.setWindowAnimations(0); window.setDimAmount(0f); true }
    val light = before && !LocalAppearance.current.dark
    LaunchedEffect(window) {
        window.attributes = window.attributes.apply {
            layoutInDisplayCutoutMode = if (Build.VERSION.SDK_INT >= 30) WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS
                else WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES
        }
    }
    LaunchedEffect(window, bars, light) {
        WindowCompat.getInsetsController(window, view).run {
            isAppearanceLightStatusBars = light
            isAppearanceLightNavigationBars = light
            systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
            if (bars) show(WindowInsetsCompat.Type.systemBars()) else hide(WindowInsetsCompat.Type.systemBars())
        }
    }
}

/** [to], but never so far that the photo leaves the screen. */
private fun PhotoState.inside(to: Offset, width: Int, height: Int): Offset {
    val image = bitmap ?: return Offset.Zero
    val wide = if (rotation % 180 == 0) image.width else image.height
    val high = if (rotation % 180 == 0) image.height else image.width
    val fit = minOf(width / wide.toFloat(), height / high.toFloat())
    val limitX = maxOf(0f, (wide * fit * scale - width) / 2f)
    val limitY = maxOf(0f, (high * fit * scale - height) / 2f)
    return Offset(to.x.coerceIn(-limitX, limitX), to.y.coerceIn(-limitY, limitY))
}

@Composable
private fun Photo(page: ViewerPage, state: PhotoState, preview: ImageBitmap?, pictureMoving: Boolean) {
    val fallback = if (preview == null && state.bitmap == null && page.ready == null && !state.failed) viewerSmall(page) else null
    val small = rememberPicture(fallback?.path.orEmpty())
    LaunchedEffect(page) {
        if (page.ready != null) state.bitmap = page.ready
        if (state.bitmap != null) return@LaunchedEffect
        val loaded = withContext(Dispatchers.IO) { runCatching { decodePrivateImage(page.file) } }
        state.bitmap = loaded.getOrNull()
        state.failed = loaded.isFailure
    }
    // Only the photo that is seen stays in memory.
    DisposableEffect(page) { onDispose { state.bitmap = null; state.failed = false } }
    val image = state.bitmap ?: page.ready
    Box(Modifier.fillMaxSize().pointerInput(page, pictureMoving) {
        if (pictureMoving) return@pointerInput
        awaitEachGesture {
            awaitFirstDown(requireUnconsumed = false)
            do {
                val event = awaitPointerEvent()
                val fingers = event.changes.count { it.pressed }
                // With one finger on a photo at its own size, the movement is for the next photo or for closing.
                if (state.bitmap == null || fingers < 2 && state.scale <= 1f || event.changes.fastAny(PointerInputChange::isConsumed)) continue
                val pan = state.move(event, size.width, size.height)
                if (fingers > 1 || abs(pan.x) + abs(pan.y) > 0) event.changes.fastForEach { if (it.positionChanged()) it.consume() }
            } while (event.changes.fastAny { it.pressed })
        }
    }, contentAlignment = Alignment.Center) {
        if (image != null) Image(image.asImageBitmap(), page.name, Modifier.fillMaxSize()
            .layout { measurable, constraints ->
                val child = measurable.measure(if (state.rotation % 180 != 0) Constraints.fixed(constraints.maxHeight, constraints.maxWidth) else constraints)
                layout(constraints.maxWidth, constraints.maxHeight) {
                    child.place((constraints.maxWidth - child.width) / 2, (constraints.maxHeight - child.height) / 2)
                }
            }.graphicsLayer {
                rotationZ = state.rotation.toFloat()
                scaleX = state.scale; scaleY = state.scale
                translationX = state.pan.x; translationY = state.pan.y
            })
        else if (state.failed) Text("This photo can’t be shown.", Modifier.padding(24.dp), color = Color.White, textAlign = TextAlign.Center)
        else if (preview != null || small != null) Image(preview ?: small!!, page.name,
            Modifier.fillMaxSize(), contentScale = ContentScale.Fit)
        else CircularProgressIndicator(color = Color.White)
    }
}
