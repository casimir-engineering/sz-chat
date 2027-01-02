package org.telegram.friends

import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaCodecList
import android.media.MediaFormat
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.SystemClock
import android.util.Log
import android.util.Size
import android.view.Surface
import java.nio.ByteBuffer
import java.util.Base64
import kotlin.math.abs

internal data class VideoShape(val width: Int, val height: Int, val degrees: Int)
internal data class CodecRef(val name: String, val profile: Int, val lowLatency: Boolean,
                             val caps: MediaCodecInfo.VideoCapabilities, val roi: Boolean = false,
                             val software: Boolean = false, val smallSoftware: List<CodecRef> = emptyList())
internal data class EncoderFormat(val coding: Coding, val device: CodecRef, val size: Size)
internal data class CodecHardware(
    val encoders: Map<Coding, CodecRef>,
    val decoders: Map<Coding, CodecRef>,
) {
    val capabilities get() = CodecSupport(encoders.keys, decoders.keys)
}

internal fun discoverHardware(): CodecHardware {
    val devices = MediaCodecList(MediaCodecList.REGULAR_CODECS).codecInfos.filter {
        !it.isAlias && (it.isHardwareAccelerated || it.isSoftwareOnly)
    }.sortedBy { it.isSoftwareOnly }
    fun candidates(sending: Boolean): Map<Coding, CodecRef> = buildMap {
        for (coding in Coding.entries) {
            val profiles = when (coding) {
                Coding.AV1 -> listOf(MediaCodecInfo.CodecProfileLevel.AV1ProfileMain8)
                Coding.HEVC -> listOf(MediaCodecInfo.CodecProfileLevel.HEVCProfileMain)
                Coding.AVC -> listOf(MediaCodecInfo.CodecProfileLevel.AVCProfileConstrainedBaseline,
                    MediaCodecInfo.CodecProfileLevel.AVCProfileBaseline)
            }
            for (device in devices.filter { it.isEncoder == sending && coding.mime in it.supportedTypes }) {
                // Prefer hardware in each direction. With no usable hardware
                // codec, Android's AVC baseline can still carry the call.
                if (device.isSoftwareOnly && (coding != Coding.AVC || coding in this)) continue
                val caps = runCatching { device.getCapabilitiesForType(coding.mime) }.getOrNull() ?: continue
                if (sending && MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface !in caps.colorFormats) continue
                val profile = profiles.firstOrNull { p -> caps.profileLevels.any { it.profile == p } } ?: continue
                val video = caps.videoCapabilities ?: continue
                if (!video.areSizeAndRateSupported(640, 360, 15.0) && !video.areSizeAndRateSupported(640, 480, 15.0)) continue
                val low = Build.VERSION.SDK_INT >= 30 && !sending &&
                    caps.isFeatureSupported(MediaCodecInfo.CodecCapabilities.FEATURE_LowLatency)
                val roi = Build.VERSION.SDK_INT >= 35 && sending &&
                    caps.isFeatureSupported(MediaCodecInfo.CodecCapabilities.FEATURE_Roi)
                put(coding, CodecRef(device.name, profile, low, video, roi, device.isSoftwareOnly))
                if (low || sending) break
            }
        }
    }
    val decoders = candidates(false).mapValues { (coding, preferred) ->
        if (preferred.software) preferred else {
            val software = devices.mapNotNull { device ->
                if (device.isEncoder || !device.isSoftwareOnly || coding.mime !in device.supportedTypes) {
                    return@mapNotNull null
                }
                val caps = runCatching { device.getCapabilitiesForType(coding.mime) }.getOrNull()
                    ?: return@mapNotNull null
                val video = caps.videoCapabilities ?: return@mapNotNull null
                val low = Build.VERSION.SDK_INT >= 30 &&
                    caps.isFeatureSupported(MediaCodecInfo.CodecCapabilities.FEATURE_LowLatency)
                CodecRef(device.name, preferred.profile, low, video, software = true)
            }
            preferred.copy(smallSoftware = software)
        }
    }
    return CodecHardware(candidates(true), decoders)
}

