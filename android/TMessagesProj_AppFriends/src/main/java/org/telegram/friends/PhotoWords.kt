package org.telegram.friends

import android.graphics.Bitmap
import android.graphics.Matrix
import android.net.Uri
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.*
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.LocalTextToolbar
import androidx.compose.ui.semantics.*
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlin.math.roundToInt

/** [wide] and [high]: the picture it was looked for in, which the places of [codes] belong to. The places of [words] belong to that
 *  picture turned by [turn] quarters to the right, so that they stand upright. */
private class FoundInPhoto(val words: List<FoundWord>, val turn: Int, val codes: List<FoundCode>, val wide: Int, val high: Int) {
    /** A place among the words, in the picture itself. */
    fun inPicture(x: Float, y: Float) = when (turn) {
        1 -> Offset(y, high - x)
        2 -> Offset(wide - x, high - y)
        3 -> Offset(wide - y, x)
        else -> Offset(x, y)
    }
    /** The other way round. */
    fun amongWords(x: Float, y: Float) = when (turn) {
        1 -> Offset(high - y, x)
        2 -> Offset(wide - x, high - y)
        3 -> Offset(y, wide - x)
        else -> Offset(x, y)
    }
    fun text(range: IntRange = words.indices) = buildString {
        for (at in range) {
            if (at > range.first) append(if (words[at].row == words[at - 1].row) ' ' else '\n')
            append(words[at].text)
        }
    }
}

/** The words, and by how many quarters to the right the picture has to be turned for them to stand upright. */
private suspend fun upright(pixels: ScanPixels, engine: FriendsRecognition): Pair<Int, List<FoundWord>> {
    // Writing that lies on its side comes out as a few stray letters at most.
    fun real(words: List<FoundWord>) = words.count { word -> word.text.count { it.isLetterOrDigit() } > 2 }
    val tries = mutableListOf<Pair<Int, List<FoundWord>>>()
    for (turn in listOf(0, 3, 1, 2)) {
        currentCoroutineContext().ensureActive()
        tries += turn to engine.words(pixels.turned(turn))
        if (real(tries.last().second) > 2) return tries.last()
    }
    return tries.maxBy { real(it.second) }
}

/** Looks for words and codes in the photo as it is turned now. [first]: the codes, which are there before the words. */
private suspend fun lookIn(source: Bitmap, rotation: Int, engine: FriendsRecognition, first: (FoundInPhoto) -> Unit): FoundInPhoto {
    val turned = if (rotation % 360 == 0) source
        else Bitmap.createBitmap(source, 0, 0, source.width, source.height, Matrix().apply { postRotate(rotation.toFloat()) }, true)
    try {
        val factor = minOf(1f, 2200f / maxOf(turned.width, turned.height))
        val scan = if (factor < 1f) Bitmap.createScaledBitmap(turned, (turned.width * factor).toInt().coerceAtLeast(1),
            (turned.height * factor).toInt().coerceAtLeast(1), true) else turned
        try {
            val pixels = ScanPixels.image(scan)
            val codes = qrCodes(pixels)
            if (codes.isNotEmpty()) first(FoundInPhoto(emptyList(), 0, codes, pixels.width, pixels.height))
            val (turn, words) = try { upright(pixels, engine) } catch (cancel: CancellationException) { throw cancel }
                catch (failure: Exception) { if (codes.isEmpty()) throw failure else 0 to emptyList() }
            return FoundInPhoto(words, turn, codes, pixels.width, pixels.height)
        } finally { if (scan !== turned) scan.recycle() }
    } finally { if (turned !== source) turned.recycle() }
}

/** The address of a page on the web, if [text] is one and nothing else. */
private fun webAddress(text: String): String? {
    val address = text.trim()
    val uri = Uri.parse(address)
    return address.takeIf { uri.scheme?.lowercase() in setOf("http", "https") && !uri.host.isNullOrBlank() &&
        address.none { it.isWhitespace() || it.isISOControl() || it.category == CharCategory.FORMAT } }
}

