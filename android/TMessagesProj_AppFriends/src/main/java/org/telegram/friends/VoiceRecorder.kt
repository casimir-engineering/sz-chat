package org.telegram.friends

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.media.AudioAttributes
import android.media.MediaPlayer
import android.media.MediaRecorder
import android.os.Build
import android.os.SystemClock
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.window.SecureFlagPolicy
import androidx.lifecycle.compose.LifecycleEventEffect
import androidx.lifecycle.Lifecycle
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.delay
import java.io.File
import java.util.Locale

private fun timeLabel(ms: Long) = String.format(Locale.ROOT, "%d:%02d", ms / 60000, ms / 1000 % 60)

internal class VoiceCapture private constructor(private val recorder: MediaRecorder, val file: File) {
    private var released = false
    val start = SystemClock.elapsedRealtime()
    fun finish(keep: Boolean): File? {
        if (released) return null
        released = true
        val stopped = runCatching { recorder.stop() }.isSuccess
        recorder.release()
        if (keep && stopped && file.length() > 0) return file
        file.delete()
        file.parentFile?.delete()
        return null
    }
    companion object {
        @Suppress("DEPRECATION")
        fun begin(context: Context, dir: File): VoiceCapture {
            val file = File(dir, "Voice-${System.currentTimeMillis()}.m4a")
            val recorder = if (Build.VERSION.SDK_INT >= 31) MediaRecorder(context) else MediaRecorder()
            try {
                recorder.setAudioSource(MediaRecorder.AudioSource.MIC)
                recorder.setOutputFormat(MediaRecorder.OutputFormat.MPEG_4)
                recorder.setAudioEncoder(MediaRecorder.AudioEncoder.AAC)
                recorder.setAudioChannels(1)
                recorder.setAudioSamplingRate(44100)
                recorder.setAudioEncodingBitRate(64000)
                recorder.setOutputFile(file)
                recorder.prepare()
                recorder.start()
                return VoiceCapture(recorder, file)
            } catch (failure: Exception) {
                recorder.release()
                file.delete()
                dir.delete()
                throw failure
            }
        }
    }
}

@Composable
fun VoiceRecorder(enabled: Boolean, attach: (File) -> Unit, report: (String?) -> Unit) {
    val context = LocalContext.current
    var recording by remember { mutableStateOf<VoiceCapture?>(null) }
    var clip by remember { mutableStateOf<File?>(null) }
    var elapsed by remember { mutableLongStateOf(0L) }
    fun stop(keep: Boolean) {
        val current = recording ?: return
        recording = null
        clip = current.finish(keep)
        if (keep && clip == null) report("Recording was too short or interrupted.")
    }
    fun discard() {
        stop(false)
        clip?.let { it.delete(); it.parentFile?.delete() }
        clip = null
    }
    fun start() {
        if (inCall || !enabled || recording != null || clip != null) return
        report(null)
        elapsed = 0
        runCatching { VoiceCapture.begin(context, FriendsHost.newOutgoingFolder()) }
            .onSuccess { recording = it }.onFailure { report("Couldn’t start the microphone.") }
    }
    val request = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {
        if (it) start() else report("Microphone permission is needed for voice messages.")
    }
    // Leaving the app, a call or a closed chat ends the recording but never loses it.
    LifecycleEventEffect(Lifecycle.Event.ON_PAUSE) { stop(true) }
    val keep by rememberUpdatedState(attach)
    DisposableEffect(Unit) {
        onDispose {
            stop(true)
            clip?.let { clip = null; keep(it) }
        }
    }
    val view = LocalView.current
    DisposableEffect(view, recording != null) {
        view.keepScreenOn = recording != null
        onDispose { view.keepScreenOn = false }
    }
    TelegramButton(R.drawable.input_mic, "Record voice message", enabled = enabled) {
        if (context.checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED) start()
        else request.launch(Manifest.permission.RECORD_AUDIO)
    }
    LaunchedEffect(inCall) { if (inCall) stop(true) }
    val current = recording
    LaunchedEffect(current) {
        if (current != null) while (recording === current) {
            elapsed = SystemClock.elapsedRealtime() - current.start
            if (elapsed >= 600000L) stop(true) else delay(200)
        }
    }
    if (current != null || clip != null) AlertDialog(
        properties = DialogProperties(securePolicy = SecureFlagPolicy.SecureOn),
        onDismissRequest = { discard() },
        title = { Text(if (current != null) "Recording voice message" else "Voice message") },
        text = {
            if (current != null) {
                Column {
                    Text(timeLabel(elapsed).asLabel(), style = MaterialTheme.typography.headlineMedium)
                    Text("Stop to listen before sending.")
                }
            } else clip?.let { PrivateAudio(it) }
        },
        confirmButton = {
            if (current != null) TextButton(onClick = { stop(true) }, enabled = elapsed >= 500) { Text("Stop") }
            else TextButton(onClick = { clip?.let { clip = null; attach(it) } }) { Text("Attach") }
        },
        dismissButton = { TextButton(onClick = { discard() }) { Text("Discard") } }
    )
}

@Composable
fun PrivateAudio(file: File) {
    val player = remember(file) { MediaPlayer() }
    var ready by remember(file) { mutableStateOf(false) }
    var playing by remember(file) { mutableStateOf(false) }
    var failed by remember(file) { mutableStateOf(false) }
    var position by remember(file) { mutableLongStateOf(0L) }
    var duration by remember(file) { mutableLongStateOf(0L) }
    DisposableEffect(player) {
        runCatching {
            player.setAudioAttributes(AudioAttributes.Builder().setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
                .setUsage(AudioAttributes.USAGE_MEDIA).build())
            player.setOnPreparedListener { duration = it.duration.toLong(); ready = true }
            player.setOnCompletionListener { playing = false; position = 0; it.seekTo(0) }
            player.setOnErrorListener { _, _, _ -> failed = true; ready = false; playing = false; true }
            // Only a validated, private descriptor. A filename can never be interpreted as a network URL.
            file.inputStream().use { player.setDataSource(it.fd) }
            player.prepareAsync()
        }.onFailure { failed = true }
        onDispose { player.release() }
    }
    LifecycleEventEffect(Lifecycle.Event.ON_PAUSE) {
        if (playing) { player.pause(); playing = false }
    }
    LaunchedEffect(inCall) { if (inCall && playing) { player.pause(); playing = false } }
    LaunchedEffect(playing, player) {
        while (playing) { position = player.currentPosition.toLong(); delay(200) }
    }
    if (failed) Text("Unable to play this recording.")
    else Row(verticalAlignment = Alignment.CenterVertically) {
        TelegramButton(if (playing) R.drawable.ic_pause else R.drawable.ic_play,
            if (playing) "Pause" else "Play", enabled = ready) {
            if (playing) player.pause() else player.start()
            playing = !playing
        }
        Column(Modifier.weight(1f).padding(4.dp)) {
            LinearProgressIndicator(progress = { (position.toFloat() / duration.coerceAtLeast(1L)).coerceIn(0f, 1f) })
            Text((timeLabel(position) + " / " + timeLabel(duration)).asLabel())
        }
    }
}
