package org.telegram.friends

import android.annotation.SuppressLint
import android.content.Context
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioRecord
import android.media.AudioRecordingConfiguration
import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaExtractor
import android.media.MediaFormat
import android.media.MediaMuxer
import android.media.MediaRecorder
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.LruCache
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import java.io.File
import java.nio.ByteBuffer
import java.util.concurrent.Executor
import kotlin.math.abs
import kotlin.math.max
import kotlin.math.min
import kotlin.math.sqrt

// Voice messages stay what every released app plays: AAC-LC in an .m4a file, one channel, 44.1 kHz, 64 kbit/s, called
// "Voice-…m4a". The name is also how the library and older apps know them, so keep it.
private const val RATE = 44100
private const val PIECE = 1024 // Samples in one AAC frame, 23 ms. Recordings are kept, cut and measured in these.
internal const val VOICE_LIMIT = 600_000L
internal const val VOICE_SHORTEST = 700L

private val voiceName = Regex("""voice[-_ ()\d]*\.m4a""", RegexOption.IGNORE_CASE)

internal fun isVoiceFile(name: String) = voiceName.matches(name)

/** What a file waiting to be sent is called. */
internal fun fileLabel(file: File) = if (isVoiceFile(file.name)) "Voice message" else file.name

private fun length(pieces: Int, rate: Int = RATE) = pieces * PIECE * 1000L / rate

private fun newVoiceFile() = File(FriendsHost.newOutgoingFolder(), "Voice-${System.currentTimeMillis()}.m4a")

/** Deletes a recording of this app and the folder made for it. */
internal fun forgetVoice(file: File) {
    if (file.parentFile?.parentFile?.name != "Outgoing") return
    file.delete()
    file.parentFile?.delete()
}

/** The encoded sound of a recording, as frames that can be cut and joined without encoding them again. */
internal class VoiceSound(val format: MediaFormat, val frames: List<ByteArray>) {
    private val rate get() = format.getInteger(MediaFormat.KEY_SAMPLE_RATE)
    val length get() = length(frames.size, rate)

    /** Whether more can be recorded after it. */
    val continues get() = rate == RATE && format.getInteger(MediaFormat.KEY_CHANNEL_COUNT) == 1 && length < VOICE_LIMIT - 1000

    fun part(from: Float, to: Float): VoiceSound {
        val first = (from * frames.size).toInt().coerceIn(0, frames.size - 1)
        return VoiceSound(format, frames.subList(first, (to * frames.size).toInt().coerceIn(first + 1, frames.size)))
    }

    fun write(): File {
        val file = newVoiceFile()
        try {
            val muxer = MediaMuxer(file.path, MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4)
            try {
                val track = muxer.addTrack(format)
                muxer.start()
                val info = MediaCodec.BufferInfo()
                frames.forEachIndexed { index, frame ->
                    info.set(0, frame.size, index * PIECE * 1_000_000L / rate, MediaCodec.BUFFER_FLAG_KEY_FRAME)
                    muxer.writeSampleData(track, ByteBuffer.wrap(frame), info)
                }
                muxer.stop()
            } finally { muxer.release() }
            return file
        } catch (failure: Exception) {
            forgetVoice(file)
            throw failure
        }
    }

    companion object {
        /** Null for a file that isn't a recording of this kind. */
        fun read(file: File): VoiceSound? = runCatching {
            val source = MediaExtractor()
            try {
                file.inputStream().use { source.setDataSource(it.fd) }
                val format = source.getTrackFormat(0)
                require(source.trackCount == 1 && format.getString(MediaFormat.KEY_MIME) == MediaFormat.MIMETYPE_AUDIO_AAC)
                source.selectTrack(0)
                val frames = ArrayList<ByteArray>()
                val buffer = ByteBuffer.allocate(64 * 1024)
                while (true) {
                    val size = source.readSampleData(buffer, 0)
                    if (size < 0) break
                    frames += ByteArray(size).also { buffer.position(0); buffer.get(it) }
                    buffer.clear()
                    source.advance()
                }
                require(frames.isNotEmpty())
                VoiceSound(format, frames)
            } finally { source.release() }
        }.getOrNull()
    }
}

/**
 * One recording, from the moment it is made until [finish]. With [before] it goes on where that ended.
 * [interrupted] is called on the main thread when something else took the microphone, or the sound.
 */
internal class VoiceTake(context: Context, private val before: VoiceSound?, private val interrupted: () -> Unit) {
    private val main = Handler(Looper.getMainLooper())
    private val audio = context.getSystemService(AudioManager::class.java)
    private val frames = ArrayList<ByteArray>().apply { before?.let { addAll(it.frames) } }
    private var format = before?.format
    private var peaks = ShortArray(256)
    private var count = 0
    @Volatile private var stopping = false
    @Volatile private var started = 0L
    /** 0..1, how loud it is now. Telegram's own measure. */
    @Volatile var loudness = 0f
        private set

