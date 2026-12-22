package org.telegram.friends

import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaCodecList
import android.media.MediaFormat
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.SystemClock
import android.util.Size
import android.view.Surface
import java.nio.ByteBuffer
import java.util.Base64
import kotlin.math.abs

internal data class VideoShape(val width: Int, val height: Int, val degrees: Int)
internal data class CodecRef(val name: String, val profile: Int, val lowLatency: Boolean,
                             val caps: MediaCodecInfo.VideoCapabilities, val roi: Boolean = false,
                             val software: Boolean = false)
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
                if (device.isSoftwareOnly && (coding != Coding.AVC || isNotEmpty())) continue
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
    return CodecHardware(candidates(true), candidates(false))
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

    fun start(spec: EncoderFormat, kbps: Int, fps: Int, allowHints: Boolean = false): Surface {
        this.spec = spec
        assembler = FrameAssembler(spec.coding)
        val format = MediaFormat.createVideoFormat(spec.coding.mime, spec.size.width, spec.size.height).apply {
            if (Build.VERSION.SDK_INT >= 35 && allowHints && source == Source.Camera && spec.device.roi) {
                hints = true
                setFeatureEnabled(MediaCodecInfo.CodecCapabilities.FEATURE_Roi, true)
            }
            setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface)
            setInteger(MediaFormat.KEY_PROFILE, spec.device.profile)
            setInteger(MediaFormat.KEY_BIT_RATE, kbps * 1000)
            setInteger(MediaFormat.KEY_FRAME_RATE, fps)
            setFloat(MediaFormat.KEY_MAX_FPS_TO_ENCODER, fps.toFloat())
            setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, 2)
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
        codec?.setParameters(Bundle().apply { putInt(MediaCodec.PARAMETER_KEY_VIDEO_BITRATE, kbps * 1000) })
    }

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
    private var pending: ByteArray? = null
    private var needsKey = true
    private var size: Pair<Int, Int>? = null
    private var rotation = 0
    private var rendered = false
    private var invalid = 0

    fun attach(next: Surface?, initial: ReceivedFrame? = null) {
        close()
        surface = next
        if (next != null) {
            if (initial?.key == true && authorized(initial.coding)) receive(initial)
            else requestKey()
        }
    }

    private fun configure(type: Coding, unit: AccessUnit, output: Surface) {
        reset()
        val (width, height) = requireNotNull(unit.size)
        val device = requireNotNull(devices[type])
        check(device.caps.isSizeSupported(width, height))
        size = width to height
        coding = type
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
        handler.postDelayed({ if (codec === instance && !rendered && authorized(type)) fallback(type) }, 3000)
    }

    fun receive(frame: ReceivedFrame) {
        val output = surface?.takeIf { it.isValid } ?: return
        if (!authorized(frame.coding)) return
        val unit = runCatching { frame.checked() }.getOrNull()
        if (unit == null) {
            if (++invalid >= 5) fallback(frame.coding) else lost()
            return
        }
        invalid = 0
        try {
            if (unit.key) {
                if (coding != frame.coding || configuration.size != unit.config.size ||
                    configuration.indices.any { !configuration[it].contentEquals(unit.config[it]) }) {
                    configure(frame.coding, unit, output)
                }
                needsKey = false
            } else if (coding != frame.coding || needsKey || pending != null ||
                (frame.size != null && size != frame.size)) {
                lost()
                return
            }
            rotation = frame.degrees
            pending = unit.bytes
            feed()
        } catch (_: Exception) { fallback(frame.coding) }
    }

    fun lost() { needsKey = true; requestKey() }

    private fun feed() {
        if (!authorized(coding ?: return)) return
        val bytes = pending ?: return
        val instance = codec ?: return
        val index = free.removeFirstOrNull() ?: return
        pending = null
        val buffer = requireNotNull(instance.getInputBuffer(index))
        buffer.clear()
        buffer.put(bytes)
        instance.queueInputBuffer(index, 0, bytes.size, System.nanoTime() / 1000, 0)
    }

    override fun onInputBufferAvailable(codec: MediaCodec, index: Int) {
        if (this.codec !== codec) return
        free.addLast(index)
        try { feed() } catch (_: Exception) { coding?.let(::fallback) }
    }

    override fun onOutputBufferAvailable(codec: MediaCodec, index: Int, info: MediaCodec.BufferInfo) {
        if (this.codec !== codec) return
        val type = coding ?: return
        try {
            if (!authorized(type)) { codec.releaseOutputBuffer(index, false); return }
            codec.releaseOutputBuffer(index, true)
            rendered = true
            size?.let { show(VideoShape(it.first, it.second, rotation)) }
        } catch (_: Exception) { fallback(type) }
    }
    override fun onOutputFormatChanged(codec: MediaCodec, format: MediaFormat) = Unit
    override fun onError(codec: MediaCodec, error: MediaCodec.CodecException) {
        if (this.codec === codec) coding?.let(::fallback)
    }

    private fun fallback(type: Coding) {
        reset()
        if (authorized(type)) failed(type)
    }

    fun reset() {
        free.clear()
        pending = null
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
