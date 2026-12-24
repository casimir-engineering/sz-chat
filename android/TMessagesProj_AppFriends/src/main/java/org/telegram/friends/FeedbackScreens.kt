package org.telegram.friends

import android.widget.Toast
import androidx.compose.foundation.*
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.window.SecureFlagPolicy
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import kotlin.math.roundToInt

/** For a control that reaches the right edge of the screen: the feedback button moves out of its way. */
internal fun Modifier.keepClear(): Modifier = composed {
    val key = remember { Any() }
    val root = LocalView.current.rootView
    DisposableEffect(key) { onDispose { Feedback.taken.remove(key) } }
    onGloballyPositioned {
        val area = it.boundsInWindow()
        if (Feedback.taken[key]?.second != area) Feedback.taken[key] = root to area
    }
}

/** The small button on the edge. It can be dragged up and down. */
@Composable
internal fun FeedbackEdge(screen: String) {
    val view = LocalView.current
    val button = FeedbackButton.of(LocalContext.current)
    if (!Feedback.available || !button.shown || inCall || Feedback.draft != null) return
    var area by remember { mutableStateOf(Rect.Zero) }
    var dragged by remember { mutableStateOf<Float?>(null) }
    val density = LocalDensity.current
    val width = with(density) { 18.dp.toPx() }
    val height = with(density) { 48.dp.toPx() }
    Box(Modifier.fillMaxSize().onGloballyPositioned { area = it.boundsInWindow() }) {
        val room = area.height - height
        if (room <= 0f) return@Box
        val controls = Feedback.taken.values.filter { (root, rect) ->
            root === view.rootView && !rect.isEmpty && rect.right > area.right - width && rect.left < area.right
        }.map { (_, rect) -> rect.top - area.top..rect.bottom - area.top }
        val top = dragged?.coerceIn(0f, room) ?: freeSpot(button.place * room, height, 0f, area.height, controls) ?: return@Box
        val currentTop by rememberUpdatedState(top)
        val currentRoom by rememberUpdatedState(room)
        Box(Modifier.align(Alignment.TopEnd).offset { IntOffset(0, top.roundToInt()) }.size(18.dp, 48.dp)
            // Otherwise a drag that begins here could count as the system's back gesture.
            .systemGestureExclusion()
            .draggable(rememberDraggableState { change -> dragged = (dragged ?: currentTop) + change }, Orientation.Vertical,
                onDragStarted = { dragged = currentTop },
                onDragStopped = {
                    dragged?.let { button.move(it / currentRoom) }
                    dragged = null
                })
            .clickable(interactionSource = null, indication = null, onClickLabel = "Send feedback", role = Role.Button) {
                Feedback.open(view, screen)
            }
            .drawWithContent { if (!FeedbackPicture.taking) drawContent() },
            contentAlignment = Alignment.CenterEnd) {
            Box(Modifier.size(14.dp, 44.dp).background(MaterialTheme.colorScheme.primary.copy(alpha = .8f),
                RoundedCornerShape(topStart = 7.dp, bottomStart = 7.dp)), Alignment.Center) {
                Icon(painterResource(R.drawable.feedback), "Send feedback", Modifier.size(12.dp),
                    tint = MaterialTheme.colorScheme.onPrimary)
            }
        }
    }
}

@Composable
internal fun FeedbackSheet() {
    val draft = Feedback.draft ?: return
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var include by remember(draft) { mutableStateOf(draft.picture != null) }
    var hide by remember(draft) { mutableStateOf(true) }
    var contact by remember(draft) { mutableStateOf(false) }
    var sending by remember(draft) { mutableStateOf(false) }
    var failed by remember(draft) { mutableStateOf(false) }
    var large by remember(draft) { mutableStateOf(false) }
    val picture = draft.picture?.takeIf { include }?.let { if (hide) it.hidden else it.open }
    val tooLong = Feedback.text.length > 8000
    val colors = MaterialTheme.colorScheme
    fun close() { if (!sending) Feedback.draft = null }
    var typing by remember { mutableStateOf(false) }
    // Cancel and Send stay above the keyboard; the texts scroll, and the picture makes room.
    AlertDialog(onDismissRequest = ::close, modifier = Modifier.safeDrawingPadding(),
        properties = DialogProperties(dismissOnClickOutside = false, decorFitsSystemWindows = false,
            securePolicy = SecureFlagPolicy.SecureOn),
        title = { Text("Send feedback") },
        text = { typing = WindowInsets.ime.getBottom(LocalDensity.current) > 0
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            if (picture != null) Image(remember(picture) { picture.asImageBitmap() }, "Screenshot that will be sent",
                Modifier.align(Alignment.CenterHorizontally).heightIn(max = if (typing) 110.dp else 260.dp).border(1.dp, colors.outlineVariant)
                    .clickable(onClickLabel = "Enlarge") { large = true })
            OutlinedTextField(Feedback.text, { Feedback.text = it }, Modifier.fillMaxWidth(), enabled = !sending, minLines = 3,
                maxLines = 8, isError = tooLong, placeholder = { Text("What went wrong, or what would you like?") })
            if (tooLong) Text("Message is too long.", color = colors.error)
            if (draft.picture != null) {
                FeedbackChoice("Include screenshot", include, !sending) { include = it }
                if (include) FeedbackChoice("Hide messages and names", hide, !sending) { hide = it }
            }
            FeedbackChoice("You can answer me", contact, !sending, "Sends your name and Friends ID") { contact = it }
            Text("The SZ Chat team gets this with your app and Android version, phone model, language and the name of this screen.",
                fontSize = 13.sp, color = colors.onSurfaceVariant)
            if (failed) Text("Couldn’t send. Please try again.", Modifier.semantics { liveRegion = LiveRegionMode.Polite },
                color = colors.error)
        } },
        confirmButton = { TextButton(enabled = !sending && !tooLong && (picture != null || Feedback.text.isNotBlank()), onClick = {
            sending = true
            failed = false
            scope.launch {
                try {
                    Feedback.send(context.applicationContext, picture, hide, contact, draft.screen)
                    Feedback.draft = null
                    Toast.makeText(context, "Thank you. Your feedback is on its way.", Toast.LENGTH_SHORT).show()
                } catch (cancel: CancellationException) { sending = false; throw cancel }
                catch (_: Exception) { failed = true; sending = false }
            }
        }) { Text(if (sending) "Sending…" else "Send") } },
        dismissButton = { TextButton(::close, enabled = !sending) { Text("Cancel") } })
    if (large && picture != null) Dialog({ large = false }, DialogProperties(usePlatformDefaultWidth = false,
        decorFitsSystemWindows = false, securePolicy = SecureFlagPolicy.SecureOn)) {
        Image(remember(picture) { picture.asImageBitmap() }, "Screenshot that will be sent",
            Modifier.fillMaxSize().background(Color.Black).clickable(onClickLabel = "Close") { large = false }.safeDrawingPadding())
    }
}

@Composable
private fun FeedbackChoice(title: String, value: Boolean, enabled: Boolean, note: String = "", set: (Boolean) -> Unit) {
    Row(Modifier.fillMaxWidth().toggleable(value, enabled = enabled, role = Role.Switch, onValueChange = set).heightIn(min = 48.dp),
        verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f).padding(end = 12.dp)) {
            Text(title, fontSize = 16.sp, color = MaterialTheme.colorScheme.onSurface)
            if (note.isNotEmpty()) Text(note, fontSize = 13.sp)
        }
        Switch(value, null, enabled = enabled)
    }
}
