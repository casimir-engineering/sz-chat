package org.telegram.friends

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.media.*
import android.media.audiofx.AcousticEchoCanceler
import android.media.audiofx.NoiseSuppressor
import android.os.Build
import android.util.Log
import kotlinx.coroutines.*
import kotlinx.coroutines.channels.BufferOverflow
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import java.util.concurrent.atomic.AtomicBoolean

// One writer per direction. Read the totals only after both jobs have joined.
// A successful AudioTrack write says nothing about volume or audibility.
internal class CallAudioCounts {
    private var captured = 0L
    private var played = 0L
    private var nonSilent = 0L

    fun capturedFrame() { captured++ }

    fun playbackFrame(bytes: ByteArray, written: Int) {
        if (bytes.size != FRAME_BYTES || written != FRAME_BYTES) return
        played++
        if (bytes.any { it != 0.toByte() }) nonSilent++
    }

    fun summary() = "audio captured=$captured played=$played nonSilent=$nonSilent"
}

// One short-lived audio session per accepted call. Nothing is written to disk,
// shared with another app or passed through Android's telephony stack.
internal class CallAudio(private val context: Context) {
    // Calls may be redialled before the previous IO job has restored its
    // route. A late clearCommunicationDevice() must not reset the next call.
    private companion object { val audioSession = Mutex() }

