package org.telegram.friends

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.media.*
import android.media.audiofx.AcousticEchoCanceler
import android.media.audiofx.NoiseSuppressor
import android.os.Build
import android.os.PowerManager
import android.os.SystemClock
import android.util.Log
import kotlinx.coroutines.*
import kotlinx.coroutines.channels.BufferOverflow
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.selects.select
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicLong

// Read the totals after the audio jobs have joined.
// A successful AudioTrack write says nothing about volume or audibility.
internal class CallAudioCounts {
    private var captured = 0L
    private var submitted = 0L
    private var received = 0L
    private var played = 0L
    private var nonSilent = 0L
    private var underruns = 0
    private val captureDiscarded = AtomicLong()
    private val playbackDiscarded = AtomicLong()

    fun capturedFrame() { captured++ }
    fun submittedFrame() { submitted++ }
    fun receivedFrame() { received++ }
    fun captureDiscarded() { captureDiscarded.incrementAndGet() }
    fun playbackDiscarded() { playbackDiscarded.incrementAndGet() }
    fun trackUnderruns(count: Int) { underruns = count }

    fun playbackFrame(bytes: ByteArray, written: Int) {
        if (bytes.size != FRAME_BYTES || written != FRAME_BYTES) return
        played++
        if (bytes.any { it != 0.toByte() }) nonSilent++
    }

    fun summary() = "audio captured=$captured played=$played nonSilent=$nonSilent submitted=$submitted " +
        "received=$received captureDiscarded=${captureDiscarded.get()} playbackDiscarded=${playbackDiscarded.get()} " +
        "underruns=$underruns"
}

internal class CallAudioFocusUnavailable : RuntimeException()

// One short-lived audio session per accepted call. Nothing is written to disk,
// shared with another app or passed through Android's telephony stack.
internal class CallAudio(private val context: Context, private val videoShown: () -> Boolean = { false }) {
    // Calls may be redialled before the previous IO job has restored its
    // route. A late clearCommunicationDevice() must not reset the next call.
    private companion object {
        val audioSession = Mutex()
        const val CAPTURE_FRAMES = 4
        const val CAPTURE_STALL_MS = 2_500L
        const val PARTIAL_PLAYBACK_STALL_MS = 2_500L
    }

    data class Capture(val bytes: ByteArray, val version: Int, val at: Long)
    private data class Playback(val bytes: ByteArray, val at: Long)

