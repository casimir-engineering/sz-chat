package org.telegram.friends

import android.content.Context
import android.graphics.Paint
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.media.MediaPlayer
import android.os.Handler
import android.os.Looper
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.drawIntoCanvas
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import org.json.JSONObject
import org.telegram.ui.Components.CubicBezierInterpolator
import java.io.File
import java.util.Locale

internal fun voiceTime(ms: Long) = String.format(Locale.ROOT, "%d:%02d", ms / 60000, ms / 1000 % 60)

/** The colours of Telegram's day and night themes, by their own names. */
@Composable
internal fun telegramColor(name: String, day: Int, night: Int = day): Color {
    val dark = LocalAppearance.current.dark
    val context = LocalContext.current.applicationContext
    return Color(remember(dark) { themes.getOrPut(dark) { readTheme(context, dark) } }[name] ?: if (dark) night else day)
}

private val themes = mutableMapOf<Boolean, Map<String, Int>>()
private fun readTheme(context: Context, dark: Boolean) = context.assets.open(if (dark) "night.attheme" else "day.attheme").bufferedReader().useLines { lines ->
    // A few names in the night theme begin with "key_".
    lines.mapNotNull { line -> line.substringAfter('=').trim().toIntOrNull()?.let { line.substringBefore('=').removePrefix("key_") to it } }.toMap()
}

/** Plays one voice message at a time, also while its bubble is scrolled away. */
internal object VoicePlayer {
    var file by mutableStateOf<File?>(null)
        private set
    var playing by mutableStateOf(false)
        private set
    var position by mutableLongStateOf(0L)
        private set
    var speed by mutableFloatStateOf(1f)
        private set
    /** The one that a tap asked for before its sound was here. It plays when that comes, unless something else came in between. */
    var wanted by mutableStateOf<String?>(null)
    private var begin = 0L
    private var end = Long.MAX_VALUE
    private var player: MediaPlayer? = null
    private var ready = false
    private var audio: AudioManager? = null
    private val attributes = AudioAttributes.Builder().setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
        .setUsage(AudioAttributes.USAGE_MEDIA).build()
    private val focus = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT).setAudioAttributes(attributes)
        .setOnAudioFocusChangeListener({ if (it < 0) pause() }, Handler(Looper.getMainLooper())).build()

    /** Plays or pauses. [from] and [to] are where it begins and ends, in milliseconds. */
    fun toggle(context: Context, next: File, from: Long = 0, to: Long = Long.MAX_VALUE, failed: () -> Unit = {}) {
        wanted = null
        if (playing && next == file) return halt()
        if (inCall) return
        val again = next == file && player != null
        if (!again) release()
        begin = from
        end = to
        audio = context.getSystemService(AudioManager::class.java)
        audio?.requestAudioFocus(focus)
        playing = true
        if (again) {
            if (position < from || position >= to - 50) seek(from)
            if (ready) start()
            return
        }
        file = next
        position = from
        ready = false
        val made = MediaPlayer()
        player = made
        runCatching {
            made.setAudioAttributes(attributes)
            made.setOnPreparedListener { if (player === made) { ready = true; made.seekTo(position, MediaPlayer.SEEK_CLOSEST); if (playing) start() } }
            made.setOnCompletionListener { if (player === made) ended() }
            made.setOnErrorListener { _, _, _ -> if (player === made) { release(); failed() }; true }
            // Only a private file that is already open. A name can never be taken for an address.
            next.inputStream().use { made.setDataSource(it.fd) }
            made.prepareAsync()
        }.onFailure { release(); failed() }
    }

    private fun start() = player?.run { start(); playbackParams = playbackParams.setSpeed(speed) }

    private fun ended() {
        halt()
        release()
    }

    fun pause() {
        wanted = null
        halt()
    }

    private fun halt() {
        if (!playing) return
        playing = false
        if (ready) runCatching { player?.pause() }
        audio?.abandonAudioFocusRequest(focus)
    }

    fun seek(ms: Long) {
        position = ms
        if (ready) runCatching { player?.seekTo(ms, MediaPlayer.SEEK_CLOSEST) }
    }

    fun nextSpeed() {
        speed = when (speed) { 1f -> 1.5f; 1.5f -> 2f; else -> 1f }
        if (playing && ready) start()
    }

    /** Forgets it. */
    fun stop() {
        wanted = null
        release()
    }

    private fun release() {
        halt()
        player?.release()
        player = null
        ready = false
        file = null
        position = 0
    }

    /** Called for every frame where it is seen. */
    fun follow() {
        if (!playing || !ready) return
        position = runCatching { player!!.currentPosition.toLong() }.getOrDefault(position)
        if (position >= end) { halt(); seek(begin) }
    }
}

