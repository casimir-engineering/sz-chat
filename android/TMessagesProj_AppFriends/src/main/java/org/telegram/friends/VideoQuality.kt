package org.telegram.friends

import org.json.JSONObject
import kotlin.math.roundToInt

internal data class VideoTier(
    val rate: Int, val cameraFps: Int, val screenFps: Int, val cameraPixels: Int,
    val screenPixels: Int, val chromaLoss: Float, val smoothing: Float, val faceBias: Int,
)

private val tiers = listOf(
    VideoTier(32,   2,  1, 192 * 144, 320 * 184, .94f, .98f, 0),
    VideoTier(48,   3,  1, 320 * 240, 448 * 256, .91f, .96f, 0),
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
/** What a home line carries well at 1080p. The library names the rate for each call. */
private const val MAX_RATE = 8000
internal fun videoTier(kbps: Int) = tiers.lastOrNull { it.rate <= kbps } ?: tiers.first()
internal fun frameRate(source: Source, kbps: Int) = when (source) {
    Source.Camera -> videoTier(kbps).cameraFps
    Source.Screen -> videoTier(kbps).screenFps
    Source.Off -> 0
}
internal fun screenPixelBudget(kbps: Int) = videoTier(kbps).screenPixels

private val bluetoothTiers = listOf(
    VideoTier(12, 2, 1, 128 * 96, 192 * 112, .92f, .95f, 0),
    VideoTier(24, 2, 1, 320 * 240, 240 * 136, .89f, .88f, 0),
    VideoTier(48, 4, 2, 320 * 240, 320 * 184, .84f, .84f, 0),
    VideoTier(96, 5, 2, 320 * 240, 384 * 216, .76f, .76f, 0),
    VideoTier(160, 6, 3, 320 * 240, 480 * 272, .66f, .66f, 0),
    VideoTier(256, 8, 4, 320 * 240, 640 * 360, .56f, .56f, 0),
)
private val bluetoothFrameLimits = listOf(2240, 3360, 5040, 7840, 11200, 15680)

internal data class VideoPlan(
    val kbps: Int = INITIAL_RATE, val paused: Boolean = false,
    val probing: Boolean = false, val stream: Boolean = false,
    val bluetooth: Boolean = false, val frameBytes: Int = VIDEO_LIMIT_BEFORE,
    /** The largest picture that goes now. It changes with the way a call takes. */
    val maxBytes: Int = VIDEO_LIMIT_BEFORE,
) {
    // The IP limits fit two or three datagrams. Keep the Bluetooth-only
    // protocol field separate so an IP probe never changes transport.
    val constrained get() = bluetooth || kbps < 96
    val pictureLimit get() = when {
        bluetooth -> frameBytes
        kbps < 48 -> 2200
        kbps < 96 -> 3300
        else -> maxBytes
    }
    fun needsKeyAfter(previous: VideoPlan) =
        previous.bluetooth != bluetooth || previous.paused != paused ||
            (!previous.probing && probing) || pictureLimit < previous.pictureLimit

    val tier get() = if (bluetooth) bluetoothTiers.lastOrNull { it.rate <= kbps } ?: bluetoothTiers.first()
        else videoTier(kbps)

    fun fps(source: Source) = when (source) {
        Source.Camera -> tier.cameraFps
        Source.Screen -> tier.screenFps
        Source.Off -> 0
    }

    companion object {
        fun read(fields: JSONObject): VideoPlan {
            val transport = fields.string("transport")
            val probe = fields.optBoolean("video_probing")
            val rate = fields.optInt("video_kbps", INITIAL_RATE)
            val paused = fields.optBoolean("video_paused") && !probe
            val advertised = fields.optInt("video_frame_bytes")
            if (transport == "bluetooth" || fields.string("route") == "bluetooth" || advertised > 0) {
                val index = if (probe || advertised <= 0) 0
                    else bluetoothTiers.indexOfLast { it.rate <= rate }.coerceAtLeast(0)
                val limit = bluetoothFrameLimits[index]
                return VideoPlan(bluetoothTiers[index].rate, paused, probe, stream = true, bluetooth = true,
                    frameBytes = if (advertised > 0) minOf(advertised, limit) else limit)
            }
            // The library names the right rate for each way. Slow ones keep the smaller picture.
            val stream = transport in setOf("tcp", "ice", "mixed") && rate <= 480
            return VideoPlan(if (probe) 32 else rate.coerceIn(32, MAX_RATE),
                paused, probe, stream,
                maxBytes = fields.optInt("video_max_bytes", VIDEO_LIMIT_BEFORE).coerceIn(4096, VIDEO_LIMIT))
        }
    }
}

internal class VideoFrameBudget {
    var reductions = 0
        private set
    var rateReductions = 0
        private set
    private var oversize = 0

    fun reset() {
        reductions = 0
        rateReductions = 0
        oversize = 0
    }

    fun accepted() { oversize = 0 }

    fun rejected(keepSize: Boolean = false): Boolean {
        if (reductions == 3 || ++oversize < 2) return false
        oversize = 0
        if (keepSize && rateReductions < 2) {
            rateReductions++
            return false
        }
        reductions++
        return true
    }

    fun payloadKbps(plan: VideoPlan, source: Source) = when {
        !plan.constrained -> plan.kbps
        !plan.bluetooth -> (plan.kbps * 3 / 4 * (4 - rateReductions - reductions) / 4).coerceAtLeast(6)
        source == Source.Camera -> cameraKbps(plan.kbps)
        else -> (plan.kbps * (4 - reductions) / 4).coerceAtLeast(6)
    }

    fun cameraKbps(kbps: Int) = (kbps * 2 / 3 * (4 - rateReductions - reductions) / 4).coerceAtLeast(6)
}

// Bitrate, filtering and pacing update in place. Reopen Camera2 and the
// codec only after a change to the capture profile has persisted.
internal class CaptureChanges(private val source: Source) {
    private var started = 0L
    private var pendingSince = 0L
    private var reduction: Boolean? = null
    private var promotionPixels = 0

    fun configured(now: Long) {
        started = now
        reduction = null
    }

    fun due(now: Long, current: VideoPlan, next: VideoPlan, filtered: Boolean, roi: Boolean): Boolean {
        val old = current.tier
        val new = next.tier
        val oldFps = current.fps(source)
        val newFps = next.fps(source)
        val sizeChanged = if (source == Source.Camera) old.cameraPixels != new.cameraPixels
            else old.screenPixels != new.screenPixels
        val needsRestart = current.stream != next.stream || current.bluetooth != next.bluetooth ||
            current.constrained != next.constrained || sizeChanged ||
            newFps > oldFps || (newFps < oldFps && !filtered) ||
            // At zero loss the shader is a pass-through. Keep the camera
            // running when only the color treatment changes.
            (!filtered && old.chromaLoss == 0f && new.chromaLoss > 0f) ||
            (source == Source.Camera && roi && old.faceBias == 0 && new.faceBias > 0)
        if (!needsRestart) {
            reduction = null
            return false
        }
        val reducing = next.kbps < current.kbps || (next.stream && !current.stream)
        // A brief HD peak after sustained low-resolution improvements
        // still needs its own clean interval before reopening Camera2.
        val pixels = if (source == Source.Camera) new.cameraPixels else new.screenPixels
        if (reduction != reducing || !reducing && pixels != promotionPixels) {
            promotionPixels = pixels
            pendingSince = now
            reduction = reducing
        }
        return if (reducing) now - started >= 2500 && now - pendingSince >= 1000
            else now - started >= 3500 && now - pendingSince >= 2000
    }
}

// One frame slot per publisher. A congestion pause invalidates both the
// queued frame and any unconsumed work from its encoder generation.
/** Keeps key pictures under the size that goes: a lower rate at once, then a smaller picture; up again step by step. */
internal class PictureSizeLimit {
    var kbps = Int.MAX_VALUE
        private set
    /** How often the picture was halved. */
    var halvings = 0
        private set
    private var sizeWait = SIZE_WAIT
    private var grown = false
    private var changed = 0L
    private var wait = FIRST_WAIT
    private var raised = false

    fun pixels(wanted: Int) = wanted shr halvings

    fun reset() { kbps = Int.MAX_VALUE; halvings = 0; wait = FIRST_WAIT; raised = false; sizeWait = SIZE_WAIT; grown = false }

    /** Whether the picture has to be smaller too. */
    fun exceeded(now: Long, rate: Int, wanted: Int, bytes: Int, largest: Int): Boolean {
        // The larger picture does not fit yet: back to the one that did, at once.
        if (grown && now - changed < SIZE_WAIT) {
            grown = false
            halvings++
            sizeWait = (sizeWait * 2).coerceAtMost(LONGEST_SIZE_WAIT)
            changed = now
            return true
        }
        grown = false
        val fits = (rate * 0.85 * largest / bytes).toInt()
        // The encoder needs a moment to follow a lower rate.
        if (kbps != Int.MAX_VALUE && !raised && now - changed < SETTLES) return false
        // Too large again after a step up: the scene is still as detailed, so try less often.
        if (raised) wait = (wait * 2).coerceAtMost(LONGEST_WAIT)
        val lowest = (wanted / 4).coerceIn(96, 480)
        val smaller = rate <= lowest && halvings < 3
        if (smaller) halvings++
        kbps = minOf(fits, rate * 3 / 4).coerceAtLeast(lowest)
        raised = false
        changed = now
        return smaller
    }

    /** Whether the rate or the picture grew: first the rate, then the picture, one step at a time. */
    fun relaxed(now: Long, wanted: Int): Boolean {
        if (kbps == Int.MAX_VALUE) {
            if (halvings == 0 || now - changed < sizeWait) return false
            halvings--
            grown = true
            changed = now
            return true
        }
        if (now - changed < wait) return false
        changed = now
        kbps = kbps * 5 / 4
        raised = true
        if (kbps >= wanted) kbps = Int.MAX_VALUE
        return true
    }

    private companion object {
        const val SETTLES = 500L
        const val FIRST_WAIT = 5_000L
        const val LONGEST_WAIT = 40_000L
        const val SIZE_WAIT = 10_000L
        const val LONGEST_SIZE_WAIT = 80_000L
    }
}

internal class OutgoingFrames(initial: VideoPlan) {
    private var waiting = initial.paused
    private var epoch = 0L
    // Each picture needs the one before it, so those that a slow call can't take yet wait in order.
    // On a slow line every picture is late already: only one waits there.
    private val pending = ArrayDeque<CompressedFrame>()
    private var limit = if (initial.constrained) 1 else 4
    private var requireKey = true
    @Synchronized fun block(): Long {
        waiting = true
        pending.clear()
        requireKey = true
        return ++epoch
    }
    @Synchronized fun resume(key: Long) {
        if (key == epoch) waiting = false
    }
    @Synchronized fun put(frame: CompressedFrame): Boolean {
        if (waiting) return true
        if (!frame.key && (requireKey || pending.size >= limit)) { requireKey = true; return false }
        if (frame.key) pending.clear()
        pending.addLast(frame)
        requireKey = false
        return true
    }
    @Synchronized fun limit(plan: VideoPlan) { limit = if (plan.constrained) 1 else 4 }
    /** The next picture, if it is still [usable]. If it isn't, those after it aren't either. */
    @Synchronized fun take(usable: (CompressedFrame) -> Boolean = { true }): CompressedFrame? {
        val next = pending.removeFirstOrNull() ?: return null
        if (usable(next)) return next
        pending.clear()
        requireKey = true
        return null
    }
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
