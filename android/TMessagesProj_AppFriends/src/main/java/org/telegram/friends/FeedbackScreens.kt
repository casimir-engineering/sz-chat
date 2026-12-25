package org.telegram.friends

import android.app.Activity
import android.widget.Toast
import androidx.activity.compose.LocalActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts.PickVisualMedia
import androidx.activity.result.contract.ActivityResultContracts.StartActivityForResult
import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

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

/** The small button on the edge, above everything the app shows. It can be dragged up and down. */
@Composable
internal fun FeedbackEdge(screen: String) {
    val activity = LocalActivity.current ?: return
    val button = FeedbackButton.of(activity)
    var area by remember { mutableStateOf(Rect.Zero) }
    Box(Modifier.fillMaxSize().onGloballyPositioned { area = it.boundsInWindow() })
    if (!Feedback.available || !button.shown || Feedback.draft != null || area.isEmpty) return
    val window = remember(activity) { FeedbackWindow(activity, button) }
    DisposableEffect(window) { onDispose(window::close) }
    val colors = MaterialTheme.colorScheme
    val controls = Feedback.taken.values.toList()
    val place = button.place
    SideEffect { window.show(screen, area, place, controls, colors.primary.copy(alpha = .8f).toArgb(), colors.onPrimary.toArgb()) }
}

@Composable
internal fun FeedbackSheet() {
    val activity = LocalActivity.current
    // A screen that closes takes its form along. What was written stays.
    DisposableEffect(activity) { onDispose {
        if (activity?.isFinishing == true && Feedback.draft?.owner == activity.javaClass) Feedback.draft = null
    } }
    val draft = Feedback.draft?.takeIf { it.owner == activity?.javaClass } ?: return
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var include by remember(draft) { mutableStateOf(draft.picture != null) }
    var hide by remember(draft) { mutableStateOf(true) }
    var contact by remember(draft) { mutableStateOf(false) }
    var sending by remember(draft) { mutableStateOf(false) }
    var failed by remember(draft) { mutableStateOf(false) }
    var large by remember(draft) { mutableStateOf(false) }
    val own = draft.own
    val picture = if (!include) null else own ?: draft.picture?.let { if (hide) it.hidden else it.open }
    var unread by remember(draft) { mutableStateOf(false) }
    val picker = rememberLauncherForActivityResult(PickVisualMedia()) { uri ->
        if (uri != null) scope.launch {
            unread = false
            try {
                draft.own = withContext(Dispatchers.IO) { profileBitmap(context, uri, 2400) }
                include = true
            } catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { unread = true }
        }
    }
    var missed by remember(draft) { mutableStateOf(false) }
    val question = rememberLauncherForActivityResult(StartActivityForResult()) { answer ->
        val consent = answer.data
        val field = draft.field
        if (answer.resultCode != Activity.RESULT_OK || consent == null || field == null || activity == null) draft.retaking = false
        else scope.launch {
            try {
                val whole = pictureWithKeyboard(activity, field, consent)
                if (whole != null) { draft.picture = whole; draft.field = null } else missed = true
            } finally { draft.retaking = false }
        }
    }
    val tooLong = Feedback.text.length > 8000
    val colors = MaterialTheme.colorScheme
    fun close() { if (!sending) Feedback.draft = null }
    var typing by remember { mutableStateOf(false) }
    if (draft.retaking) return
    // Cancel and Send stay above the keyboard; the texts scroll, and the picture makes room.
    AlertDialog(onDismissRequest = ::close, modifier = Modifier.safeDrawingPadding(),
        properties = DialogProperties(dismissOnClickOutside = false, decorFitsSystemWindows = false),
        title = { Text("Send feedback") },
        text = { typing = WindowInsets.ime.getBottom(LocalDensity.current) > 0
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            if (picture != null) Image(remember(picture) { picture.asImageBitmap() }, "Screenshot that will be sent",
                Modifier.align(Alignment.CenterHorizontally).heightIn(max = if (typing) 110.dp else 260.dp).border(1.dp, colors.outlineVariant)
                    .clickable(onClickLabel = "Enlarge") { large = true })
            if (draft.field != null && own == null && include && !ProjectionService.busy) Column {
                TextButton({
                    missed = false
                    draft.retaking = true
                    try { question.launch(screenQuestion(context)) } catch (_: Exception) { draft.retaking = false; missed = true }
                }, enabled = !sending, contentPadding = PaddingValues(vertical = 8.dp)) { Text("Show the keyboard too") }
                Text(if (missed) "Couldn’t show the keyboard. The picture stays as it was."
                    else "Android will ask to share your screen. The app takes one picture, then sharing stops.",
                    Modifier.semantics { liveRegion = LiveRegionMode.Polite }, fontSize = 13.sp,
                    color = if (missed) colors.error else colors.onSurfaceVariant)
            }
            OutlinedTextField(Feedback.text, { Feedback.text = it }, Modifier.fillMaxWidth(), enabled = !sending, minLines = 3,
                maxLines = 8, isError = tooLong, placeholder = { Text("What went wrong, or what would you like?") })
            if (tooLong) Text("Message is too long.", color = colors.error)
            if (own != null && include) Text("Names can’t be hidden in your own screenshot. We can read everything in it.", color = colors.onSurface)
            val flush = PaddingValues(vertical = 8.dp)
            if (own != null && draft.picture != null) TextButton({ draft.own = null }, enabled = !sending, contentPadding = flush) { Text("Use the picture of this screen") }
            else TextButton({
                try { picker.launch(PickVisualMediaRequest(PickVisualMedia.ImageOnly)) } catch (_: Exception) { unread = true }
            }, enabled = !sending, contentPadding = flush) { Text(if (draft.picture != null || own != null) "Use a screenshot instead" else "Add a screenshot") }
            if (unread) Text("This photo couldn’t be opened. Try another one.", color = colors.error)
            if (draft.picture != null || own != null) {
                FeedbackChoice("Include screenshot", include, !sending) { include = it }
                if (include && own == null) FeedbackChoice("Hide messages and names", hide, !sending) { hide = it }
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
                    Feedback.send(context.applicationContext, picture, hide && own == null, contact, draft.screen)
                    Feedback.draft = null
                    Toast.makeText(context, "Thank you. Your feedback is on its way.", Toast.LENGTH_SHORT).show()
                } catch (cancel: CancellationException) { sending = false; throw cancel }
                catch (_: Exception) { failed = true; sending = false }
            }
        }) { Text(if (sending) "Sending…" else "Send") } },
        dismissButton = { TextButton(::close, enabled = !sending) { Text("Cancel") } })
    if (large && picture != null) Dialog({ large = false }, DialogProperties(usePlatformDefaultWidth = false,
        decorFitsSystemWindows = false)) {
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