/** For a screen with voice messages: they stop with it, and for a call. One of [items] that a tap asked for plays as soon as it is here. */
@Composable
internal fun VoiceStops(id: String, items: () -> List<JSONObject> = { emptyList() }) {
    val context = LocalContext.current
    val wanted = VoicePlayer.wanted
    val item = if (wanted == null) null else items().firstOrNull { it.string("transfer_id") == wanted }
    val arrived = remember(item) { item?.takeIf { it.string("state") != "receiving" }?.let(::voiceFile) }
    LaunchedEffect(wanted, arrived) { if (arrived != null && VoicePlayer.wanted == wanted) VoicePlayer.toggle(context, arrived) }
    LifecycleEventEffect(Lifecycle.Event.ON_PAUSE) { VoicePlayer.pause() }
    LaunchedEffect(inCall) { if (inCall) VoicePlayer.pause() }
    DisposableEffect(id) { onDispose { VoicePlayer.stop() } }
}

/** Whether a file in a chat is a voice message. A private chat only knows by its name. */
internal fun isVoice(item: JSONObject) = item.string("kind") == "transfer" &&
    (item.string("media") == "voice" || item.string("media").isEmpty() && isVoiceFile(item.optJSONObject("file")?.string("name").orEmpty()))

/** The recording itself, once it is on this phone. */
internal fun voiceFile(item: JSONObject): File? {
    val path = item.optJSONObject("file")?.string("path").orEmpty()
    if (path.isBlank() || item.optJSONObject("progress") != null && item.string("direction") != "out") return null
    return runCatching { privateFile(path) }.getOrNull()
}

