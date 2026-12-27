package org.telegram.friends

import android.graphics.Bitmap
import android.graphics.BitmapShader
import android.graphics.Canvas
import android.graphics.ImageDecoder
import android.graphics.Matrix
import android.graphics.Paint
import android.graphics.Path
import android.graphics.Shader
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.calculateCentroid
import androidx.compose.foundation.gestures.calculatePan
import androidx.compose.foundation.gestures.calculateZoom
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChanged
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.toSize
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File
import kotlin.math.abs

internal enum class Brush(val label: String) { PEN("Pen"), MARKER("Marker"), BLUR("Blur") }

/** Points and [width] are parts of the photo as it was taken, so a line stays where it is when the photo is cut or turned. */
internal class Line(val brush: Brush, val color: Color, val width: Float, val points: List<Offset>)

/** What is done to a photo: [turns] by 90° to the right, then [flipped] left to right, then cut to [crop], in parts of the turned photo. */
internal data class PhotoEdit(val turns: Int = 0, val flipped: Boolean = false, val crop: Rect = Rect(0f, 0f, 1f, 1f), val lines: List<Line> = emptyList()) {
    val whole get() = crop == Rect(0f, 0f, 1f, 1f)
    val none get() = turns % 4 == 0 && !flipped && whole && lines.isEmpty()

    fun left() = copy(turns = Math.floorMod(turns + if (flipped) 1 else -1, 4), crop = Rect(crop.top, 1 - crop.right, crop.bottom, 1 - crop.left))
    fun mirror() = copy(flipped = !flipped, crop = Rect(1 - crop.right, crop.top, 1 - crop.left, crop.bottom))
}

internal class Photo(val image: Bitmap) {
    /** The photo in blocks too large to read anything in. */
    val blocks: Bitmap by lazy {
        var now = image
        val most = 28
        while (maxOf(now.width, now.height) > most * 2) now = Bitmap.createScaledBitmap(now, (now.width / 2).coerceAtLeast(1), (now.height / 2).coerceAtLeast(1), true)
        val rate = most.toFloat() / maxOf(now.width, now.height)
        if (rate >= 1) now else Bitmap.createScaledBitmap(now, (now.width * rate).toInt().coerceAtLeast(1), (now.height * rate).toInt().coerceAtLeast(1), true)
    }

    fun size(edit: PhotoEdit) = if (edit.turns % 2 == 0) Size(image.width.toFloat(), image.height.toFloat()) else Size(image.height.toFloat(), image.width.toFloat())

    /** From the photo as it was taken to the turned one. */
    fun turned(edit: PhotoEdit) = Matrix().apply {
        val to = size(edit)
        postTranslate(-image.width / 2f, -image.height / 2f)
        postRotate(edit.turns * 90f)
        if (edit.flipped) postScale(-1f, 1f)
        postTranslate(to.width / 2f, to.height / 2f)
    }

