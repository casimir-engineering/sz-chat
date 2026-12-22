package org.telegram.friends

import android.view.Surface
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.rememberTransformableState
import androidx.compose.foundation.gestures.transformable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

private val galleryInk = Color(0xFF112539)
private val glass = Color.Black.copy(.66f)

@Composable
internal fun GalleryContent(
    client: CallControls, video: CallVideo, session: GallerySession, sending: VideoActions?,
    name: String, people: String, started: Long, warn: Boolean,
) {
    val directory = video.sources
    val choice = session.layout
    val featured = choice.featured(directory)
    val show = !video.controlsHidden
    var choose by remember(session) { mutableStateOf(false) }
    val status = when {
        video.sharing -> if (video.sendingPaused) "Sharing paused" else "Sharing your screen"
        video.interrupted == Source.Screen -> "Screen sharing stopped · Voice call continues"
        video.interrupted == Source.Camera -> "Camera stopped · Voice call continues"
        session.capacity < GALLERY_LIMIT -> "Fewer videos on this device"
        else -> people
    }
    Column(Modifier.fillMaxSize().background(Color(0xFF0E1926)).safeDrawingPadding()) {
        if (show) Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text(name, maxLines = 1, overflow = TextOverflow.Ellipsis, color = Color.White,
                    fontSize = 16.sp, fontWeight = FontWeight.Medium)
                Text(status, maxLines = 1, overflow = TextOverflow.Ellipsis, fontSize = 13.sp,
                    color = if (video.sharing) Color(0xFF7BEAD5) else Color.White.copy(.8f))
            }
            CallDuration(started)
            Spacer(Modifier.width(12.dp))
            TextButton(onClick = video::dismissVideo) { Text("Hide video", color = Color(0xFF83CCFF)) }
        }
        BoxWithConstraints(Modifier.weight(1f).fillMaxWidth().padding(horizontal = 4.dp)) {
            val count = session.tiles.size
            if (count == 0) Box(Modifier.matchParentSize().clickable(onClick = video::toggleControls)) {
                Text("Waiting for video…", Modifier.align(Alignment.Center), color = Color.White)
            }
            val columns = if (count <= 1 || (count == 2 && maxHeight >= maxWidth)) 1 else 2
            val rows = if (count > columns) 2 else 1
            val width = maxWidth / columns
            val height = maxHeight / rows
            // Keep a publisher's AndroidView in the same composition slot as
            // its tile expands: no texture/decoder restart on pin or unpin.
            session.tiles.forEachIndexed { index, tile ->
                key(tile) {
                    val last = index == 2 && count == 3
                    val size = if (last) maxWidth else width
                    val bounds = Modifier.offset(width * (index % columns), height * (index / columns))
                        .size(size, height).padding(2.dp)
                    val expand = featured == null
                    GalleryPicture(session, tile, bounds, expand, show, video::toggleControls) {
                        session.select(if (expand) GalleryLayout(pin = tile.publisher)
                            else GalleryLayout(grid = true), directory)
                    }
                }
            }
        }
        if (show && warn) Text("Some people may disconnect if you leave.",
            Modifier.align(Alignment.CenterHorizontally).semantics { liveRegion = LiveRegionMode.Polite },
            color = Color(0xFFFFDEA1), fontSize = 13.sp)
        if (show && sending?.source == Source.Screen) {
            Box(Modifier.align(Alignment.CenterHorizontally)) { TextPrioritySwitch(video) }
        }
        if (show) Row(Modifier.fillMaxWidth().padding(horizontal = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            GalleryMode("Auto", choice.pin == null && !choice.grid) { session.select(GalleryLayout(), directory) }
            GalleryMode("Grid", choice.grid) { session.select(GalleryLayout(grid = true), directory) }
            Row(Modifier.weight(1f).heightIn(min = 48.dp).clickable(role = Role.Button) { choose = true }
                .semantics { contentDescription = "Choose video" }.padding(horizontal = 8.dp),
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.End) {
                Icon(painterResource(R.drawable.msg_pin), null, Modifier.size(18.dp), Color.White)
                Text(choice.pin?.name ?: "Pin video", Modifier.padding(start = 6.dp).weight(1f, fill = false),
                    maxLines = 1, overflow = TextOverflow.Ellipsis, color = Color.White, fontSize = 14.sp)
                Text(" ▾", color = Color.White)
            }
        }
        if (show) Row(Modifier.fillMaxWidth().padding(bottom = 6.dp), horizontalArrangement = Arrangement.SpaceEvenly) {
            GalleryButton(if (client.muted) R.drawable.msg_voice_muted else R.drawable.msg_voice_unmuted,
                if (client.muted) "Unmute" else "Mute", client.muted, click = client::mute)
            if (sending != null) when (sending.source) {
                Source.Camera -> {
                    GalleryButton(R.drawable.msg_videocall, "Stop video", true, click = sending.stop)
                    GalleryButton(R.drawable.msg_photo_switch2, "Flip camera", click = sending.flip)
                }
                Source.Screen -> GalleryButton(R.drawable.msg_screencast_off, "Stop sharing", true, click = sending.stop)
                Source.Off -> {
                    GalleryButton(R.drawable.msg_videocall, "Start video", click = sending.startCamera)
                    GalleryButton(R.drawable.msg_screencast, "Share screen", click = sending.startScreen)
                }
            }
            GalleryButton(if (client.speaker) R.drawable.msg_call_earpiece else R.drawable.msg_call_speaker,
                if (client.speaker) "Default" else "Speaker", client.speaker, click = client::route)
            GalleryButton(R.drawable.msg_endcall, "Leave call", leave = true) { client.end() }
        }
    }
    if (choose) PublisherDialog(directory, choice.pin?.id.orEmpty(), { choose = false }) {
        session.select(GalleryLayout(pin = it), directory)
    }
}