/** Where things of a photo are on the screen, however it is zoomed and moved. */
private class OnScreen(val found: FoundInPhoto, val photo: PhotoState, val size: IntSize) {
    private val fit get() = minOf(size.width / found.wide.toFloat(), size.height / found.high.toFloat()) * photo.scale
    fun point(x: Float, y: Float) = Offset(size.width / 2f + photo.pan.x + (x - found.wide / 2f) * fit, size.height / 2f + photo.pan.y + (y - found.high / 2f) * fit)
    fun box(at: Int) = shown(found.words[at].box.toComposeRect())
    private fun shown(part: Rect): Rect {
        val (a, b) = listOf(part.topLeft, part.bottomRight).map { corner -> found.inPicture(corner.x, corner.y).let { point(it.x, it.y) } }
        return Rect(minOf(a.x, b.x), minOf(a.y, b.y), maxOf(a.x, b.x), maxOf(a.y, b.y))
    }
    /** How far the words are turned on the screen, in degrees. */
    val angle get() = found.turn * -90f
    /** Where a selection begins or ends, below its first or last word. */
    fun end(at: Int, first: Boolean): Offset = found.words[at].box.let { box ->
        found.inPicture((if (first) box.left else box.right).toFloat(), box.bottom.toFloat()).let { point(it.x, it.y) }
    }
    /** What one holds there. */
    fun grip(at: Int, first: Boolean, radius: Float): Offset {
        val (x, y) = (if (first) -radius else radius) to radius
        return end(at, first) + when (found.turn) { 1 -> Offset(y, -x); 2 -> Offset(-x, -y); 3 -> Offset(-y, x); else -> Offset(x, y) }
    }
    fun corners(code: FoundCode) = code.corners.map { point(it.x, it.y) }
    fun around(code: FoundCode) = corners(code).let { all -> Rect(all.minOf { it.x }, all.minOf { it.y }, all.maxOf { it.x }, all.maxOf { it.y }) }
    /** The word under a finger. */
    fun wordAt(at: Offset, room: Float) = found.words.indices.filter { box(it).inflate(room).contains(at) }.minByOrNull { (box(it).center - at).getDistanceSquared() } ?: -1
    fun codeAt(at: Offset, room: Float) = found.codes.firstOrNull { around(it).inflate(room).contains(at) }
    /** The word a selection goes to: that of the nearest row first, as in a text. */
    fun nearest(at: Offset): Int {
        val here = found.amongWords((at.x - size.width / 2f - photo.pan.x) / fit + found.wide / 2f, (at.y - size.height / 2f - photo.pan.y) / fit + found.high / 2f)
        fun away(from: Int, to: Int, here: Float) = maxOf(from - here, here - to, 0f)
        return found.words.indices.minWith(compareBy({ found.words[it].box.let { b -> away(b.top, b.bottom, here.y) } }, { found.words[it].box.let { b -> away(b.left, b.right, here.x) } }))
    }
    /** The parts of one selection, one for each row. */
    fun bands(range: IntRange) = range.groupBy { found.words[it].row }.values.map { row -> row.map(::box).reduce { a, b -> Rect(minOf(a.left, b.left), minOf(a.top, b.top), maxOf(a.right, b.right), maxOf(a.bottom, b.bottom)) } }
}

private enum class Touch { WAITS, SELECTS, MOVES }