    /** Draws photo and lines. [place]: from the turned photo to the canvas. */
    fun draw(canvas: Canvas, edit: PhotoEdit, place: Matrix, lines: List<Line> = edit.lines) {
        canvas.save()
        canvas.concat(Matrix(turned(edit)).apply { postConcat(place) })
        canvas.drawBitmap(image, 0f, 0f, Paint(Paint.FILTER_BITMAP_FLAG))
        val longest = maxOf(image.width, image.height)
        for (line in lines) {
            val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                style = Paint.Style.STROKE
                strokeCap = Paint.Cap.ROUND
                strokeJoin = Paint.Join.ROUND
                strokeWidth = line.width * longest
                when (line.brush) {
                    Brush.PEN -> color = line.color.toArgb()
                    Brush.MARKER -> color = line.color.copy(alpha = .45f).toArgb()
                    Brush.BLUR -> shader = BitmapShader(blocks, Shader.TileMode.CLAMP, Shader.TileMode.CLAMP).apply {
                        setLocalMatrix(Matrix().apply { setScale(image.width / blocks.width.toFloat(), image.height / blocks.height.toFloat()) })
                    }
                }
            }
            val path = Path()
            line.points.forEachIndexed { index, point ->
                val x = point.x * image.width
                val y = point.y * image.height
                if (index == 0) { path.moveTo(x, y); path.lineTo(x + .01f, y) } else {
                    val before = line.points[index - 1]
                    path.quadTo(before.x * image.width, before.y * image.height, (x + before.x * image.width) / 2, (y + before.y * image.height) / 2)
                    if (index == line.points.lastIndex) path.lineTo(x, y)
                }
            }
            canvas.drawPath(path, paint)
        }
        canvas.restore()
    }

    /** [ground]: what shows where the photo is clear. */
    fun result(edit: PhotoEdit, ground: Int = android.graphics.Color.WHITE): Bitmap {
        val from = size(edit)
        val out = Bitmap.createBitmap((from.width * edit.crop.width).toInt().coerceAtLeast(1), (from.height * edit.crop.height).toInt().coerceAtLeast(1), Bitmap.Config.ARGB_8888)
        val canvas = Canvas(out)
        canvas.drawColor(ground)
        draw(canvas, edit, Matrix().apply { setTranslate(-edit.crop.left * from.width, -edit.crop.top * from.height) })
        return out
    }
}

/** A new file with [photo] as [edit] makes it. It holds nothing else of the old one, neither what was cut off nor where it was taken. */
internal fun editedFile(photo: File, edit: PhotoEdit): File {
    val out = Photo(plainBitmap(ImageDecoder.createSource(photo), 4096)).result(edit)
    val file = File(FriendsHost.newOutgoingFolder(), "0/${photo.nameWithoutExtension}.jpg").apply { parentFile?.mkdirs() }
    file.outputStream().use { check(out.compress(Bitmap.CompressFormat.JPEG, 90, it)) }
    return file
}

private val inks = listOf(Color(0xFFFF3B30), Color(0xFFFF9500), Color(0xFFFFCC00), Color(0xFF34C759), Color(0xFF0A84FF), Color(0xFFAF52DE), Color.White, Color.Black)
private val names = listOf("Red", "Orange", "Yellow", "Green", "Blue", "Purple", "White", "Black")

/** Cut, turn and draw on [photo], which is black around. [use] gets what was changed; nothing is changed in the file here. */
@Composable
internal fun PhotoEditor(photo: Photo, before: PhotoEdit, drawing: Boolean, saving: Boolean, close: () -> Unit, use: (PhotoEdit) -> Unit) {
    var edit by remember { mutableStateOf(before) }
    var brush by remember { mutableStateOf(Brush.PEN) }
    var ink by remember { mutableIntStateOf(0) }
    var thick by remember { mutableFloatStateOf(.35f) }
    BackHandler(onBack = close)
    // Nothing behind it takes a touch.
    Box(Modifier.fillMaxSize().background(Color.Black).pointerInput(Unit) { detectTapGestures {} }) {
    Column(Modifier.fillMaxSize().safeDrawingPadding()) {
        Box(Modifier.fillMaxWidth().weight(1f)) {
            if (drawing) DrawArea(photo, edit, brush, inks[ink], thick) { edit = edit.copy(lines = edit.lines + it) }
            else CropArea(photo, edit) { edit = edit.copy(crop = it) }
        }
        if (drawing) {
            if (brush != Brush.BLUR) Row(Modifier.fillMaxWidth().padding(horizontal = 8.dp), Arrangement.SpaceEvenly) {
                inks.forEachIndexed { index, color ->
                    Box(Modifier.weight(1f, fill = false).size(40.dp).selectable(ink == index, role = Role.RadioButton) { ink = index }
                        .semantics { contentDescription = names[index] }, Alignment.Center) {
                        Box(Modifier.size(if (ink == index) 32.dp else 24.dp).background(color, CircleShape).border(2.dp, Color.White.copy(alpha = if (ink == index) 1f else .35f), CircleShape))
                    }
                }
            }
            Slider(thick, { thick = it }, Modifier.padding(horizontal = 28.dp).semantics { contentDescription = "Thickness" })
            Row(Modifier.fillMaxWidth().padding(horizontal = 8.dp), Arrangement.SpaceEvenly, Alignment.CenterVertically) {
                for (choice in Brush.entries) FilterChip(brush == choice, { brush = choice }, { Text(choice.label) })
                TextButton({ edit = edit.copy(lines = edit.lines.dropLast(1)) }, enabled = edit.lines.isNotEmpty()) { Text("Undo") }
            }
        } else Row(Modifier.fillMaxWidth().padding(vertical = 6.dp), Arrangement.SpaceEvenly, Alignment.CenterVertically) {
            TelegramButton(R.drawable.msg_photo_rotate, "Turn left", Color.White) { edit = edit.left() }
            TelegramButton(R.drawable.msg_photo_flip, "Mirror", Color.White) { edit = edit.mirror() }
            TextButton({ edit = PhotoEdit(lines = edit.lines) }, enabled = edit.turns != 0 || edit.flipped || !edit.whole) { Text("Reset") }
        }
        Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 6.dp), Arrangement.SpaceBetween) {
            TextButton(close, enabled = !saving) { Text("Cancel") }
            Button({ use(edit) }, enabled = !saving) { Text("Done") }
        }
    }
    if (saving) Box(Modifier.fillMaxSize().pointerInput(Unit) { awaitPointerEventScope { while (true) awaitPointerEvent().changes.forEach { it.consume() } } }, Alignment.Center) {
        CircularProgressIndicator(color = Color.White)
    }
    }
}