internal fun encoderFormat(
    coding: Coding, device: CodecRef, sizes: List<Size>, desiredRatio: Double, pixels: Int, fps: Int,
): EncoderFormat {
    val size = sizes.filter { validSize(it.width, it.height) &&
        device.caps.areSizeAndRateSupported(it.width, it.height, fps.toDouble()) }.minByOrNull {
        abs(it.width.toDouble() / it.height / desiredRatio - 1.0) * 5 + abs(it.width * it.height - pixels).toDouble() / pixels
    } ?: error("Unsupported video size")
    return EncoderFormat(coding, device, size)
}

private fun ByteBuffer.copyBytes(): ByteArray {
    require(remaining() in 1..VIDEO_LIMIT)
    return ByteArray(remaining()).also { get(it) }
}

internal class CallEncoder(
    private val handler: Handler,
    private val source: Source,
    private val degrees: () -> Int,
    private val output: (CompressedFrame) -> Boolean,
    private val failed: () -> Unit,
    private val largest: () -> Int = { VIDEO_LIMIT_BEFORE },
    private val tooLarge: (Int) -> Unit = {},
) : MediaCodec.Callback() {
    private var codec: MediaCodec? = null
    private var surface: Surface? = null
    private lateinit var assembler: FrameAssembler
    private lateinit var spec: EncoderFormat
    private var lastSync = -1000L
    private var needKey = true
    private var invalid = 0
    private var produced = false

    var hints = false
        private set
    private var lastOffsets = ""

    fun start(spec: EncoderFormat, kbps: Int, fps: Int, allowHints: Boolean = false, keyInterval: Int = 2): Surface {
        this.spec = spec
        assembler = FrameAssembler(spec.coding)
        val format = MediaFormat.createVideoFormat(spec.coding.mime, spec.size.width, spec.size.height).apply {
            if (Build.VERSION.SDK_INT >= 35 && allowHints && source == Source.Camera && spec.device.roi) {
                hints = true
                setFeatureEnabled(MediaCodecInfo.CodecCapabilities.FEATURE_Roi, true)
            }
            setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface)
            setInteger(MediaFormat.KEY_PROFILE, spec.device.profile)
            setInteger(MediaFormat.KEY_BIT_RATE, encoderBitrate(kbps))
            setInteger(MediaFormat.KEY_FRAME_RATE, fps)
            setFloat(MediaFormat.KEY_MAX_FPS_TO_ENCODER, fps.toFloat())
            setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, keyInterval)
            setInteger(MediaFormat.KEY_MAX_B_FRAMES, 0)
            setInteger(MediaFormat.KEY_PRIORITY, 0)
            setInteger(MediaFormat.KEY_LATENCY, 0)
            if (source == Source.Screen) setLong(MediaFormat.KEY_REPEAT_PREVIOUS_FRAME_AFTER, 500_000L)
        }
        val instance = MediaCodec.createByCodecName(spec.device.name)
        codec = instance
        instance.setCallback(this, handler)
        instance.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
        val input = instance.createInputSurface()
        surface = input
        instance.start()
        handler.postDelayed({ if (codec === instance && !produced) failed() }, 4500)
        return input
    }

    // Rectangles are sticky until explicitly reset. Send no geometry for
    // neutral tiers or after a detection fades. Hints are local to the codec.
    fun updateHints(regions: List<FaceMask>, tier: VideoTier): Boolean {
        if (!hints || Build.VERSION.SDK_INT < 35) return true
        val encoded = faceOffsets(regions, spec.size.width, spec.size.height, tier.faceBias)
        if (encoded == lastOffsets || (lastOffsets.isEmpty() && encoded.endsWith("=0"))) return true
        return try {
            codec?.setParameters(Bundle().apply { putString(MediaCodec.PARAMETER_KEY_QP_OFFSET_RECTS, encoded) })
            lastOffsets = encoded
            true
        } catch (_: Exception) { false }
    }

    fun setRate(kbps: Int) {
        codec?.setParameters(Bundle().apply { putInt(MediaCodec.PARAMETER_KEY_VIDEO_BITRATE, encoderBitrate(kbps)) })
    }

    private fun encoderBitrate(kbps: Int) = spec.device.caps.bitrateRange.clamp(kbps * 1000)

    fun requestKey() {
        needKey = true
        val now = SystemClock.elapsedRealtime()
        if (now - lastSync > 300) {
            lastSync = now
            runCatching { codec?.setParameters(Bundle().apply { putInt(MediaCodec.PARAMETER_KEY_REQUEST_SYNC_FRAME, 0) }) }
        }
    }

    override fun onOutputFormatChanged(codec: MediaCodec, format: MediaFormat) {
        if (this.codec !== codec) return
        for (name in listOf("csd-0", "csd-1", "csd-2")) {
            runCatching { format.getByteBuffer(name)?.duplicate()?.let { assembler.append(it.copyBytes()) } }
        }
    }

    override fun onOutputBufferAvailable(codec: MediaCodec, index: Int, info: MediaCodec.BufferInfo) {
        if (codec !== this.codec) return
        try {
            if (info.size == 0) return
            // The other side refuses a larger picture. Leave room for the codec's headers.
            if (info.size > largest() - 2048) {
                tooLarge(info.size)
                requestKey()
                return
            }
            val part = runCatching { assembler.append(requireNotNull(codec.getOutputBuffer(index)).copyBytes()) }.getOrNull()
            if (part == null) {
                if (info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG == 0) {
                    requestKey()
                    if (++invalid >= 8) failed()
                }
                return
            }
            if (needKey && !part.key) { requestKey(); return }
            val w = spec.size.width
            val h = spec.size.height
            if (part.key) check(part.size == (w to h))
            produced = true
            invalid = 0
            needKey = false
            val frame = CompressedFrame(Base64.getEncoder().encodeToString(part.bytes), source, degrees(), part.key,
                spec.coding, w, h)
            if (!output(frame)) requestKey()
        } catch (_: Exception) { failed() }
        finally { runCatching { codec.releaseOutputBuffer(index, false) } }
    }

    override fun onInputBufferAvailable(codec: MediaCodec, index: Int) = Unit
    override fun onError(codec: MediaCodec, error: MediaCodec.CodecException) {
        if (codec === this.codec) failed()
    }

    fun close() {
        val old = codec
        codec = null
        runCatching { old?.stop() }
        runCatching { old?.release() }
        surface?.release()
        surface = null
    }
}