/** Telegram's voice bubble: play, the waveform to listen from any place, and its length. [plays]: one tap gets it and plays it. */
@Composable
internal fun VoiceContent(item: JSONObject, outgoing: Boolean, plays: Boolean, fetch: (() -> Unit)?) {
    val context = LocalContext.current
    val path = item.optJSONObject("file")?.string("path").orEmpty()
    val state = item.string("state")
    val file = remember(path, state) { voiceFile(item) }
    var shape by remember(file) { mutableStateOf(file?.let { VoiceShapes.known(it) }) }
    var broken by remember(file) { mutableStateOf(false) }
    LaunchedEffect(file) { if (file != null && shape == null) shape = VoiceShapes.of(file).also { broken = it == null } }
    val current = file != null && VoicePlayer.file == file
    val playing = current && VoicePlayer.playing
    LaunchedEffect(playing) { while (playing) withFrameNanos { VoicePlayer.follow() } }
    val length = shape?.length ?: item.optLong("duration_ms")
    val side = if (outgoing) "out" else "in"
    val circle = telegramColor("chat_${side}Loader", if (outgoing) -1 else 0xFF48A8E6.toInt())
    val bars = telegramColor("chat_${side}VoiceSeekbar", if (outgoing) 0x99FFFFFF.toInt() else 0xFFBAC0C8.toInt())
    val played = telegramColor("chat_${side}VoiceSeekbarFill", if (outgoing) -1 else 0xFF379BDF.toInt())
    val timeColor = telegramColor("chat_${side}AudioDurationText", if (outgoing) 0xFFC7E6FF.toInt() else 0xFF8C8E91.toInt())
    val onCircle = if (circle.luminance() > .8f) androidx.compose.material3.MaterialTheme.colorScheme.primaryContainer else Color.White
    // Dragged on the waveform, 0..1.
    var drag by remember { mutableStateOf<Float?>(null) }
    val appear = remember(file) { Animatable(if (shape == null) 0f else 1f) }
    LaunchedEffect(shape) { if (shape != null) appear.animateTo(1f, tween(600, easing = { CubicBezierInterpolator.EASE_OUT_QUINT.getInterpolation(it) })) }
    Row(Modifier.padding(vertical = 3.dp), verticalAlignment = Alignment.CenterVertically) {
        val action = if (file != null) ({ VoicePlayer.toggle(context, file) { broken = true } }) else if (fetch == null || !plays) fetch else ({ VoicePlayer.wanted = item.string("transfer_id"); fetch() })
        Box(Modifier.size(44.dp).clip(CircleShape).background(circle).clickable(enabled = action != null && !broken) { action?.invoke() }
            .semantics { contentDescription = (if (file == null) if (action == null) "Voice message" else if (plays) "Play" else "Download voice message" else if (playing) "Pause" else "Play") },
            contentAlignment = Alignment.Center) {
            val progress = item.optJSONObject("progress")
            val known = progress?.optBoolean("determinate") == true && progress.optDouble("fraction", 0.0) > 0
            if (file == null && action == null && state != "failed" && !known) CircularProgressIndicator(Modifier.size(38.dp), color = onCircle, strokeWidth = 2.dp)
            else if (file != null || action != null || state == "failed") Icon(painterResource(if (file == null && !plays && action != null) R.drawable.msg_download else if (playing) R.drawable.ic_pause else R.drawable.ic_play), null, Modifier.size(26.dp), tint = onCircle)
            // While it is on its way, the ring says how far.
            if (known) CircularProgressIndicator({ progress!!.optDouble("fraction", 0.0).toFloat().coerceIn(0f, 1f) },
                Modifier.size(38.dp), color = onCircle, strokeWidth = 2.dp, trackColor = Color.Transparent)
        }
        Column(Modifier.padding(start = 10.dp)) {
            if (broken) Text("This voice message can’t be played.", Modifier.widthIn(max = 172.dp), fontSize = 13.sp)
            else Box(Modifier.size(172.dp, 28.dp).cover().then(if (!current) Modifier else Modifier.pointerInput(file, length) {
                detectHorizontalDragGestures(
                    onDragStart = { drag = (it.x / size.width).coerceIn(0f, 1f) },
                    onDragCancel = { drag = null },
                    onDragEnd = { drag?.let { VoicePlayer.seek((it * length).toLong()) }; drag = null },
                ) { change, _ -> change.consume(); drag = (change.position.x / size.width).coerceIn(0f, 1f) }
            }).drawBehind {
                val paint = Paint(Paint.ANTI_ALIAS_FLAG)
                val count = (size.width / 3.dp.toPx()).toInt()
                val levels = shape?.levels(count)
                val at = drag ?: if (current && length > 0) VoicePlayer.position / length.toFloat() else 0f
                drawIntoCanvas { canvas ->
                    for (bar in 0 until count) {
                        val grown = (appear.value * count - bar).coerceIn(0f, 1f)
                        val half = (7.dp.toPx() * (levels?.get(bar) ?: 0f) / 31f * grown) + 1.dp.toPx()
                        val left = bar * 3.dp.toPx()
                        paint.color = (if (bar < at * count) played else bars).toArgb()
                        canvas.nativeCanvas.drawRoundRect(left, size.height / 2 - half, left + 2.dp.toPx(), size.height / 2 + half, 1.dp.toPx(), 1.dp.toPx(), paint)
                    }
                }
            })
            Row(Modifier.width(172.dp).height(18.dp), verticalAlignment = Alignment.CenterVertically) {
                if (length > 0) Text(voiceTime(if (current) drag?.let { (it * length).toLong() } ?: VoicePlayer.position else length).asLabel(),
                    Modifier.weight(1f), fontSize = 12.sp, color = timeColor)
                if (current) Box(Modifier.clip(CircleShape).background(timeColor.copy(alpha = .2f)).clickable(onClickLabel = "Change speed") { VoicePlayer.nextSpeed() }
                    .padding(horizontal = 9.dp)) {
                    Text((if (VoicePlayer.speed == 1.5f) "1.5×" else "${VoicePlayer.speed.toInt()}×").asLabel(), fontSize = 12.sp, lineHeight = 18.sp,
                        fontWeight = FontWeight.SemiBold, color = timeColor)
                }
            }
        }
    }
}

private fun Color.luminance() = .2126f * red + .7152f * green + .0722f * blue

@Composable
fun PrivateAudio(file: File) {
    val context = LocalContext.current
    var shape by remember(file) { mutableStateOf(VoiceShapes.known(file)) }
    var failed by remember(file) { mutableStateOf(false) }
    LaunchedEffect(file) { shape = VoiceShapes.of(file); if (shape == null) failed = true }
    val current = VoicePlayer.file == file
    val playing = current && VoicePlayer.playing
    LaunchedEffect(playing) { while (playing) withFrameNanos { VoicePlayer.follow() } }
    VoiceStops(file.path)
    val length = shape?.length ?: 0
    if (failed) Text("Unable to play this recording.")
    else Row(verticalAlignment = Alignment.CenterVertically) {
        TelegramButton(if (playing) R.drawable.ic_pause else R.drawable.ic_play, if (playing) "Pause" else "Play", MaterialTheme.colorScheme.primary, shape != null) {
            VoicePlayer.toggle(context, file) { failed = true }
        }
        Column(Modifier.weight(1f).padding(4.dp)) {
            val at = if (current) VoicePlayer.position else 0
            androidx.compose.material3.LinearProgressIndicator(progress = { (at.toFloat() / length.coerceAtLeast(1)).coerceIn(0f, 1f) })
            Text((voiceTime(at) + " / " + voiceTime(length)).asLabel())
        }
    }
}