/** Where [part] of the turned photo lies when it is shown as large as [room] allows, moved by [pan] and enlarged by [zoom]. */
private class PhotoPlace(from: Size, val part: Rect, room: Size, zoom: Float = 1f, pan: Offset = Offset.Zero) {
    private val wide = from.width * part.width
    private val high = from.height * part.height
    val scale = minOf(room.width / wide, room.height / high) * zoom
    private val start = Offset((room.width - wide * scale) / 2, (room.height - high * scale) / 2) + pan
    val area = Rect(start, Size(wide * scale, high * scale))
    val matrix = Matrix().apply {
        setTranslate(-part.left * from.width, -part.top * from.height)
        postScale(scale, scale)
        postTranslate(start.x, start.y)
    }
}

@Composable
private fun DrawArea(photo: Photo, edit: PhotoEdit, brush: Brush, ink: Color, thick: Float, add: (Line) -> Unit) {
    var room by remember { mutableStateOf(Size.Zero) }
    var zoom by remember { mutableFloatStateOf(1f) }
    var pan by remember { mutableStateOf(Offset.Zero) }
    var drawn by remember { mutableStateOf<Line?>(null) }
    val now by rememberUpdatedState(edit)
    val longest = maxOf(photo.image.width, photo.image.height)
    val screen = with(LocalDensity.current) { (3 + thick * 45).dp.toPx() } * if (brush == Brush.PEN) .5f else 1f
    val done by rememberUpdatedState(add)
    Canvas(Modifier.fillMaxSize().clipToBounds().onSizeChanged { room = it.toSize() }.semantics { contentDescription = "Photo to draw on" }
        .pointerInput(brush, ink, screen) {
            awaitEachGesture {
                val down = awaitFirstDown()
                val place = PhotoPlace(photo.size(now), now.crop, room, zoom, pan)
                val back = Matrix().also { Matrix(photo.turned(now)).apply { postConcat(place.matrix) }.invert(it) }
                fun spot(at: Offset) = floatArrayOf(at.x, at.y).also(back::mapPoints).let { Offset(it[0] / photo.image.width, it[1] / photo.image.height) }
                var line: Line? = Line(brush, ink, screen / place.scale / longest, listOf(spot(down.position)))
                drawn = line
                while (true) {
                    val event = awaitPointerEvent()
                    val fingers = event.changes.filter { it.pressed }
                    if (fingers.isEmpty()) {
                        // Up to where the finger was lifted.
                        val up = event.changes.first()
                        if (up.positionChanged()) line = line?.let { Line(brush, ink, it.width, it.points + up.historical.map { at -> spot(at.position) } + spot(up.position)) }
                        break
                    }
                    if (fingers.size > 1) {
                        // Two fingers move and enlarge the photo. The line that the first one began isn't meant.
                        line = null
                        drawn = null
                        val next = (zoom * event.calculateZoom()).coerceIn(1f, 6f)
                        val center = event.calculateCentroid() - Offset(room.width / 2, room.height / 2)
                        val base = PhotoPlace(photo.size(now), now.crop, room).area
                        val moved = (pan - center) * (next / zoom) + center + event.calculatePan()
                        val spareX = maxOf(0f, (base.width * next - room.width) / 2)
                        val spareY = maxOf(0f, (base.height * next - room.height) / 2)
                        zoom = next
                        pan = Offset(moved.x.coerceIn(-spareX, spareX), moved.y.coerceIn(-spareY, spareY))
                    } else line?.let { sofar ->
                        val change = fingers.single()
                        if (change.positionChanged()) line = Line(brush, ink, sofar.width,
                            sofar.points + change.historical.map { spot(it.position) } + spot(change.position)).also { drawn = it }
                    }
                    event.changes.forEach { it.consume() }
                }
                line?.let(done)
                drawn = null
            }
        }) {
        if (room == Size.Zero) return@Canvas
        val place = PhotoPlace(photo.size(edit), edit.crop, size, zoom, pan)
        val canvas = drawContext.canvas.nativeCanvas
        canvas.save()
        canvas.clipRect(place.area.left, place.area.top, place.area.right, place.area.bottom)
        photo.draw(canvas, edit, place.matrix, edit.lines + listOfNotNull(drawn))
        canvas.restore()
    }
}