    // Music stops while recording, and a ringing phone ends it.
    private val focus = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT)
        .setAudioAttributes(AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_MEDIA)
            .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH).build())
        .setOnAudioFocusChangeListener({ if (it < 0) interrupt() }, main).build()
    private val thread = Thread({ record() }, "Voice").apply { start() }

    init { audio.requestAudioFocus(focus) }

    val elapsed: Long get() = (before?.length ?: 0) + started.let { if (it == 0L) 0 else SystemClock.elapsedRealtime() - it }

    /** Whether the microphone gave any sound yet. */
    val heard get() = started != 0L

    private fun interrupt() = main.post { if (!stopping) interrupted() }

    @SuppressLint("MissingPermission")
    private fun record() {
        var codec: MediaCodec? = null
        var microphone: AudioRecord? = null
        val silenced = object : AudioManager.AudioRecordingCallback() {
            override fun onRecordingConfigChanged(configs: List<AudioRecordingConfiguration>) {
                if (configs.any { it.clientAudioSessionId == microphone?.audioSessionId && it.isClientSilenced }) interrupt()
            }
        }
        try {
            codec = MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_AUDIO_AAC)
            codec.configure(MediaFormat.createAudioFormat(MediaFormat.MIMETYPE_AUDIO_AAC, RATE, 1).apply {
                setInteger(MediaFormat.KEY_AAC_PROFILE, MediaCodecInfo.CodecProfileLevel.AACObjectLC)
                setInteger(MediaFormat.KEY_BIT_RATE, 64000)
                setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, PIECE * 2)
            }, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
            codec.start()
            val room = AudioRecord.getMinBufferSize(RATE, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT)
            microphone = AudioRecord(MediaRecorder.AudioSource.MIC, RATE, AudioFormat.CHANNEL_IN_MONO,
                AudioFormat.ENCODING_PCM_16BIT, max(room, RATE / 2))
            check(microphone.state == AudioRecord.STATE_INITIALIZED)
            microphone.registerAudioRecordingCallback(Executor { it.run() }, silenced)
            microphone.startRecording()
            check(microphone.recordingState == AudioRecord.RECORDSTATE_RECORDING)
            val sound = ShortArray(PIECE)
            var piece = 0
            while (!stopping) {
                var got = 0
                while (got < PIECE && !stopping) {
                    val read = microphone.read(sound, got, PIECE - got)
                    check(read >= 0)
                    got += read
                }
                if (got < PIECE) break
                if (started == 0L) started = SystemClock.elapsedRealtime() - length(1)
                measure(sound)
                feed(codec, sound, piece++)
                drain(codec, false)
            }
            feed(codec, null, piece)
            drain(codec, true)
        } catch (_: Exception) {
            interrupt()
        } finally {
            runCatching { microphone?.unregisterAudioRecordingCallback(silenced) }
            runCatching { microphone?.stop() }
            microphone?.release()
            runCatching { codec?.stop() }
            codec?.release()
        }
    }

    private fun measure(sound: ShortArray) {
        var peak = 0
        var sum = 0.0
        for (sample in sound) {
            val value = abs(sample.toInt())
            if (value > peak) peak = value
            if (value > 2500) sum += value.toDouble() * value
        }
        loudness = (min(1800.0, sqrt(sum / (PIECE * 2) / 2)) / 1800).toFloat()
        if (count == peaks.size) peaks = peaks.copyOf(count * 2)
        peaks[count++] = min(peak, Short.MAX_VALUE.toInt()).toShort()
    }

    private fun feed(codec: MediaCodec, sound: ShortArray?, piece: Int) {
        var index = codec.dequeueInputBuffer(20_000)
        while (index < 0) { drain(codec, false); index = codec.dequeueInputBuffer(20_000) }
        val time = piece * PIECE * 1_000_000L / RATE
        if (sound == null) return codec.queueInputBuffer(index, 0, 0, time, MediaCodec.BUFFER_FLAG_END_OF_STREAM)
        codec.getInputBuffer(index)!!.order(java.nio.ByteOrder.nativeOrder()).asShortBuffer().put(sound)
        codec.queueInputBuffer(index, 0, PIECE * 2, time, 0)
    }

    private fun drain(codec: MediaCodec, all: Boolean) {
        val info = MediaCodec.BufferInfo()
        var waits = 0
        while (true) {
            val index = codec.dequeueOutputBuffer(info, if (all) 20_000 else 0)
            if (index == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) { if (format == null) format = codec.outputFormat }
            else if (index >= 0) {
                if (info.size > 0 && info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG == 0)
                    frames += ByteArray(info.size).also { codec.getOutputBuffer(index)!!.apply { position(info.offset) }.get(it) }
                codec.releaseOutputBuffer(index, false)
                if (info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM != 0) return
            } else if (index == MediaCodec.INFO_TRY_AGAIN_LATER && (!all || ++waits > 25)) return
        }
    }

    /** Ends it. The file, or null if it wasn't wanted, nothing was heard, or it was only a touch. */
    fun finish(keep: Boolean): File? {
        if (stopping) return null
        stopping = true
        thread.join(2000)
        audio.abandonAudioFocusRequest(focus)
        val format = format
        if (!keep || thread.isAlive || format == null || length(frames.size) < VOICE_SHORTEST) return null
        return runCatching {
            VoiceSound(format, frames).write().also { file ->
                // What was heard before this part is read from the file, if it isn't known any more.
                if (before == null) VoiceShapes.keep(file, peaks.copyOf(count))
            }
        }.getOrNull()
    }
}

