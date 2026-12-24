package org.telegram.friends

import android.Manifest
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.SystemClock
import android.provider.Settings
import android.view.HapticFeedbackConstants
import android.view.View
import androidx.activity.compose.LocalActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Icon
import androidx.compose.material3.TextButton
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.drawIntoCanvas
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File

// Telegram's voice message input: hold to record, slide left to cancel, slide up to go on without holding. Its own view
// can't be used without Telegram's accounts, network and player, so this keeps its measures, times and drawings instead.
// They are in ChatActivityEnterView (RecordCircle, ControlsView, SlideTextView, TimerView) and RecordedAudioPlayerView.
//
// A stopped recording is an ordinary file of the draft. So it stays when the chat is left, for a call and after the app
// was closed, and is only ever sent by the person.

private const val HOLD = 150L

@Stable
internal class VoiceInput(private val context: Context, private val view: View, private val scope: CoroutineScope,
                          private val draft: MutableState<Draft>) {
    enum class Mode { REST, HELD, LOCKED }

    var mode by mutableStateOf(Mode.REST)
        private set
    val motion = VoiceMotion(context.resources.displayMetrics.density)
    // What the composer says at the moment.
    var offered = false
    var ready = false
    var report: (String?) -> Unit = {}
    var submit: () -> Unit = {}

    private var take: VoiceTake? = null
    /** Sending or going on, which first reads the file. */
    var busy by mutableStateOf(false)
        private set
    /** The part of the preview that is kept, 0..1. */
    var from by mutableFloatStateOf(0f)
    var to by mutableFloatStateOf(1f)
    val whole get() = from <= 0f && to >= 1f
    private val tips = context.getSharedPreferences("voice", Context.MODE_PRIVATE)

    val elapsed get() = take?.elapsed ?: motion.lastTime
    val loudness get() = take?.loudness ?: 0f

    /** The recording that waits in the draft. */
    val preview: File? get() = if (!offered || mode != Mode.REST) null else recorded()
    /** Whether the draft is a recording, which needs no name above the field. */
    val holds get() = offered && recorded() != null
    private fun recorded() = draft.value.run { files.singleOrNull()?.takeIf { body.isBlank() && isVoiceFile(it.name) } }

    private fun buzz() {
        @Suppress("DEPRECATION")
        view.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP, HapticFeedbackConstants.FLAG_IGNORE_GLOBAL_SETTING)
    }

    /** True for the first few times something is explained. */
    fun tip(name: String, times: Int): Boolean {
        val seen = tips.getInt(name, 0)
        if (seen < times) tips.edit().putInt(name, seen + 1).apply()
        return seen < times
    }

    fun hint() {
        buzz()
        motion.hint(now())
    }

    fun begin(locked: Boolean = false, before: VoiceSound? = null) {
        if (mode != Mode.REST || inCall || !ready) return
        report(null)
        VoicePlayer.stop()
        buzz()
        take = VoiceTake(context, before) {
            val silent = take?.heard == false
            keep()
            if (silent) report("Couldn’t start the microphone.")
        }
        mode = if (locked) Mode.LOCKED else Mode.HELD
        motion.enter(now(), locked, before != null, showLock = !locked && tip("lock", 3))
    }

    /** The finger moved by this much since it came down. */
    fun move(dx: Float, dy: Float) {
        if (mode != Mode.HELD) return
        motion.drag(dx, dy)
        if (motion.slide <= 0f) cancel()
        else if (motion.up >= motion.toLock && motion.slide >= .7f) {
            mode = Mode.LOCKED
            buzz()
            motion.lock(now(), showPause = tip("pause", 3))
        }
    }

    /** The finger was lifted, or something [broke] the touch. */
    fun release(broke: Boolean) {
        if (mode != Mode.HELD) return
        when {
            broke -> keep()
            elapsed <= VOICE_SHORTEST -> { end(false); motion.leave(now(), VoiceMotion.Exit.SHORT); hint() }
            motion.slide < .45f -> cancel()
            else -> send()
        }
    }

    private fun end(keep: Boolean): File? {
        val current = take ?: return null
        val length = current.elapsed
        motion.lastTime = length
        val file = current.finish(keep)
        take = null
        mode = Mode.REST
        if (keep && file == null && length > VOICE_SHORTEST) report("Couldn’t keep this recording. Please try again.")
        return file
    }

    private fun put(file: File) {
        val old = recorded()
        from = 0f
        to = 1f
        // With other files or words in the draft it is one more file.
        draft.value = draft.value.withFiles((draft.value.files - setOfNotNull(old)) + file)
        old?.let { forgetVoice(it) }
    }

    /** Sends what was recorded, without a preview. */
    fun send() {
        val file = end(true)
        buzz()
        motion.leave(now(), VoiceMotion.Exit.SEND)
        put(file ?: return)
        if (recorded() == file) submit()
    }

    /** Ends the recording and shows it, to listen before sending it. */
    fun keep() {
        if (mode == Mode.REST) return
        val held = mode == Mode.HELD
        val file = end(true)
        buzz()
        motion.leave(now(), if (file == null && recorded() == null) VoiceMotion.Exit.SHORT else VoiceMotion.Exit.STOP)
        file?.let(::put)
        if (held && file != null) tip("pause", 3)
    }

    fun cancel() {
        if (mode == Mode.REST) return
        end(false)
        buzz()
        motion.leave(now(), VoiceMotion.Exit.CANCEL)
        recorded()?.let(::drop)
    }

    private fun drop(file: File) {
        draft.value = draft.value.withFiles(draft.value.files - file)
        forgetVoice(file)
        from = 0f
        to = 1f
    }

    fun delete() {
        val file = preview ?: return
        if (busy) return
        VoicePlayer.stop()
        motion.leave(now(), VoiceMotion.Exit.DELETE)
        drop(file)
    }

    /** What Send does: only the chosen part of a preview goes. */
    fun sendDraft() {
        val file = preview
        if (busy) return
        if (file != null) VoicePlayer.stop()
        if (file == null || whole) return submit()
        cut(file) { sound ->
            val part = withContext(Dispatchers.IO) { runCatching { sound.write() }.getOrNull() }
            if (part == null) return@cut report("Couldn’t trim this recording. Please try again.")
            put(part)
            submit()
        }
    }

    /** Goes on recording after the preview, or after the chosen part of it. */
    fun resume() {
        val file = preview ?: return
        if (busy || !ready) return
        VoicePlayer.stop()
        cut(file) { sound ->
            if (sound.continues) begin(locked = true, before = sound)
            else report("This recording can’t get longer. Send it, then record another.")
        }
    }

    private fun cut(file: File, use: suspend (VoiceSound) -> Unit) {
        busy = true
        scope.launch {
            try {
                val sound = withContext(Dispatchers.IO) { VoiceSound.read(file)?.let { if (whole) it else it.part(from, to) } }
                if (preview != file) return@launch
                if (sound == null) report("Couldn’t read this recording. Delete it and record again.") else use(sound)
            } finally { busy = false }
        }
    }

    fun follow() {
        if (elapsed >= VOICE_LIMIT) keep()
        motion.frame = now()
    }

    var asks by mutableStateOf(false)
    /** Asked once, since what is outside is lost. */
    fun resumeOrAsk() { if (!whole && tips.getInt("trim", 0) == 0) asks = true else resume() }
    fun answered(go: Boolean) {
        asks = false
        if (go) { tips.edit().putInt("trim", 1).apply(); resume() }
    }

    private fun now() = SystemClock.uptimeMillis()
}