/** [square]: all sides stay equal. [ground]: behind what is clear in the photo. */
@Composable
internal fun CropArea(photo: Photo, edit: PhotoEdit, square: Boolean = false, ground: Color = Color.Transparent, change: (Rect) -> Unit) {
    var room by remember { mutableStateOf(Size.Zero) }
    val now by rememberUpdatedState(edit)
    val set by rememberUpdatedState(change)
    val equal by rememberUpdatedState(square)
    val margin = with(LocalDensity.current) { 24.dp.toPx() }
    val reach = with(LocalDensity.current) { 32.dp.toPx() }
    val least = with(LocalDensity.current) { 56.dp.toPx() }
    fun inner(all: Size) = Size((all.width - margin * 2).coerceAtLeast(1f), (all.height - margin * 2).coerceAtLeast(1f))
    fun frame(area: Rect, crop: Rect) = Rect(area.left + crop.left * area.width, area.top + crop.top * area.height,
        area.left + crop.right * area.width, area.top + crop.bottom * area.height)
    Canvas(Modifier.fillMaxSize().onSizeChanged { room = it.toSize() }.semantics { contentDescription = "Drag the corners to cut the photo" }
        .pointerInput(Unit) {
            awaitEachGesture {
                val down = awaitFirstDown()
                val area = PhotoPlace(photo.size(now), Rect(0f, 0f, 1f, 1f), inner(room)).area.translate(margin, margin)
                val start = frame(area, now.crop)
                val at = down.position
                val inside = start.inflate(reach).contains(at)
                var left = inside && abs(at.x - start.left) < reach
                var right = inside && abs(at.x - start.right) < reach
                var top = inside && abs(at.y - start.top) < reach
                var bottom = inside && abs(at.y - start.bottom) < reach
                if (left && right) { left = at.x < start.center.x; right = !left }
                if (top && bottom) { top = at.y < start.center.y; bottom = !top }
                val whole = inside && !left && !right && !top && !bottom
                if (!inside) return@awaitEachGesture
                // A small photo can be narrower than the least frame.
                val leastX = minOf(least, area.width)
                val leastY = minOf(least, area.height)
                while (true) {
                    val event = awaitPointerEvent()
                    val finger = event.changes.firstOrNull { it.id == down.id }?.takeIf { it.pressed } ?: break
                    val by = finger.position - at
                    val next = if (whole) start.translate(by.x.coerceIn(area.left - start.left, area.right - start.right),
                        by.y.coerceIn(area.top - start.top, area.bottom - start.bottom))
                    else if (equal) squareFrame(start, area, by, left, right, top, bottom, minOf(leastX, leastY))
                    else Rect(if (left) (start.left + by.x).coerceIn(area.left, maxOf(area.left, start.right - leastX)) else start.left,
                        if (top) (start.top + by.y).coerceIn(area.top, maxOf(area.top, start.bottom - leastY)) else start.top,
                        if (right) (start.right + by.x).coerceIn(minOf(area.right, start.left + leastX), area.right) else start.right,
                        if (bottom) (start.bottom + by.y).coerceIn(minOf(area.bottom, start.top + leastY), area.bottom) else start.bottom)
                    set(Rect(((next.left - area.left) / area.width).coerceIn(0f, 1f), ((next.top - area.top) / area.height).coerceIn(0f, 1f),
                        ((next.right - area.left) / area.width).coerceIn(0f, 1f), ((next.bottom - area.top) / area.height).coerceIn(0f, 1f)))
                    finger.consume()
                }
            }
        }) {
        val place = PhotoPlace(photo.size(edit), Rect(0f, 0f, 1f, 1f), inner(size))
        val area = place.area.translate(margin, margin)
        drawRect(ground, area.topLeft, area.size)
        photo.draw(drawContext.canvas.nativeCanvas, edit, Matrix(place.matrix).apply { postTranslate(margin, margin) })
        val cut = frame(area, edit.crop)
        val shade = Color.Black.copy(alpha = .6f)
        drawRect(shade, area.topLeft, Size(area.width, cut.top - area.top))
        drawRect(shade, Offset(area.left, cut.bottom), Size(area.width, area.bottom - cut.bottom))
        drawRect(shade, Offset(area.left, cut.top), Size(cut.left - area.left, cut.height))
        drawRect(shade, Offset(cut.right, cut.top), Size(area.right - cut.right, cut.height))
        for (third in 1..2) {
            val x = cut.left + cut.width * third / 3
            val y = cut.top + cut.height * third / 3
            drawLine(Color.White.copy(alpha = .4f), Offset(x, cut.top), Offset(x, cut.bottom), 1.dp.toPx())
            drawLine(Color.White.copy(alpha = .4f), Offset(cut.left, y), Offset(cut.right, y), 1.dp.toPx())
        }
        drawRect(Color.White, cut.topLeft, cut.size, style = Stroke(1.5.dp.toPx()))
        val arm = 20.dp.toPx()
        val bold = 4.dp.toPx()
        for (corner in listOf(cut.topLeft to Offset(1f, 1f), cut.topRight to Offset(-1f, 1f), cut.bottomLeft to Offset(1f, -1f), cut.bottomRight to Offset(-1f, -1f))) {
            val (from, way) = corner
            drawLine(Color.White, from - Offset(way.x * bold / 2, 0f), from + Offset(way.x * arm, 0f), bold)
            drawLine(Color.White, from - Offset(0f, way.y * bold / 2), from + Offset(0f, way.y * arm), bold)
        }
    }
}

/** The equal-sided frame after a side or corner of [start] was moved [by]. The corner across from it, or the upper left one, stays. */
private fun squareFrame(start: Rect, area: Rect, by: Offset, left: Boolean, right: Boolean, top: Boolean, bottom: Boolean, least: Float): Rect {
    val wider = if (left) -by.x else if (right) by.x else null
    val higher = if (top) -by.y else if (bottom) by.y else null
    val room = minOf(if (left) start.right - area.left else area.right - start.left, if (top) start.bottom - area.top else area.bottom - start.top)
    val side = (start.width + listOfNotNull(wider, higher).maxBy(::abs)).coerceIn(minOf(least, room), room)
    val x = if (left) start.right - side else start.left
    val y = if (top) start.bottom - side else start.top
    return Rect(x, y, x + side, y + side)
}
