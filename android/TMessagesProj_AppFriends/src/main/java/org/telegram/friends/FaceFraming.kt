package org.telegram.friends

import kotlin.math.abs
import kotlin.math.max

// Sensor-normalized coordinates. Track only a smooth crop, never a person,
// identity or frame. Multiple faces widen the crop instead of choosing one.
internal data class FaceBox(val left: Float, val top: Float, val right: Float, val bottom: Float)
internal data class Framing(val x: Float = .5f, val y: Float = .5f, val span: Float = 1f)

internal class FaceFraming(maxZoom: Float) {
    private val minimum = 1f / maxZoom.coerceIn(1f, 1.5f)
    private var current = Framing()
    private var lastSeen = -10000L
    private var lastSample = -10000L

    fun sample(now: Long, faces: List<FaceBox>): Framing? {
        if (now - lastSample < 200) return null
        lastSample = now
        val valid = faces.filter { it.left >= 0f && it.top >= 0f && it.right <= 1f && it.bottom <= 1f &&
            it.left < it.right && it.top < it.bottom }
        val target = if (valid.isNotEmpty()) {
            lastSeen = now
            val left = valid.minOf { it.left }
            val top = valid.minOf { it.top }
            val right = valid.maxOf { it.right }
            val bottom = valid.maxOf { it.bottom }
            // Reserve space around hair and shoulders. No abrupt shifts during brief detection losses.
            val span = max((right - left) * 1.8f, (bottom - top) * 2.1f).coerceIn(minimum, 1f)
            val margin = span / 2f
            Framing(((left + right) / 2f).coerceIn(margin, 1f - margin),
                ((top + bottom) / 2f).coerceIn(margin, 1f - margin), span)
        } else {
            if (now - lastSeen < 1100L) return null
            Framing()
        }
        fun step(from: Float, to: Float): Float {
            val gap = to - from
            if (abs(gap) < .012f) return if (valid.isEmpty()) to else from
            return from + (gap * .26f).coerceIn(-.035f, .035f)
        }
        val span = step(current.span, target.span)
        val bound = span / 2f
        val updated = Framing(step(current.x, target.x).coerceIn(bound, 1f - bound),
            step(current.y, target.y).coerceIn(bound, 1f - bound), span)
        if (updated == current) return null
        current = updated
        return updated
    }
}

// Top-left coordinates in the encoded image, before display rotation or
// mirroring. Camera2 scales the largest centered crop of the sensor region
// that matches the output aspect ratio.
internal data class FaceMask(val x: Float, val y: Float, val rx: Float, val ry: Float, val weight: Float)

internal fun FaceBox.project(crop: FaceBox, sensorAspect: Float, outputAspect: Float): FaceBox? {
    val width = crop.right - crop.left
    val height = crop.bottom - crop.top
    if (width <= 0f || height <= 0f || sensorAspect <= 0f || outputAspect <= 0f) return null
    val w = minOf(width, height * outputAspect / sensorAspect)
    val h = minOf(height, width * sensorAspect / outputAspect)
    val x = crop.left + (width - w) * .5f
    val y = crop.top + (height - h) * .5f
    fun horizontal(v: Float) = ((v - x) / w).coerceIn(0f, 1f)
    fun vertical(v: Float) = ((v - y) / h).coerceIn(0f, 1f)
    return FaceBox(horizontal(left), vertical(top), horizontal(right), vertical(bottom))
        .takeIf { it.right - it.left >= .015f && it.bottom - it.top >= .015f }
}

// Anonymous geometry only. Match nearby boxes across samples so camera
// ordering changes don't sweep the mask across the frame. Smooth over
// missed detections and discard the geometry after a second.
internal class FaceMasks {
    private class Patch(var mask: FaceMask, var seen: Long, var sampled: Long) {
        fun sample(now: Long) {
            val rise = (minOf(seen + 300, now) - sampled).coerceAtLeast(0L) / 270f
            val fall = (now - maxOf(seen + 300, sampled)).coerceAtLeast(0L) / 700f
            mask = mask.copy(weight = ((mask.weight + rise).coerceAtMost(1f) - fall).coerceAtLeast(0f))
            sampled = now
        }
    }

    private val patches = mutableListOf<Patch>()

    fun sample(now: Long): List<FaceMask> {
        if (patches.isEmpty()) return emptyList()
        patches.removeAll { now - it.seen >= 1000 }
        return patches.map { it.sample(now); it.mask }
    }

    fun update(now: Long, faces: List<FaceBox>) {
        sample(now)
        val available = patches.toMutableList()
        val candidates = faces.filter { it.left >= 0 && it.top >= 0 && it.right <= 1 && it.bottom <= 1 &&
            it.left < it.right && it.top < it.bottom }.sortedByDescending { (it.right - it.left) * (it.bottom - it.top) }
        // When more than four faces are visible, avoid softening anyone.
        val targets = if (candidates.size > 4) listOf(FaceMask(.5f, .5f, 1.1f, 1.1f, 0f))
        else candidates.map {
            FaceMask((it.left + it.right) * .5f, (it.top + it.bottom) * .5f,
                max(.05f, it.right - it.left), max(.05f, it.bottom - it.top), 0f)
        }
        for (target in targets) {
            fun distance(item: Patch) = abs(target.x - item.mask.x) + abs(target.y - item.mask.y) +
                .25f * (abs(target.rx - item.mask.rx) + abs(target.ry - item.mask.ry))
            val found = available.minByOrNull(::distance)
            if (found == null || distance(found) > .32f) {
                if (patches.size == 4) {
                    val retired = available.minByOrNull { it.seen } ?: break
                    available.remove(retired)
                    patches.remove(retired)
                }
                patches += Patch(target, now, now)
            } else {
                available.remove(found)
                val from = found.mask
                fun step(a: Float, b: Float) = a + (b - a) * .68f
                found.mask = FaceMask(step(from.x, target.x), step(from.y, target.y),
                    step(from.rx, target.rx), step(from.ry, target.ry), from.weight)
                found.seen = now
            }
        }
    }
}
