package org.telegram.friends

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.graphics.SurfaceTexture
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.media.MediaPlayer
import android.os.Handler
import android.os.Looper
import android.view.Surface
import android.view.TextureView
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import java.io.File

/** Plays one video with Android's own player. Everything is called on the main thread. */
internal class VideoPlayer(private val context: Context, file: File) {
    var playing by mutableStateOf(false)
        private set
    /** Its first picture is there. */
    var visible by mutableStateOf(false)
        private set
    var broken by mutableStateOf(false)
        private set
    var position by mutableLongStateOf(0L)
        private set
    var length by mutableLongStateOf(0L)
        private set
    /** Width by height, once known. */
    var ratio by mutableFloatStateOf(0f)
        private set
    var sound by mutableStateOf(false)
        private set
    var muted by mutableStateOf(false)
        private set
    private var player: MediaPlayer? = MediaPlayer()
    private var ready = false
    private var wanted = true
    private var ended = false
    private var seeking = false
    private var next: Long? = null
    private val audio = context.getSystemService(AudioManager::class.java)
    private val attributes = AudioAttributes.Builder().setContentType(AudioAttributes.CONTENT_TYPE_MOVIE).setUsage(AudioAttributes.USAGE_MEDIA).build()
    private val focus = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT).setAudioAttributes(attributes)
        .setOnAudioFocusChangeListener({ if (it < 0) pause() }, Handler(Looper.getMainLooper())).build()
    // The headphones were pulled out.
    private val unplugged = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) = pause()
    }

    init {
        context.registerReceiver(unplugged, IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY))
        player?.let { made ->
            runCatching {
                made.setAudioAttributes(attributes)
                made.setOnVideoSizeChangedListener { _, width, height -> if (width > 0 && height > 0) ratio = width.toFloat() / height }
                made.setOnInfoListener { _, what, _ -> if (what == MediaPlayer.MEDIA_INFO_VIDEO_RENDERING_START) visible = true; false }
                made.setOnPreparedListener {
                    ready = true
                    length = made.duration.toLong().coerceAtLeast(0)
                    val tracks = runCatching { made.trackInfo.map { it.trackType } }.getOrDefault(emptyList())
                    sound = MediaPlayer.TrackInfo.MEDIA_TRACK_TYPE_AUDIO in tracks
                    if (tracks.isNotEmpty() && MediaPlayer.TrackInfo.MEDIA_TRACK_TYPE_VIDEO !in tracks) fail() else if (wanted) play()
                }
                made.setOnSeekCompleteListener {
                    seeking = false
                    next?.let { next = null; seek(it) }
                }
                made.setOnCompletionListener { ended = true; position = length; rest() }
                made.setOnErrorListener { _, _, _ -> fail(); true }
                // Only a private file that is already open. A name can never be taken for an address.
                file.inputStream().use { made.setDataSource(it.fd) }
                made.prepareAsync()
            }.onFailure { fail() }
        }
    }

    private fun fail() {
        broken = true
        release()
    }

    fun surface(surface: Surface?) { runCatching { player?.setSurface(surface) } }

    fun play() {
        wanted = true
        if (!ready) return
        val made = player ?: return
        VoicePlayer.pause()
        // Another person is speaking: only the picture then.
        if (inCall) muted = true
        quiet()
        if (sound && !muted) audio?.requestAudioFocus(focus)
        if (ended) { ended = false; seek(0) }
        runCatching { made.start(); playing = true }
    }

    private fun rest() {
        playing = false
        wanted = false
        audio?.abandonAudioFocusRequest(focus)
    }

    fun pause() {
        if (playing) runCatching { player?.pause() }
        rest()
    }

    private fun quiet() { runCatching { player?.setVolume(if (muted) 0f else 1f, if (muted) 0f else 1f) } }

    fun mute(on: Boolean) {
        muted = on
        quiet()
        if (playing && sound) if (on) audio?.abandonAudioFocusRequest(focus) else audio?.requestAudioFocus(focus)
    }

    /** One place after the other: while one is looked for, only the last asked for waits. */
    fun seek(ms: Long) {
        position = ms.coerceIn(0, length)
        if (!ready) return
        if (position < length) ended = false
        if (seeking) { next = position; return }
        seeking = true
        runCatching { player?.seekTo(position, MediaPlayer.SEEK_CLOSEST) }.onFailure { seeking = false }
    }

    /** Called again and again while it plays. */
    fun follow() {
        if (playing && !seeking) position = runCatching { player!!.currentPosition.toLong() }.getOrDefault(position).coerceIn(0, length)
    }

    fun release() {
        val made = player ?: return
        rest()
        player = null
        ready = false
        runCatching { context.unregisterReceiver(unplugged) }
        made.release()
    }
}