/** About a quarter of a second at 30 pictures a second. */
internal const val VIDEO_QUEUE = 8

/** Pictures on their way to the decoder's thread. [take] says how to hand one over, or that there is no room.
 * On the main thread, but for [done]. */
internal class PictureQueue {
    enum class Entry { Next, AfterLoss, Full }
    private val waiting = java.util.concurrent.atomic.AtomicInteger()
    private var lost = false

    fun take(key: Boolean): Entry {
        // A key picture ends a loss, so it always gets a place.
        if (!key && waiting.get() >= VIDEO_QUEUE) { lost = true; return Entry.Full }
        waiting.incrementAndGet()
        val after = lost && !key
        lost = false
        return if (after) Entry.AfterLoss else Entry.Next
    }

    fun done() { waiting.decrementAndGet() }
}

internal class DecoderStartup {
    private var configured = false
    private var pictureAt = -1L
    private var previousPictureAt = -1L
    private var inputAt = -1L
    private var previousInputAt = -1L

    fun received(now: Long) {
        previousPictureAt = pictureAt
        pictureAt = now
    }

    fun queued(now: Long) {
        previousInputAt = inputAt
        inputAt = now
    }

    // One fresh deadline for the decoder's first configuration. Repeated
    // parameter sets or intermediate formats must not keep postponing it.
    fun configured(): Boolean {
        if (configured) return false
        configured = true
        return true
    }

    fun stalled(now: Long): Boolean {
        val prior = if (configured) previousInputAt else previousPictureAt
        val last = if (configured) inputAt else pictureAt
        // A lone key or a quiet/paused stream cannot establish decoder failure.
        return prior >= 0 && now - prior in 0L..2500L && now - last in 0L..1500L
    }
}