@Composable
internal fun rememberVoiceInput(id: String, draft: MutableState<Draft>, offered: Boolean, ready: Boolean, report: (String?) -> Unit,
                                submit: () -> Unit): VoiceInput {
    val context = LocalContext.current
    val view = LocalView.current
    val scope = rememberCoroutineScope()
    val voice = remember(id, draft) { VoiceInput(context, view, scope, draft) }
    voice.offered = offered
    voice.ready = ready
    voice.report = report
    voice.submit = submit
    // Leaving the app, the screen going dark, a call or leaving the chat: it ends, and waits in the draft.
    LifecycleEventEffect(Lifecycle.Event.ON_PAUSE) { voice.keep() }
    LaunchedEffect(inCall) { if (inCall) voice.keep() }
    DisposableEffect(voice) { onDispose { voice.keep() } }
    val recording = voice.mode != VoiceInput.Mode.REST
    DisposableEffect(view, recording) {
        if (recording) view.keepScreenOn = true
        onDispose { if (recording) view.keepScreenOn = false }
    }
    LaunchedEffect(voice, recording, voice.motion.until) {
        while (voice.mode != VoiceInput.Mode.REST || SystemClock.uptimeMillis() < voice.motion.until) withFrameNanos { voice.follow() }
        voice.follow()
    }
    if (voice.asks) AlertDialog(onDismissRequest = { voice.answered(false) },
        title = { Text("Trim to selected range?") },
        text = { Text("Audio outside that range will be discarded, and recording will start immediately.") },
        confirmButton = { TextButton(onClick = { voice.answered(true) }) { Text("Record") } },
        dismissButton = { TextButton(onClick = { voice.answered(false) }) { Text("Cancel") } })
    return voice
}