/** The words and QR codes in a photo, to be used where they are: the photo gets darker and they stay as they are. */
@Composable
internal fun ReadPhoto(source: Bitmap, photo: PhotoState, close: () -> Unit) {
    val context = LocalContext.current
    val density = LocalDensity.current
    val haptic = LocalHapticFeedback.current
    val toolbar = LocalTextToolbar.current
    val accent = MaterialTheme.colorScheme.primary
    var again by remember { mutableIntStateOf(0) }
    var found by remember { mutableStateOf<FoundInPhoto?>(null) }
    var failed by remember { mutableStateOf(false) }
    var looking by remember { mutableStateOf(true) }
    var size by remember { mutableStateOf(IntSize.Zero) }
    // A selection goes from the word it began with to the one the finger is at.
    var anchor by remember { mutableIntStateOf(-1) }
    var focus by remember { mutableIntStateOf(-1) }
    var touched by remember { mutableStateOf(false) }
    var menu by remember { mutableStateOf<FoundCode?>(null) }
    var content by remember { mutableStateOf<String?>(null) }
    var link by remember { mutableStateOf<String?>(null) }
    fun range() = if (anchor < 0) IntRange.EMPTY else minOf(anchor, focus)..maxOf(anchor, focus)
    fun clear() { anchor = -1; focus = -1 }
    LaunchedEffect(source, photo.rotation, again) {
        clear()
        failed = false
        found = null
        looking = true
        val codes = Channel<FoundInPhoto>(Channel.CONFLATED)
        val shows = launch { found = codes.receive() }
        try {
            val all = withContext(Dispatchers.IO) { FriendsRecognition(context.applicationContext).use { engine -> lookIn(source, photo.rotation, engine) { codes.trySend(it) } } }
            shows.cancel()
            found = all
        } catch (cancel: CancellationException) { throw cancel }
        catch (_: Exception) { failed = true }
        finally { shows.cancel() }
        looking = false
    }
    val here = found
    val screen = remember(here, size) { here?.takeIf { size != IntSize.Zero }?.let { OnScreen(it, photo, size) } }
    val nothing = !looking && here != null && here.words.isEmpty() && here.codes.isEmpty()

    val handle = with(density) { 10.dp.toPx() }
    val finger = with(density) { 24.dp.toPx() }
    val near = with(density) { 6.dp.toPx() }
    // The phone's own menu for selected text, while no finger is down.
    LaunchedEffect(anchor, focus, touched, photo.scale, photo.pan, screen) {
        val range = range()
        if (touched || range.isEmpty() || screen == null) { toolbar.hide(); return@LaunchedEffect }
        // Clear of what one holds at both ends.
        val parts = screen.bands(range) + listOf(screen.grip(range.first, true, handle), screen.grip(range.last, false, handle)).map { Rect(it, handle) }
        val shown = Rect(parts.minOf { it.left }, parts.minOf { it.top }, parts.maxOf { it.right }, parts.maxOf { it.bottom })
        val visible = shown.intersect(Rect(0f, 0f, size.width.toFloat(), size.height.toFloat()))
        if (visible.isEmpty) { toolbar.hide(); return@LaunchedEffect }
        toolbar.showMenu(visible, onCopyRequested = {
            copyFound(context, "Text", screen.found.text(range))
            clear()
        }, onSelectAllRequested = if (range == screen.found.words.indices) null else ({ anchor = 0; focus = screen.found.words.lastIndex }))
    }
    DisposableEffect(Unit) { onDispose { toolbar.hide() } }

    val shade by animateFloatAsState(if (here == null || nothing) .3f else .6f, tween(200), label = "Shade")
    Box(Modifier.fillMaxSize().onSizeChanged { size = it }.pointerInput(screen) {
        val slop = viewConfiguration.touchSlop
        awaitEachGesture {
            val down = awaitFirstDown()
            down.consume()
            touched = true
            try {
                var range = range()
                // The ends of a selection can be held and moved.
                val ends = if (range.isEmpty() || screen == null) emptyList() else listOf(
                    screen.grip(range.first, true, handle), screen.grip(range.last, false, handle))
                val end = ends.indices.minByOrNull { (ends[it] - down.position).getDistance() }?.takeIf { (ends[it] - down.position).getDistance() < finger }
                val word = if (end != null || screen == null) -1 else screen.wordAt(down.position, near)
                var touch = if (end == null) Touch.WAITS else Touch.SELECTS
                var grip = Offset.Zero
                if (end != null) {
                    anchor = if (end == 0) range.last else range.first
                    focus = if (end == 0) range.first else range.last
                    grip = screen!!.box(focus).center - down.position
                }
                fun begin() { anchor = word; focus = word; touch = Touch.SELECTS }
                var time = down.uptimeMillis
                val held = time + viewConfiguration.longPressTimeoutMillis
                while (true) {
                    val event = if (touch != Touch.WAITS) awaitPointerEvent()
                        else withTimeoutOrNull((held - time).coerceAtLeast(1)) { awaitPointerEvent() }
                    if (event == null) {
                        if (word < 0) touch = Touch.MOVES else { begin(); haptic.performHapticFeedback(HapticFeedbackType.LongPress) }
                        continue
                    }
                    time = event.changes.first().uptimeMillis
                    val fingers = event.changes.filter { it.pressed }
                    if (fingers.size > 1) touch = Touch.MOVES
                    val first = fingers.firstOrNull()
                    when (touch) {
                        Touch.WAITS -> if (first == null) {
                            // A tap.
                            val code = screen?.codeAt(down.position, near)
                            if (code != null) { clear(); menu = code } else if (word >= 0) begin() else clear()
                        } else if ((first.position - down.position).getDistance() > slop) { if (word >= 0) begin() else touch = Touch.MOVES }
                        Touch.SELECTS -> if (first != null) focus = screen!!.nearest(first.position + grip)
                        Touch.MOVES -> if (first != null) photo.move(event, size.width, size.height)
                    }
                    event.changes.forEach { it.consume() }
                    if (first == null) break
                }
            } finally { touched = false }
        }
    }) {
        Canvas(Modifier.fillMaxSize().graphicsLayer(compositingStrategy = CompositingStrategy.Offscreen)
            .semantics { if (here != null && here.words.isNotEmpty()) contentDescription = here.text() }) {
            drawRect(Color.Black.copy(alpha = shade))
            if (screen == null) return@Canvas
            for (at in screen.found.words.indices) screen.box(at).inflate(3.dp.toPx()).let {
                drawRoundRect(Color.Black, it.topLeft, it.size, CornerRadius(4.dp.toPx()), blendMode = BlendMode.Clear)
            }
            for (code in screen.found.codes) {
                val frame = Path().apply { screen.corners(code).forEachIndexed { at, corner -> if (at == 0) moveTo(corner.x, corner.y) else lineTo(corner.x, corner.y) }; this.close() }
                drawPath(frame, Color.Black, blendMode = BlendMode.Clear)
                drawPath(frame, accent, style = Stroke(3.dp.toPx(), join = StrokeJoin.Round))
            }
            val range = range()
            if (range.isEmpty() || range.last > screen.found.words.lastIndex) return@Canvas
            screen.bands(range).forEach { drawRect(accent.copy(alpha = .4f), it.topLeft, it.size) }
            for ((word, first) in listOf(range.first to true, range.last to false)) screen.end(word, first).let { at -> rotate(screen.angle, at) { ending(at, handle, accent, first) } }
        }
        if (screen != null) for (code in screen.found.codes) {
            val place = screen.around(code).intersect(Rect(0f, 0f, size.width.toFloat(), size.height.toFloat()))
            if (place.width > 0 && place.height > 0) Box(Modifier.offset { IntOffset(place.left.roundToInt(), place.top.roundToInt()) }
                .size(with(density) { place.width.toDp() }, with(density) { place.height.toDp() })
                .semantics { contentDescription = "QR code"; role = Role.Button; onClick { menu = code; true } }) {
                DropdownMenu(menu === code, { menu = null }) {
                    DropdownMenuItem({ Text("Copy") }, { menu = null; copyFound(context, "QR code", code.text) })
                    DropdownMenuItem({ Text("Show content") }, { menu = null; content = code.text })
                    webAddress(code.text)?.let { DropdownMenuItem({ Text("Open link") }, { menu = null; link = it }) }
                }
            }
        }
        Column(Modifier.align(Alignment.BottomCenter).windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Bottom + WindowInsetsSides.Horizontal)).padding(8.dp),
            Arrangement.spacedBy(12.dp), Alignment.CenterHorizontally) {
            val says = if (failed) "Couldn’t read this photo. Try again." else if (nothing) "No English text or QR code found." else if (looking) "Looking for text and QR codes…" else null
            if (says != null) Row(Modifier.background(Color(0xCC152431), RoundedCornerShape(24.dp)).padding(horizontal = 18.dp, vertical = 12.dp)
                .semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite }, Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
                if (looking) CircularProgressIndicator(Modifier.size(18.dp), color = Color.White, strokeWidth = 2.dp)
                Text(says, color = Color.White)
            }
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                if (failed) ViewerButton("Retry") { again++ }
                if (here != null && here.words.isNotEmpty()) ViewerButton("Copy all text") { copyFound(context, "Text", here.text()) }
                ViewerButton("Done", run = close)
            }
        }
    }
    content?.let { text ->
        AlertDialog(onDismissRequest = { content = null }, title = { Text("QR code") },
            text = { SelectionContainer { Text(text, Modifier.heightIn(max = 360.dp).verticalScroll(rememberScrollState())) } },
            confirmButton = { TextButton({ copyFound(context, "QR code", text); content = null }) { Text("Copy") } },
            dismissButton = { TextButton({ content = null }) { Text("Close") } })
    }
    link?.let { OpenLink(it) { link = null } }
}

/** What one holds to move an end of a selection: round, with a corner at the text. */
private fun DrawScope.ending(at: Offset, radius: Float, color: Color, first: Boolean) {
    val center = Offset(if (first) at.x - radius else at.x + radius, at.y + radius)
    drawCircle(color, radius, center)
    drawRect(color, Offset(if (first) center.x else at.x, at.y), Size(radius, radius))
}
