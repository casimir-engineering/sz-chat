package org.telegram.friends

import org.json.JSONObject
import kotlin.math.roundToInt

internal data class VideoTier(
    val rate: Int, val cameraFps: Int, val screenFps: Int, val cameraPixels: Int,
    val screenPixels: Int, val chromaLoss: Float, val smoothing: Float, val faceBias: Int,
)

private val tiers = listOf(
    VideoTier(96,   6,  2, 320 * 240, 540000, .89f, .95f, 5),
    VideoTier(160,  8,  3, 960 * 540, 1024000, .78f, .86f, 5),
    VideoTier(256, 10,  5, 960 * 540, 1024000, .56f, .71f, 4),
    VideoTier(360, 12,  6, 960 * 540, 1024000, .48f, .62f, 4),
    VideoTier(480, 15,  8, 960 * 540, 1024000, .39f, .53f, 3),
    VideoTier(720, 24, 15, 1280 * 720, 1920 * 1080, .25f, .32f, 2),
    VideoTier(1000, 24, 15, 1280 * 720, 1920 * 1080, .12f, 0f, 0),
    VideoTier(1600, 24, 15, 1280 * 720, 1920 * 1080, 0f, 0f, 0),
    VideoTier(2400, 24, 18, 1600 * 900, 1920 * 1080, 0f, 0f, 0),
    VideoTier(3200, 30, 24, 1920 * 1080, 1920 * 1080, 0f, 0f, 0),
)
internal fun videoTier(kbps: Int) = tiers.lastOrNull { it.rate <= kbps } ?: tiers.first()
internal fun frameRate(source: Source, kbps: Int) = when (source) {
    Source.Camera -> videoTier(kbps).cameraFps
    Source.Screen -> videoTier(kbps).screenFps
    Source.Off -> 0
}
internal fun screenPixelBudget(kbps: Int) = videoTier(kbps).screenPixels

internal data class VideoPlan(
    val kbps: Int = INITIAL_RATE, val paused: Boolean = false,
    val probing: Boolean = false, val stream: Boolean = false,
) {
    companion object {
        fun read(fields: JSONObject): VideoPlan {
            val transport = fields.string("transport")
            val probe = fields.optBoolean("video_probing")
            val rate = fields.optInt("video_kbps", INITIAL_RATE)
            val stream = transport == "tcp" || transport == "ice" || transport == "bluetooth" ||
                (transport == "mixed" && rate <= 480)
            val ceiling = if (transport == "bluetooth") 256 else if (stream) 480 else 3200
            return VideoPlan(if (probe) 96 else rate.coerceIn(96, ceiling),
                fields.optBoolean("video_paused") && !probe, probe, stream)
        }
    }
}

// Bitrate, filtering and pacing update in place. Reopen Camera2 and the
// codec only after a change to the capture profile has persisted.
internal class CaptureChanges(private val source: Source) {
    private var started = 0L
    private var pendingSince = 0L
    private var reduction: Boolean? = null

    fun configured(now: Long) {
        started = now
        reduction = null
    }

    fun due(now: Long, current: VideoPlan, next: VideoPlan, filtered: Boolean, roi: Boolean): Boolean {
        val old = videoTier(current.kbps)
        val new = videoTier(next.kbps)
        val oldFps = frameRate(source, current.kbps)
        val newFps = frameRate(source, next.kbps)
        val sizeChanged = if (source == Source.Camera) old.cameraPixels != new.cameraPixels
            else old.screenPixels != new.screenPixels
        val needsRestart = current.stream != next.stream || current.probing != next.probing || sizeChanged ||
            newFps > oldFps || (newFps < oldFps && !filtered) ||
            (old.chromaLoss > 0f) != (new.chromaLoss > 0f) ||
            (source == Source.Camera && roi && old.faceBias == 0 && new.faceBias > 0)
        if (!needsRestart) {
            reduction = null
            return false
        }
        val reducing = next.kbps < current.kbps || (next.stream && !current.stream)
        if (reduction != reducing) {
            pendingSince = now
            reduction = reducing
        }
        return if (reducing) now - started >= 2500 && now - pendingSince >= 1000
            else now - started >= 3500 && now - pendingSince >= 2000
    }
}

// One frame slot per publisher. A congestion pause invalidates both the
// queued frame and any unconsumed work from its encoder generation.
internal class OutgoingFrames(initial: VideoPlan) {
    private var waiting = initial.paused
    private var epoch = 0L
    private var pending: CompressedFrame? = null
    private var requireKey = true
    @Synchronized fun block(): Long {
        waiting = true
        pending = null
        requireKey = true
        return ++epoch
    }
    @Synchronized fun resume(key: Long) {
        if (key == epoch) waiting = false
    }
    @Synchronized fun put(frame: CompressedFrame): Boolean {
        if (waiting) return true
        if (!frame.key && (requireKey || pending != null)) return false
        pending = frame
        requireKey = false
        return true
    }
    @Synchronized fun take() = pending.also { pending = null }
}

internal class FilterStrength {
    private var last = -1L
    var chroma = 0f
        private set
    var smoothing = 0f
        private set
    fun sample(now: Long, tier: VideoTier) {
        val step = if (last < 0 || tier.chromaLoss == 0f) 1f else ((now - last) / 380f).coerceIn(0f, 1f)
        fun change(value: Float, target: Float) = value + (target - value).coerceIn(-step, step)
        chroma = change(chroma, tier.chromaLoss)
        smoothing = if (tier.smoothing == 0f) 0f else change(smoothing, tier.smoothing)
        last = now
    }
}

internal fun faceOffsets(masks: List<FaceMask>, sizeX: Int, sizeY: Int, bias: Int): String {
    val regions = if (bias <= 0) emptyList() else masks.filter { it.weight * bias >= .5f }
        .sortedByDescending { it.rx * it.ry * it.weight }.map {
            fun edge(center: Float, radius: Float, size: Int) =
                ((center + radius * .74f) * size).roundToInt().coerceIn(0, size)
            val l = edge(it.x, -it.rx, sizeX)
            val t = edge(it.y, -it.ry, sizeY)
            val r = edge(it.x, it.rx, sizeX)
            val b = edge(it.y, it.ry, sizeY)
            "$t,$l-$b,$r=-${(it.weight * bias).roundToInt()}"
        }
    // The encoder retains offsets. Explicitly restore a neutral full frame.
    return if (regions.isEmpty()) "0,0-$sizeY,$sizeX=0" else regions.joinToString(";")
}