    private val manager = requireNotNull(context.getSystemService(AudioManager::class.java))
    private val attrs = AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_VOICE_COMMUNICATION)
        .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
        .setAllowedCapturePolicy(AudioAttributes.ALLOW_CAPTURE_BY_NONE).build()
    private val stopped = AtomicBoolean(false)
    private val counts = if (BuildConfig.DEBUG) CallAudioCounts() else null
    // Limit delay while retaining recent speech during a slow helper poll or
    // while consecutive 60 ms transport packets arrive in a burst.
    private val captured = Channel<Capture>(CAPTURE_FRAMES, BufferOverflow.DROP_OLDEST) { counts?.captureDiscarded() }
    private val incoming = Channel<Playback>(PLAYBACK_FRAMES, BufferOverflow.DROP_OLDEST) { counts?.playbackDiscarded() }
    private val resetPlayback = Channel<Unit>(Channel.CONFLATED)
    @Volatile var muted = false
        private set
    // Another app needs the sound for a moment, such as a phone call.
    @Volatile private var held = false
    private val silent get() = muted || held
    @Volatile private var muteVersion = 0
    @Volatile private var opened = false
    // The connection is gone, and nothing has come from the other side since.
    @Volatile private var waiting = false
    private val tone = MutableStateFlow(false)

    fun waiting(value: Boolean) {
        waiting = value
        updateTone()
    }

    private fun updateTone() { tone.value = waiting && !held && !stopped.get() }

    fun mute(value: Boolean) {
        muted = value
        muteVersion++
        while (captured.tryReceive().isSuccess) counts?.captureDiscarded()
    }

    private fun hold(value: Boolean) {
        if (held == value || stopped.get()) return
        held = value
        muteVersion++
        while (captured.tryReceive().isSuccess) counts?.captureDiscarded()
        if (value) dropPending()
        updateTone()
    }

    fun stop() {
        stopped.set(true)
        updateTone()
        mute(true)
        captured.cancel()
        incoming.cancel()
        resetPlayback.cancel()
    }

    suspend fun microphone(): Capture? = withTimeoutOrNull(FRAME_MS) { captured.receiveCatching().getOrNull() }
    fun microphoneBytes(frame: Capture?): ByteArray? {
        if (frame == null) return null
        if (silent || frame.version != muteVersion || SystemClock.elapsedRealtime() - frame.at > CAPTURE_FRAMES * FRAME_MS) {
            counts?.captureDiscarded()
            return null
        }
        return frame.bytes
    }
    @OptIn(ExperimentalCoroutinesApi::class)
    fun microphoneQueued() = !silent && !captured.isEmpty
    fun submittedFrame() { counts?.submittedFrame() }
    fun dropPending() {
        discardPlayback()
        resetPlayback.trySend(Unit)
    }

    private fun discardPlayback() {
        while (incoming.tryReceive().isSuccess) counts?.playbackDiscarded()
    }

    fun enqueue(bytes: ByteArray) {
        if (waiting) waiting(false)
        if (!stopped.get() && !held && bytes.size == FRAME_BYTES &&
            incoming.trySend(Playback(bytes, SystemClock.elapsedRealtime())).isSuccess) counts?.receivedFrame()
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
            if (BuildConfig.DEBUG) counts?.let { Log.i("SZChat.Calls", it.summary()) }
        }
    }

    @Suppress("DEPRECATION")
    private suspend fun session(onInterrupted: () -> Unit, micLost: suspend () -> Unit) {
        val focus = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT)
            .setAudioAttributes(attrs)
            .setOnAudioFocusChangeListener { state ->
                when (state) {
                    AudioManager.AUDIOFOCUS_GAIN -> hold(false)
                    AudioManager.AUDIOFOCUS_LOSS_TRANSIENT -> hold(true)
                    AudioManager.AUDIOFOCUS_LOSS -> if (!stopped.get()) { stop(); onInterrupted() }
                }
            }.build()
        val previous = manager.mode
        val speaker = Build.VERSION.SDK_INT < 31 && manager.isSpeakerphoneOn
        if (manager.requestAudioFocus(focus) != AudioManager.AUDIOFOCUS_REQUEST_GRANTED) {
            throw CallAudioFocusUnavailable()
        }
        try {
            manager.mode = AudioManager.MODE_IN_COMMUNICATION
            opened = true
            if (Build.VERSION.SDK_INT < 31) manager.isSpeakerphoneOn = false
            coroutineScope {
                val power = launch { managePower() }
                launch { play() }
                val tones = launch { tone.collectLatest { if (it) CallTone.play(attrs) } }
                capture(micLost)
                power.cancel()
                tones.cancel()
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

    @Suppress("DEPRECATION")
    private fun onEarpiece(): Boolean {
        if (Build.VERSION.SDK_INT >= 31) return manager.communicationDevice?.type == AudioDeviceInfo.TYPE_BUILTIN_EARPIECE
        val outputs = manager.getDevices(AudioManager.GET_DEVICES_OUTPUTS).map { it.type }
        return !manager.isSpeakerphoneOn && !manager.isBluetoothScoOn && AudioDeviceInfo.TYPE_BUILTIN_EARPIECE in outputs &&
            outputs.none { it in setOf(AudioDeviceInfo.TYPE_WIRED_HEADSET, AudioDeviceInfo.TYPE_WIRED_HEADPHONES,
                AudioDeviceInfo.TYPE_USB_HEADSET) }
    }

    // Keep the call running with the screen off, and turn the screen off at the
    // ear so a cheek cannot press buttons. Both locks end with the session.
    @Suppress("DEPRECATION")
    private suspend fun managePower() {
        val power = context.getSystemService(PowerManager::class.java) ?: return
        val running = power.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "SZChat:call")
        val near = if (power.isWakeLockLevelSupported(PowerManager.PROXIMITY_SCREEN_OFF_WAKE_LOCK))
            power.newWakeLock(PowerManager.PROXIMITY_SCREEN_OFF_WAKE_LOCK, "SZChat:earpiece") else null
        running.setReferenceCounted(false)
        near?.setReferenceCounted(false)
        try {
            runCatching { running.acquire() }
            while (near != null && !stopped.get()) {
                val wanted = !held && !videoShown() && runCatching { onEarpiece() }.getOrDefault(false)
                if (wanted != near.isHeld) runCatching {
                    if (wanted) near.acquire() else near.release(PowerManager.RELEASE_FLAG_WAIT_FOR_NO_PROXIMITY)
                }
                delay(250)
            }
            awaitCancellation()
        } finally {
            if (near?.isHeld == true) runCatching { near.release(PowerManager.RELEASE_FLAG_WAIT_FOR_NO_PROXIMITY) }
            if (running.isHeld) runCatching { running.release() }
        }
    }

    private fun format(mask: Int) = AudioFormat.Builder().setEncoding(AudioFormat.ENCODING_PCM_16BIT)
        .setChannelMask(mask).setSampleRate(SAMPLE_HZ).build()

    private class CaptureDeviceLost : RuntimeException()

    private suspend fun capture(micLost: suspend () -> Unit) {
        var recreated = false
        while (currentCoroutineContext().isActive && !stopped.get()) {
            if (silent) {
                delay(20)
                continue
            }
            // Some Android builds advertise voice processing but reject
            // that source at open/start. Fall back to the standard input,
            // retaining the same PCM format and privacy restrictions.
            for (source in listOf(MediaRecorder.AudioSource.VOICE_COMMUNICATION, MediaRecorder.AudioSource.MIC)) {
                if (stopped.get() || silent) break
                try {
                    try {
                        record(source)
                    } catch (lost: CaptureDeviceLost) {
                        currentCoroutineContext().ensureActive()
                        if (recreated || stopped.get() || silent) throw lost
                        // Give an invalidated or stalled recorder one chance on the selected source.
                        recreated = true
                        record(source)
                    }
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
            if (!stopped.get() && !silent) micLost()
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
            var lastReadAt = 0L
            while (currentCoroutineContext().isActive && !stopped.get()) {
                if (version != muteVersion) {
                    if (recorder.recordingState == AudioRecord.RECORDSTATE_RECORDING) recorder.stop()
                    version = muteVersion
                    offset = 0
                }
                if (silent) { delay(10); continue }
                if (recorder.recordingState != AudioRecord.RECORDSTATE_RECORDING) {
                    recorder.startRecording()
                    check(recorder.recordingState == AudioRecord.RECORDSTATE_RECORDING)
                    lastReadAt = SystemClock.elapsedRealtime()
                }
                val count = recorder.read(bytes, offset, FRAME_BYTES - offset, AudioRecord.READ_NON_BLOCKING)
                if (count == AudioRecord.ERROR_DEAD_OBJECT) throw CaptureDeviceLost()
                check(count >= 0)
                val now = SystemClock.elapsedRealtime()
                if (count == 0) {
                    if (now - lastReadAt >= CAPTURE_STALL_MS && !silent && version == muteVersion) {
                        throw CaptureDeviceLost()
                    }
                    delay(3)
                    continue
                }
                lastReadAt = now
                offset += count
                if (offset == FRAME_BYTES) {
                    if (!silent && version == muteVersion) {
                        val frame = Capture(bytes, version, now)
                        if (captured.trySend(frame).isSuccess) counts?.capturedFrame()
                    }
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

    private class PlaybackOutputLost : RuntimeException()

    private suspend fun play() {
        try {
            playTrack()
        } catch (_: PlaybackOutputLost) {
            // Reopen failed output once while the call's capture continues.
            currentCoroutineContext().ensureActive()
            if (stopped.get()) return
            discardPlayback()
            playTrack()
        }
    }

    private suspend fun playTrack() {
        val mask = AudioFormat.CHANNEL_OUT_MONO
        val minimum = AudioTrack.getMinBufferSize(SAMPLE_HZ, mask, AudioFormat.ENCODING_PCM_16BIT)
        check(minimum > 0)
        fun open(lowLatency: Boolean): AudioTrack {
            val track = AudioTrack.Builder().setAudioAttributes(attrs).setAudioFormat(format(mask))
                .apply { if (lowLatency) setPerformanceMode(AudioTrack.PERFORMANCE_MODE_LOW_LATENCY) }
                .setTransferMode(AudioTrack.MODE_STREAM)
                .setBufferSizeInBytes(maxOf(minimum, FRAME_BYTES * PLAYBACK_FRAMES)).build()
            if (track.state != AudioTrack.STATE_INITIALIZED) {
                track.release()
                error("Audio output unavailable")
            }
            return track
        }
        val track = try { open(true) } catch (_: RuntimeException) { open(false) }
        try {
            var timing = AudioPlayout()
            var writtenSamples = 0L
            fun applyPrefill() {
                val threshold = timing.prefill * FRAME_BYTES / 2
                runCatching {
                    if (Build.VERSION.SDK_INT >= 31) {
                        track.setStartThresholdInFrames(minOf(track.bufferSizeInFrames, threshold))
                    } else {
                        track.setBufferSizeInFrames(threshold)
                    }
                }
            }
            applyPrefill()
            currentCoroutineContext().ensureActive()
            if (stopped.get()) return
            track.play()
            fun flush() {
                track.pause()
                track.flush()
                timing = AudioPlayout()
                writtenSamples = 0
                applyPrefill()
                track.play()
            }
            while (!stopped.get() && currentCoroutineContext().isActive) {
                val frame = select<Playback?> {
                    resetPlayback.onReceiveCatching {
                        if (it.isSuccess) flush()
                        null
                    }
                    incoming.onReceiveCatching { it.getOrNull() }
                } ?: continue
                if (timing.observe(frame.at, track.underrunCount)) applyPrefill()
                val bytes = frame.bytes
                var offset = 0
                var blockedSince: Long? = null
                while (offset < bytes.size && !stopped.get() && currentCoroutineContext().isActive) {
                    if (resetPlayback.tryReceive().isSuccess) {
                        flush()
                        counts?.playbackDiscarded()
                        break
                    }
                    if (offset == 0) {
                        val head = track.playbackHeadPosition.toLong() and 0xffff_ffffL
                        val queued = ((writtenSamples - head).toInt()).coerceIn(0, track.bufferSizeInFrames)
                        if (timing.tooLate(SystemClock.elapsedRealtime() - frame.at, queued.toLong())) {
                            counts?.playbackDiscarded()
                            break
                        }
                    }
                    val n = track.write(bytes, offset, bytes.size - offset, AudioTrack.WRITE_NON_BLOCKING)
                    if (n == AudioTrack.ERROR_DEAD_OBJECT) throw PlaybackOutputLost()
                    check(n >= 0)
                    if (n == 0) {
                        if (offset > 0 && !held && !stopped.get()) {
                            val now = SystemClock.elapsedRealtime()
                            val since = blockedSince
                            if (since == null) blockedSince = now
                            else if (now - since >= PARTIAL_PLAYBACK_STALL_MS) throw PlaybackOutputLost()
                        }
                        delay(2)
                    } else {
                        blockedSince = null
                        offset += n
                        writtenSamples += n / 2
                    }
                }
                counts?.playbackFrame(bytes, offset)
            }
        } finally {
            counts?.let { runCatching { it.trackUnderruns(track.underrunCount) } }
            runCatching { track.pause(); track.flush() }
            runCatching { track.release() }
        }
    }
}