/** How loud a recording is, one value for each 23 ms. */
internal class VoiceShape(private val peaks: ShortArray) {
    val length = length(peaks.size)

    /** Telegram's waveform: [count] levels from 0 to 31, against the average. */
    fun levels(count: Int): FloatArray {
        if (peaks.isEmpty() || count <= 0) return FloatArray(count.coerceAtLeast(0))
        val top = IntArray(count) { bar ->
            val from = (bar.toLong() * peaks.size / count).toInt()
            val to = ((bar + 1L) * peaks.size / count).toInt().coerceIn(from + 1, max(from + 1, peaks.size))
            (from until min(to, peaks.size)).maxOf { peaks[it].toInt() }
        }
        val peak = max(2500.0, top.sumOf { it.toLong() } * 1.8 / count)
        return FloatArray(count) { (min(top[it].toDouble(), peak) * 31 / peak).toFloat() }
    }
}

internal object VoiceShapes {
    private val known = LruCache<String, VoiceShape>(48)
    private val one = Mutex()

    // The library copies what is sent. The time in our own names tells that it is the same recording.
    private fun key(file: File) = (if (file.name.length > 16 && isVoiceFile(file.name)) file.name else file.path) + "|" + file.length()
    fun keep(file: File, peaks: ShortArray) { known.put(key(file), VoiceShape(peaks)) }
    fun known(file: File): VoiceShape? = known.get(key(file))

    /** Reads the sound once, one file at a time. Null if it can't be played. */
    suspend fun of(file: File): VoiceShape? = known(file) ?: withContext(Dispatchers.Default) {
        one.withLock { known(file) ?: runCatching { VoiceShape(decode(file)) }.getOrNull()?.also { known.put(key(file), it) } }
    }

    private fun decode(file: File): ShortArray {
        val source = MediaExtractor()
        var codec: MediaCodec? = null
        try {
            file.inputStream().use { source.setDataSource(it.fd) }
            val track = (0 until source.trackCount).first { source.getTrackFormat(it).getString(MediaFormat.KEY_MIME).orEmpty().startsWith("audio/") }
            source.selectTrack(track)
            val format = source.getTrackFormat(track)
            codec = MediaCodec.createDecoderByType(format.getString(MediaFormat.KEY_MIME)!!)
            codec.configure(format, null, null, 0)
            codec.start()
            var each = PIECE
            fun sized(format: MediaFormat) { each = max(1L, format.getInteger(MediaFormat.KEY_SAMPLE_RATE).toLong() * PIECE / RATE).toInt() * format.getInteger(MediaFormat.KEY_CHANNEL_COUNT) }
            sized(format)
            var peaks = ShortArray(1024)
            var count = 0
            var peak = 0
            var filled = 0
            val info = MediaCodec.BufferInfo()
            var fed = false
            var idle = 0
            while (idle < 200 && count < 200_000) {
                if (!fed) codec.dequeueInputBuffer(5_000).takeIf { it >= 0 }?.let { index ->
                    val size = source.readSampleData(codec.getInputBuffer(index)!!, 0)
                    fed = size < 0
                    codec.queueInputBuffer(index, 0, max(0, size), max(0, source.sampleTime), if (fed) MediaCodec.BUFFER_FLAG_END_OF_STREAM else 0)
                    source.advance()
                }
                val index = codec.dequeueOutputBuffer(info, 5_000)
                if (index == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) sized(codec.outputFormat)
                if (index < 0) { idle++; continue }
                idle = 0
                val sound = codec.getOutputBuffer(index)!!.apply { position(info.offset); limit(info.offset + info.size) }
                    .order(java.nio.ByteOrder.nativeOrder()).asShortBuffer()
                while (sound.hasRemaining()) {
                    val value = min(abs(sound.get().toInt()), Short.MAX_VALUE.toInt())
                    if (value > peak) peak = value
                    if (++filled >= each) {
                        if (count == peaks.size) peaks = peaks.copyOf(count * 2)
                        peaks[count++] = peak.toShort()
                        peak = 0
                        filled = 0
                    }
                }
                codec.releaseOutputBuffer(index, false)
                if (info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM != 0) break
            }
            require(count > 0)
            return peaks.copyOf(count)
        } finally {
            runCatching { codec?.stop() }
            codec?.release()
            source.release()
        }
    }
}