@Composable
internal fun rememberVideoPlayer(file: File?): VideoPlayer? {
    val context = LocalContext.current.applicationContext
    val player = remember(file) { file?.let { VideoPlayer(context, it) } }
    DisposableEffect(player) { onDispose { player?.release() } }
    LifecycleEventEffect(Lifecycle.Event.ON_STOP) { player?.pause() }
    LaunchedEffect(inCall) { if (inCall) player?.mute(true) }
    LaunchedEffect(player?.playing) { while (player?.playing == true) { player.follow(); kotlinx.coroutines.delay(50) } }
    return player
}

/** The video, in the middle of the screen. [poster]: a small picture of it, until it plays. */
@Composable
internal fun VideoPicture(player: VideoPlayer?, poster: MessagePicture?, elsewhere: (() -> Unit)?) {
    val still = rememberPicture(poster?.path.orEmpty())
    val ratio = player?.ratio?.takeIf { it > 0 } ?: poster?.takeIf { it.width > 0 && it.height > 0 }?.let { it.width.toFloat() / it.height }
    Box(Modifier.fillMaxSize(), Alignment.Center) {
        if (player?.broken == true) Column(Modifier.padding(24.dp), horizontalAlignment = Alignment.CenterHorizontally) {
            Text("This video can’t be played here.", color = Color.White)
            if (elsewhere != null) TextButton(elsewhere) { Text("Open in another app", color = Color.White) }
            return@Box
        }
        Box(if (ratio == null) Modifier.fillMaxSize() else Modifier.aspectRatio(ratio)) {
            if (player != null) AndroidView({ context ->
                TextureView(context).apply {
                    surfaceTextureListener = object : TextureView.SurfaceTextureListener {
                        override fun onSurfaceTextureAvailable(texture: SurfaceTexture, width: Int, height: Int) = player.surface(Surface(texture))
                        override fun onSurfaceTextureDestroyed(texture: SurfaceTexture): Boolean { player.surface(null); return true }
                        override fun onSurfaceTextureSizeChanged(texture: SurfaceTexture, width: Int, height: Int) = Unit
                        override fun onSurfaceTextureUpdated(texture: SurfaceTexture) = Unit
                    }
                }
            }, Modifier.fillMaxSize()) { it.keepScreenOn = player.playing }
            if (player?.visible != true && still != null) Image(still, null, Modifier.fillMaxSize(), contentScale = ContentScale.Fit)
        }
        if (player != null && player.ratio == 0f && still == null) CircularProgressIndicator(color = Color.White)
    }
}

/** Play and pause, in the middle over the video. */
@Composable
internal fun PlayButton(player: VideoPlayer, modifier: Modifier = Modifier) = Box(modifier.size(68.dp).clip(CircleShape).background(Color.Black.copy(alpha = .5f))
    .clickable { if (player.playing) player.pause() else player.play() }
    .semantics { contentDescription = if (player.playing) "Pause" else "Play" }, Alignment.Center) {
    Icon(painterResource(if (player.playing) R.drawable.ic_pause else R.drawable.ic_play), null, Modifier.size(38.dp), tint = Color.White)
}

/** Where it is, to go to any other place, and the sound. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun VideoBar(player: VideoPlayer) {
    var drag by remember(player) { mutableStateOf<Float?>(null) }
    var again by remember(player) { mutableStateOf(false) }
    Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp), verticalAlignment = Alignment.CenterVertically) {
        Text(voiceTime(player.position), color = Color.White, fontSize = 14.sp)
        Slider(drag ?: (player.position.toFloat() / player.length.coerceAtLeast(1)).coerceIn(0f, 1f), {
            if (drag == null) { again = player.playing; player.pause() }
            drag = it
            player.seek((it * player.length).toLong())
        }, Modifier.weight(1f).padding(horizontal = 10.dp).semantics {
            contentDescription = "Position"
            stateDescription = voiceTime(player.position) + " of " + voiceTime(player.length)
        }, onValueChangeFinished = {
            drag = null
            if (again) player.play()
        }, thumb = { Box(Modifier.size(16.dp).background(Color.White, CircleShape)) }, track = {
            SliderDefaults.Track(it, Modifier.height(4.dp), drawStopIndicator = null, thumbTrackGapSize = 0.dp,
                colors = SliderDefaults.colors(activeTrackColor = Color.White, inactiveTrackColor = Color.White.copy(alpha = .35f)))
        })
        Text(voiceTime(player.length), color = Color.White, fontSize = 14.sp)
        if (player.sound) IconButton({ player.mute(!player.muted) }, Modifier.size(48.dp)) {
            Icon(painterResource(if (player.muted) R.drawable.media_unmute else R.drawable.media_mute),
                if (player.muted) "Sound on" else "Sound off", Modifier.size(24.dp), tint = Color.White)
        }
    }
}