internal class CallDecoder(
    private val handler: Handler,
    private val devices: Map<Coding, CodecRef>,
    private val show: (VideoShape) -> Unit,
    private val requestKey: () -> Unit,
    private val authorized: (Coding) -> Boolean,
    private val failed: (Coding) -> Unit,
) : MediaCodec.Callback() {
    private var codec: MediaCodec? = null
    private var coding: Coding? = null
    private var surface: Surface? = null
    private var configuration: List<ByteArray> = emptyList()
    private val free = ArrayDeque<Int>()
    // Pictures that arrived together wait here in order. Each needs the one before it.
    private data class Picture(val bytes: ByteArray, val degrees: Int)
    private val pending = ArrayDeque<Picture>()
    // The codec may delay or reorder output. Keep the turn with its input timestamp.
    private val inFlightTurns = linkedMapOf<Long, Int>()
    private var lastInputTimeUs = 0L
    private var lastQueuedDegrees = 0
    private var needsKey = true
    private var size: Pair<Int, Int>? = null
    private var rendered = false
    private var invalid = 0
    private var expected: Coding? = null
    private var failedType: Coding? = null
    private var startup: Runnable? = null
    private var observed = 0
    private var queued = 0
    private var rejected = 0
    private var lastSize: Pair<Int, Int>? = null
    private var software = false
    private var startupProgress = DecoderStartup()

    fun attach(next: Surface?, initial: ReceivedFrame? = null, selected: Coding? = initial?.coding) {
        close()
        surface = next
        if (next != null) {
            selected?.let(::watchStartup)
            if (initial?.key == true && authorized(initial.coding)) receive(initial)
            else requestKey()
        }
    }

    fun select(type: Coding?) {
        if (expected == type) return
        reset()
        if (type != null && surface?.isValid == true) watchStartup(type)
    }

    private fun watchStartup(type: Coding) {
        if (expected != type) {
            clearStartup()
            expected = type
        }
        if (startup != null || rendered || failedType == type || !authorized(type)) return
        val deadline = Runnable {
            startup = null
            if (expected == type && !rendered && authorized(type)) {
                if (startupProgress.stalled(SystemClock.elapsedRealtime())) fallback(type, "no_first_picture")
                else {
                    requestKey()
                    watchStartup(type)
                }
            }
        }
        startup = deadline
        handler.postDelayed(deadline, STALE_VIDEO_MS)
    }

    private fun clearStartup() {
        startup?.let(handler::removeCallbacks)
        startup = null
    }

    private fun configure(type: Coding, unit: AccessUnit, output: Surface) {
        if (rendered) startupProgress = DecoderStartup()
        releaseCodec()
        val (width, height) = requireNotNull(unit.size)
        if (BuildConfig.DEBUG) lastSize = width to height
        val primary = requireNotNull(devices[type])
        val preferSoftware = preferSmallDecoder(primary.name, width, height)
        val device = selectVideoDecoder(width, height, primary, primary.smallSoftware, preferSoftware) {
            runCatching { it.caps.isSizeSupported(width, height) }.getOrDefault(false)
        } ?: run {
            fallback(type, "unsupported_dimensions")
            return
        }
        software = device.software
        size = width to height
        coding = type
        progress(type, "configure")
        val format = MediaFormat.createVideoFormat(type.mime, width, height).apply {
            // AV1's sized sequence OBU is carried directly in every keyframe.
            if (type != Coding.AV1) unit.config.forEachIndexed { i, bytes ->
                setByteBuffer("csd-$i", ByteBuffer.wrap(bytes))
            }
            setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, VIDEO_LIMIT)
            setInteger(MediaFormat.KEY_PRIORITY, 0)
            if (Build.VERSION.SDK_INT >= 30 && device.lowLatency) setInteger(MediaFormat.KEY_LOW_LATENCY, 1)
        }
        val instance = MediaCodec.createByCodecName(device.name)
        codec = instance
        instance.setCallback(this, handler)
        instance.configure(format, output, null, 0)
        instance.start()
        configuration = unit.config
        if (startupProgress.configured()) {
            clearStartup()
            watchStartup(type)
        }
    }

    fun receive(frame: ReceivedFrame) {
        val output = surface?.takeIf { it.isValid } ?: return
        if (!authorized(frame.coding) || failedType == frame.coding) return
        watchStartup(frame.coding)
        if (BuildConfig.DEBUG) observed++
        startupProgress.received(SystemClock.elapsedRealtime())
        if (BuildConfig.DEBUG) frame.size?.let { lastSize = it }
        val unit = runCatching { frame.checked() }.getOrNull()
        if (unit == null) {
            if (BuildConfig.DEBUG) rejected++
            if (++invalid >= 5) fallback(frame.coding, "invalid_access_units") else lost()
            return
        }
        invalid = 0
        try {
            if (unit.key) {
                if (coding != frame.coding || configuration.size != unit.config.size ||
                    configuration.indices.any { !configuration[it].contentEquals(unit.config[it]) }) {
                    configure(frame.coding, unit, output)
                    if (codec == null) return
                }
                needsKey = false
                pending.clear() // A key picture needs none of those before it.
            } else if (coding != frame.coding || needsKey || pending.size >= VIDEO_QUEUE ||
                (frame.size != null && size != frame.size)) {
                lost()
                return
            }
            pending.addLast(Picture(unit.bytes, frame.degrees))
            feed()
        } catch (_: Exception) { fallback(frame.coding, "configure_or_input") }
    }

    fun lost() { needsKey = true; requestKey() }

    private fun feed() {
        if (!authorized(coding ?: return)) return
        val instance = codec ?: return
        while (pending.isNotEmpty() && free.isNotEmpty()) {
            val picture = pending.removeFirst()
            val index = free.removeFirst()
            val buffer = requireNotNull(instance.getInputBuffer(index))
            buffer.clear()
            buffer.put(picture.bytes)
            val timeUs = maxOf(lastInputTimeUs + 1, System.nanoTime() / 1000)
            instance.queueInputBuffer(index, 0, picture.bytes.size, timeUs, 0)
            lastInputTimeUs = timeUs
            lastQueuedDegrees = picture.degrees
            // A codec can consume a picture without producing output. Bound stale metadata.
            if (inFlightTurns.size >= 64) inFlightTurns.remove(inFlightTurns.keys.first())
            inFlightTurns[timeUs] = picture.degrees
            if (BuildConfig.DEBUG) queued++
            startupProgress.queued(SystemClock.elapsedRealtime())
        }
    }

    override fun onInputBufferAvailable(codec: MediaCodec, index: Int) {
        if (this.codec !== codec) return
        free.addLast(index)
        try { feed() } catch (_: Exception) { coding?.let { fallback(it, "input") } }
    }

    override fun onOutputBufferAvailable(codec: MediaCodec, index: Int, info: MediaCodec.BufferInfo) {
        if (this.codec !== codec) return
        val type = coding ?: return
        try {
            if (!authorized(type)) { codec.releaseOutputBuffer(index, false); return }
            if (info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG != 0 ||
                (info.size == 0 && info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM != 0)) {
                codec.releaseOutputBuffer(index, false)
                return
            }
            // If a codec rewrites timestamps, keep displaying with its newest queued turn.
            val degrees = inFlightTurns.remove(info.presentationTimeUs) ?: lastQueuedDegrees
            codec.releaseOutputBuffer(index, true)
            if (!rendered) {
                rendered = true
                clearStartup()
                progress(type, "first_picture")
            }
            size?.let { show(VideoShape(it.first, it.second, degrees)) }
        } catch (_: Exception) { fallback(type, "output") }
    }
    override fun onOutputFormatChanged(codec: MediaCodec, format: MediaFormat) = Unit
    override fun onError(codec: MediaCodec, error: MediaCodec.CodecException) {
        if (this.codec === codec) coding?.let { fallback(it, "codec_error") }
    }

    private fun progress(type: Coding, event: String) {
        if (!BuildConfig.DEBUG) return
        val dimensions = lastSize?.let { "${it.first}x${it.second}" } ?: "-"
        Log.i("SZChat.Calls", "video rx event=$event codec=${type.tag} size=$dimensions " +
            "software=$software received=$observed rejected=$rejected queued=$queued")
    }

    private fun fallback(type: Coding, reason: String) {
        progress(type, reason)
        reset()
        failedType = type
        if (authorized(type)) failed(type)
    }

    fun reset() {
        clearStartup()
        expected = null
        failedType = null
        observed = 0
        queued = 0
        rejected = 0
        invalid = 0
        lastSize = null
        software = false
        startupProgress = DecoderStartup()
        releaseCodec()
    }

    private fun releaseCodec() {
        free.clear()
        pending.clear()
        inFlightTurns.clear()
        lastInputTimeUs = 0L
        lastQueuedDegrees = 0
        size = null
        needsKey = true
        rendered = false
        configuration = emptyList()
        coding = null
        val old = codec
        codec = null
        runCatching { old?.stop() }
        runCatching { old?.release() }
    }
    fun close() {
        reset()
        surface?.release()
        surface = null
    }
}