@Composable
private fun GalleryButton(icon: Int, label: String, active: Boolean = false, leave: Boolean = false, click: () -> Unit) {
    IconButton(onClick = click, modifier = Modifier.background(
        if (leave) Color(0xFFCB3744) else if (active) Color.White else Color.White.copy(.16f), CircleShape)) {
        Icon(painterResource(icon), label, Modifier.size(25.dp), tint = if (active) galleryInk else Color.White)
    }
}

@Composable
private fun GalleryMode(label: String, active: Boolean, click: () -> Unit) {
    TextButton(onClick = click, modifier = Modifier.semantics { selected = active },
        colors = ButtonDefaults.textButtonColors(containerColor = if (active) Color(0xFF9CDAFF) else Color.Transparent,
            contentColor = if (active) galleryInk else Color.White)) { Text(label) }
}

@Composable
private fun GalleryPicture(session: GallerySession, tile: GalleryTile, modifier: Modifier, expand: Boolean,
                           show: Boolean, toggle: () -> Unit, pin: () -> Unit) {
    val publisher = tile.publisher
    val screen = publisher.kind == Source.Screen
    val label = publisher.name + " · " + publisher.label
    val action = if (show) "Hide call controls" else "Show call controls"
    val zoom = screen && !expand
    BoxWithConstraints(modifier.clip(RoundedCornerShape(12.dp)).background(Color.Black)) {
        var scale by remember(zoom, tile.shape) { mutableFloatStateOf(1f) }
        var offset by remember(zoom, tile.shape) { mutableStateOf(Offset.Zero) }
        val transform = rememberTransformableState { factor, drag, _ ->
            scale = (scale * factor).coerceIn(1f, 5f)
            val dx = constraints.maxWidth * (scale - 1f) / 2
            val dy = constraints.maxHeight * (scale - 1f) / 2
            offset = Offset((offset.x + drag.x).coerceIn(-dx, dx), (offset.y + drag.y).coerceIn(-dy, dy))
        }
        VideoTexture(Modifier.fillMaxSize().graphicsLayer {
            scaleX = scale; scaleY = scale
            translationX = offset.x; translationY = offset.y
        }, label, tile.shape, false, remote = publisher.kind, recentTiles = { session.presented(tile) }) {
            tile.attach(it?.let(::Surface))
        }
        if (tile.shape == null) {
            Box(Modifier.matchParentSize().background(Color.Black))
            Text("Waiting for video…", Modifier.align(Alignment.Center), color = Color.White)
        }
        val perform by rememberUpdatedState(toggle)
        val gestures = if (!zoom) Modifier.clickable(role = Role.Button, onClick = toggle)
            else Modifier.transformable(transform).pointerInput(tile) {
                detectTapGestures(onDoubleTap = {
                    scale = if (scale > 1f) 1f else 2f
                    offset = Offset.Zero
                }, onTap = { perform() })
            }.semantics { onClick(action) { toggle(); true } }
        Box(Modifier.fillMaxSize().then(gestures).semantics { contentDescription = action })
        if (show) Row(Modifier.align(Alignment.BottomStart).padding(7.dp).background(glass, CircleShape)
            .heightIn(min = 48.dp).clickable(role = Role.Button, onClick = pin)
            .semantics { contentDescription = if (expand) "Pin $label" else "Back to grid" }
            .padding(horizontal = 12.dp), verticalAlignment = Alignment.CenterVertically) {
            Icon(painterResource(if (expand) R.drawable.msg_pin else R.drawable.msg_gallery),
                null, Modifier.size(18.dp), Color.White)
            Text(publisher.name, Modifier.padding(start = 6.dp), color = Color.White,
                fontSize = 13.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
    }
}