    private val manager = requireNotNull(context.getSystemService(AudioManager::class.java))
    private val attrs = AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_VOICE_COMMUNICATION)
        .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
        .setAllowedCapturePolicy(AudioAttributes.ALLOW_CAPTURE_BY_NONE).build()
    private val stopped = AtomicBoolean(false)
    private val counts = CallAudioCounts()
    private val captured = Channel<ByteArray>(1, BufferOverflow.DROP_OLDEST)
    private val incoming = Channel<ByteArray>(3, BufferOverflow.DROP_OLDEST)
    @Volatile var muted = false
        private set
    @Volatile private var muteVersion = 0
    @Volatile private var opened = false

    fun mute(value: Boolean) {
        muted = value
        muteVersion++
        captured.tryReceive()
    }

    fun stop() {
        stopped.set(true)
        mute(true)
        captured.cancel()
        incoming.cancel()
    }

    suspend fun microphone(): ByteArray? = withTimeoutOrNull(FRAME_MS) { captured.receiveCatching().getOrNull() }
    fun dropPending() { while (incoming.tryReceive().isSuccess) Unit }

    fun enqueue(bytes: ByteArray) {
        if (!stopped.get() && bytes.size == FRAME_BYTES) incoming.trySend(bytes)
    }

    @Suppress("DEPRECATION")
    fun route(speaker: Boolean): Boolean {
        if (!opened || stopped.get()) return false
        return runCatching {
            if (Build.VERSION.SDK_INT >= 31) {
                if (!speaker) {
                    manager.clearCommunicationDevice()
                    true
                } else {
                    val output = manager.availableCommunicationDevices.firstOrNull {
                        it.type == AudioDeviceInfo.TYPE_BUILTIN_SPEAKER
                    } ?: return false
                    manager.setCommunicationDevice(output)
                }
            } else {
                manager.isSpeakerphoneOn = speaker
                manager.isSpeakerphoneOn == speaker
            }
        }.getOrDefault(false)
    }

    suspend fun run(onInterrupted: () -> Unit, micLost: suspend () -> Unit) {
        try {
            withContext(Dispatchers.IO) {
                audioSession.withLock {
                    if (!stopped.get()) session(onInterrupted, micLost)
                }
            }
        } finally {
            Log.i("SZChat.Calls", counts.summary())
        }
    }

    @Suppress("DEPRECATION")
    private suspend fun session(onInterrupted: () -> Unit, micLost: suspend () -> Unit) {
        val focus = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT)
            .setAudioAttributes(attrs)
            .setOnAudioFocusChangeListener { state ->
                if (state < 0 && !stopped.get()) { stop(); onInterrupted() }
            }.build()
        val previous = manager.mode
        val speaker = Build.VERSION.SDK_INT < 31 && manager.isSpeakerphoneOn
        check(manager.requestAudioFocus(focus) == AudioManager.AUDIOFOCUS_REQUEST_GRANTED)
        try {
            manager.mode = AudioManager.MODE_IN_COMMUNICATION
            opened = true
            if (Build.VERSION.SDK_INT < 31) manager.isSpeakerphoneOn = false
            coroutineScope {
                launch { play() }
                capture(micLost)
            }
        } finally {
            opened = false
            stop()
            runCatching {
                if (Build.VERSION.SDK_INT >= 31) manager.clearCommunicationDevice()
                else manager.isSpeakerphoneOn = speaker
            }
            runCatching { manager.mode = previous }
            manager.abandonAudioFocusRequest(focus)
        }
    }

    private fun format(mask: Int) = AudioFormat.Builder().setEncoding(AudioFormat.ENCODING_PCM_16BIT)
        .setChannelMask(mask).setSampleRate(SAMPLE_HZ).build()

    private suspend fun capture(micLost: suspend () -> Unit) {
        while (currentCoroutineContext().isActive && !stopped.get()) {
            if (muted) {
                delay(20)
                continue
            }
            // Some Android builds advertise voice processing but reject
            // that source at open/start. Fall back to the standard input,
            // retaining the same PCM format and privacy restrictions.
            for (source in listOf(MediaRecorder.AudioSource.VOICE_COMMUNICATION, MediaRecorder.AudioSource.MIC)) {
                if (stopped.get() || muted) break
                try {
                    record(source)
                    return
                } catch (cancel: CancellationException) {
                    throw cancel
                } catch (_: SecurityException) {
                    break
                } catch (_: Exception) {
                    currentCoroutineContext().ensureActive()
                }
            }
            // Keep the receive path available. Unmute is an explicit retry,
            // so an unavailable device cannot trigger an endless open loop.
            if (!stopped.get() && !muted) micLost()
        }
    }

    private suspend fun record(source: Int) {
        check(context.checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED)
        val mask = AudioFormat.CHANNEL_IN_MONO
        val minimum = AudioRecord.getMinBufferSize(SAMPLE_HZ, mask, AudioFormat.ENCODING_PCM_16BIT)
        check(minimum > 0)
        val recorder = AudioRecord.Builder().setAudioSource(source)
            .setAudioFormat(format(mask)).setBufferSizeInBytes(maxOf(minimum, FRAME_BYTES * 2))
            .apply { if (Build.VERSION.SDK_INT >= 30) setPrivacySensitive(true) }.build()
        var echo: AcousticEchoCanceler? = null
        var noise: NoiseSuppressor? = null
        try {
            check(recorder.state == AudioRecord.STATE_INITIALIZED)
            echo = runCatching { AcousticEchoCanceler.create(recorder.audioSessionId) }.getOrNull()
            noise = runCatching { NoiseSuppressor.create(recorder.audioSessionId) }.getOrNull()
            runCatching { echo?.enabled = true; noise?.enabled = true }
            var version = -1
            var bytes = ByteArray(FRAME_BYTES)
            var offset = 0
            while (currentCoroutineContext().isActive && !stopped.get()) {
                if (version != muteVersion) {
                    if (recorder.recordingState == AudioRecord.RECORDSTATE_RECORDING) recorder.stop()
                    version = muteVersion
                    offset = 0
                }
                if (muted) { delay(10); continue }
                if (recorder.recordingState != AudioRecord.RECORDSTATE_RECORDING) {
                    recorder.startRecording()
                    check(recorder.recordingState == AudioRecord.RECORDSTATE_RECORDING)
                }
                val count = recorder.read(bytes, offset, FRAME_BYTES - offset, AudioRecord.READ_NON_BLOCKING)
                check(count >= 0)
                if (count == 0) { delay(3); continue }
                offset += count
                if (offset == FRAME_BYTES) {
                    if (!muted && version == muteVersion && captured.trySend(bytes).isSuccess) counts.capturedFrame()
                    bytes = ByteArray(FRAME_BYTES)
                    offset = 0
                }
            }
        } finally {
            runCatching { recorder.stop() }
            echo?.release()
            noise?.release()
            recorder.release()
        }
    }

    private suspend fun play() {
        val mask = AudioFormat.CHANNEL_OUT_MONO
        val minimum = AudioTrack.getMinBufferSize(SAMPLE_HZ, mask, AudioFormat.ENCODING_PCM_16BIT)
        check(minimum > 0)
        fun open(lowLatency: Boolean): AudioTrack {
            val track = AudioTrack.Builder().setAudioAttributes(attrs).setAudioFormat(format(mask))
                .apply { if (lowLatency) setPerformanceMode(AudioTrack.PERFORMANCE_MODE_LOW_LATENCY) }
                .setTransferMode(AudioTrack.MODE_STREAM)
                .setBufferSizeInBytes(maxOf(minimum, FRAME_BYTES * if (lowLatency) 2 else 4)).build()
            if (track.state != AudioTrack.STATE_INITIALIZED) {
                track.release()
                error("Audio output unavailable")
            }
            return track
        }
        val track = try { open(true) } catch (_: RuntimeException) { open(false) }
        try {
            check(track.state == AudioTrack.STATE_INITIALIZED)
            track.play()
            for (bytes in incoming) {
                var offset = 0
                while (offset < bytes.size && !stopped.get() && currentCoroutineContext().isActive) {
                    val n = track.write(bytes, offset, bytes.size - offset, AudioTrack.WRITE_NON_BLOCKING)
                    check(n >= 0)
                    if (n == 0) delay(2) else offset += n
                }
                counts.playbackFrame(bytes, offset)
            }
        } finally {
            runCatching { track.pause(); track.flush() }
            track.release()
        }
    }
}