/** The composer's row, with what is recorded or listened to in its place. */
@Composable
internal fun VoiceRow(voice: VoiceInput, row: @Composable () -> Unit) {
    Box(Modifier.fillMaxWidth()) {
        row()
        VoiceOverlay(voice, Modifier.matchParentSize())
    }
}

/** For what the recording takes the place of. */
internal fun Modifier.underVoice(voice: VoiceInput) = graphicsLayer { alpha = if (voice.preview != null) 0f else 1f - voice.motion.panel() }

/** The round button at the end: a microphone while there is nothing to send, else [send]. */
@Composable
internal fun VoiceOrSend(voice: VoiceInput, empty: Boolean, enabled: Boolean, send: @Composable () -> Unit) {
    val context = LocalContext.current
    val accent = telegramColor("chat_messagePanelSend", 0xFF229AF0.toInt())
    val microphone = voice.offered && empty
    val sending by animateFloatAsState(if (microphone) 0f else 1f, tween(150), label = "Send")
    val activity = LocalActivity.current
    fun asksAgain() = activity?.shouldShowRequestPermissionRationale(Manifest.permission.RECORD_AUDIO) == true
    var refused by remember { mutableStateOf(false) }
    var asked by remember { mutableStateOf(0L to false) }
    val request = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {
        // Android asks twice at most. After that it answers by itself, at once, and only its settings help.
        val (since, again) = asked
        if (it) voice.hint() else refused = !asksAgain() && (again || SystemClock.uptimeMillis() - since < 500)
    }
    fun allowed() = (context.checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED).also {
        if (!it) { asked = SystemClock.uptimeMillis() to asksAgain(); request.launch(Manifest.permission.RECORD_AUDIO) }
    }
    if (refused) AlertDialog(onDismissRequest = { refused = false },
        title = { Text("Microphone is off") },
        text = { Text("To record voice messages, allow the microphone for SZ Chat in the phone’s settings, under Permissions.") },
        confirmButton = { TextButton(onClick = {
            refused = false
            runCatching { context.startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", context.packageName, null))) }
        }) { Text("Open settings") } },
        dismissButton = { TextButton(onClick = { refused = false }) { Text("Not now") } })
    val ask by rememberUpdatedState(::allowed)
    val shown = if (enabled || microphone) 1f else .35f
    // The touch belongs to the place, not to what is drawn there: that shrinks away while recording.
    val hold = if (!microphone) Modifier else Modifier.semantics(mergeDescendants = true) {
        contentDescription = "Record voice message"
        role = Role.Button
        // Someone who can't hold and slide gets the recording that goes on by itself.
        onClick("Record") { if (ask()) voice.begin(locked = true); true }
    }.pointerInput(voice) {
        awaitEachGesture {
            val down = awaitFirstDown()
            down.consume()
            if (!voice.ready || voice.mode != VoiceInput.Mode.REST) return@awaitEachGesture
            val tapped = withTimeoutOrNull(HOLD) {
                while (true) {
                    val change = awaitPointerEvent().changes.firstOrNull { it.id == down.id } ?: break
                    change.consume()
                    if (!change.pressed) break
                }
                true
            }
            if (tapped != null) { voice.hint(); return@awaitEachGesture }
            if (!ask()) return@awaitEachGesture
            voice.begin()
            while (voice.mode == VoiceInput.Mode.HELD) {
                val change = awaitPointerEvent().changes.firstOrNull { it.id == down.id }
                // A touch that the system took away comes as one that somebody used already.
                val broke = change == null || !change.pressed && change.isConsumed
                if (!broke) voice.move(change!!.position.x - down.position.x, change.position.y - down.position.y)
                if (broke || !change!!.pressed) { voice.release(broke); break }
                change.consume()
            }
        }
    }
    Box(Modifier.size(48.dp).then(hold)) {
        Box(Modifier.size(48.dp).graphicsLayer {
            val size = voice.motion.button()
            scaleX = size; scaleY = size; alpha = if (size <= .1f) 0f else 1f
        }.drawBehind { drawCircle(accent, 19.dp.toPx(), alpha = shown) }, Alignment.Center) {
            if (sending > 0f) Box(Modifier.graphicsLayer { alpha = sending; scaleX = .1f + .9f * sending; scaleY = scaleX }) { send() }
            if (sending < 1f) Icon(painterResource(R.drawable.input_mic), null, Modifier.size(24.dp)
                .graphicsLayer { alpha = 1f - sending; scaleX = 1f - .9f * sending; scaleY = scaleX }, tint = Color.White)
        }
    }
}

internal fun Modifier.press(label: String, action: () -> Unit) = composed {
    semantics { contentDescription = label; role = Role.Button }
        .clickable(remember { MutableInteractionSource() }, null, onClick = action)
}

@Composable
private fun VoiceOverlay(voice: VoiceInput, modifier: Modifier) {
    val painter = rememberVoicePainter()
    val mode = voice.mode
    val preview = voice.preview
    Box(modifier.onSizeChanged { voice.motion.width = it.width.toFloat() }) {
        if (preview != null) {
            Box(Modifier.matchParentSize().padding(end = 56.dp).pointerInput(Unit) { awaitEachGesture { awaitFirstDown().consume() } })
            VoicePreview(voice, preview, painter)
        }
        // The circle and the lock are drawn over the chat, as this has no edges.
        Box(Modifier.matchParentSize().drawBehind {
            voice.motion.frame
            if (voice.motion.seen()) drawIntoCanvas { painter.recording(it.nativeCanvas, size.width, size.height, voice) }
        })
        if (mode != VoiceInput.Mode.REST) {
            // Nothing below answers meanwhile.
            Box(Modifier.matchParentSize().pointerInput(Unit) { awaitEachGesture { awaitFirstDown().consume() } })
        }
        if (mode == VoiceInput.Mode.LOCKED) {
            Box(Modifier.align(Alignment.Center).size(100.dp, 48.dp).press("Cancel recording", voice::cancel))
            Box(Modifier.align(Alignment.CenterEnd).offset(x = 13.dp).requiredSize(82.dp).press("Send", voice::send))
            LockSpot("Pause recording", LOCKED_MIDDLE, voice::keep)
        }
    }
}

/** Where the pill above the button is, with room around it for a finger. */
@Composable
internal fun BoxScope.LockSpot(label: String, middle: Float, action: () -> Unit) =
    Box(Modifier.align(Alignment.CenterEnd).offset(x = (-2).dp, y = middle.dp).requiredSize(52.dp).press(label, action))
