package org.telegram.friends

import java.io.ByteArrayOutputStream
import java.util.Base64
import org.json.JSONObject

/** The largest picture this app takes. What it may send is up to the other side ([VideoPlan.maxBytes]). */
internal const val VIDEO_LIMIT = 524288
internal const val VIDEO_LIMIT_BEFORE = 131072
internal const val INITIAL_RATE = 480
internal enum class Source(val tag: String) { Camera("camera"), Screen("screen"), Off("off") }
internal fun videoSource(tag: String) = when (tag) {
    "camera" -> Source.Camera
    "screen" -> Source.Screen
    else -> Source.Off
}

internal fun rotation(sensor: Int, screen: Int, front: Boolean) =
    Math.floorMod(sensor + if (front) screen else -screen, 360)

internal fun validRotation(value: Int) = value in 0..270 && value % 90 == 0

internal data class CompressedFrame(val data: String, val source: Source, val rotation: Int, val key: Boolean,
    val coding: Coding, val width: Int, val height: Int) {
    val byteCount get() = data.length / 4 * 3 - when {
        data.endsWith("==") -> 2
        data.endsWith("=") -> 1
        else -> 0
    }

    fun put(fields: JSONObject) {
        require(source != Source.Off && validRotation(rotation))
        require(validSize(width, height))
        fields.put("video_codec", coding.tag).put("video_width", width).put("video_height", height).put("video_key", key)
        fields.put("video_kind", source.tag).put("video_rotation", rotation).put("video", data)
    }
}

internal fun compressedBytes(data: String): ByteArray? {
    if (data.isEmpty() || data.length > ((VIDEO_LIMIT + 2) / 3) * 4 || data.length % 4 != 0) return null
    return runCatching { Base64.getDecoder().decode(data) }.getOrNull()?.takeIf { it.size in 5..VIDEO_LIMIT }
}

internal fun List<ByteArray>.annexB(): ByteArray {
    val output = ByteArrayOutputStream()
    forEach { output.write(byteArrayOf(0, 0, 0, 1)); output.write(it) }
    return output.toByteArray()
}

// Android encoders can return either length-prefixed or Annex-B NAL units.
// Only Annex-B is admitted from a peer. Normalize each access unit once.
internal fun nalUnits(bytes: ByteArray, allowLengths: Boolean = false): List<ByteArray> {
    if (bytes.size !in 4..VIDEO_LIMIT) return emptyList()
    val parts = mutableListOf<ByteArray>()
    fun prefix(i: Int): Int {
        if (i + 2 >= bytes.size || bytes[i].toInt() != 0 || bytes[i + 1].toInt() != 0) return 0
        if (bytes[i + 2].toInt() == 1) return 3
        return if (bytes[i + 2].toInt() == 0 && i + 3 < bytes.size && bytes[i + 3].toInt() == 1) 4 else 0
    }
    val annex = prefix(0) != 0
    if (!annex && !allowLengths) return emptyList()
    var at = 0
    while (at < bytes.size) {
        if (parts.size >= 128) return emptyList()
        val start: Int
        if (annex) {
            start = at + prefix(at)
            at = start
            while (at < bytes.size && prefix(at) == 0) at++
        } else {
            if (at + 4 >= bytes.size) return emptyList()
            var len = 0
            repeat(4) { len = (len shl 8) or (bytes[at++].toInt() and 255) }
            if (len !in 1..(bytes.size - at)) return emptyList()
            start = at
            at += len
        }
        if (at <= start || bytes[start] < 0) return emptyList()
        parts.add(bytes.copyOfRange(start, at))
    }
    return parts
}

internal val ByteArray.nalType get() = first().toInt() and 31

internal class ParameterSets {
    private var sps: ByteArray? = null
    private var pps: ByteArray? = null
    fun collect(source: ByteArray): ByteArray? {
        val parts = nalUnits(source, true)
        parts.forEach {
            if (it.nalType == 7) sps = it
            if (it.nalType == 8) pps = it
        }
        val body = parts.filter { it.nalType == 1 || it.nalType == 5 }
        if (body.isEmpty()) return null
        val output = if (body.any { it.nalType == 5 }) {
            listOf(sps ?: return null, pps ?: return null) + body
        } else body
        return output.annexB().takeIf { it.size <= VIDEO_LIMIT }
    }
}

// Limit incoming baseline streams before creating a decoder. Width/height in
// SPS are macroblock dimensions, with optional 4:2:0 crop offsets.
internal fun baselineSize(sps: ByteArray): Pair<Int, Int>? = runCatching {
    require(sps.size in 5..4096 && sps.nalType == 7 && sps[1].toInt() == 66)
    val rbsp = ByteArray(sps.size)
    var length = 0
    for (i in 1 until sps.size) {
        if (i > 2 && sps[i].toInt() == 3 && sps[i-1].toInt() == 0 && sps[i-2].toInt() == 0) continue
        rbsp[length++] = sps[i]
    }
    var bit = 24
    fun next(): Int {
        require(bit < length * 8)
        val index = bit++
        return rbsp[index / 8].toInt() shr (7 - index % 8) and 1
    }
    fun number(): Int {
        var n = 0
        while (next() == 0) { n++; require(n < 24) }
        var value = 1
        repeat(n) { value = (value shl 1) + next() }
        return value - 1
    }
    number()
    number()
    when (number()) {
        0 -> number()
        1 -> { next(); number(); number(); repeat(number().also { require(it <= 255) }) { number() } }
        2 -> Unit
        else -> error("Invalid AVC picture order")
    }
    number()
    next()
    var w = (number() + 1) * 16
    var h = (number() + 1) * 16
    require(w in 16..1920 && h in 16..1920 && w * h <= 1920 * 1088 && next() == 1)
    next()
    if (next() == 1) {
        w -= (number() + number()) * 2
        h -= (number() + number()) * 2
    }
    require(w > 0 && h > 0)
    w to h
}.getOrNull()


// An action for one offer cannot open a replacement stream.
internal class RemoteOffer(
    val source: Source = Source.Off, val viewing: Boolean = false, val publisher: String = "",
) {
    fun update(next: Source, id: String = "") =
        if (next == source && publisher == id) this else RemoteOffer(next, publisher = id)
    fun allow(expected: RemoteOffer, local: Source) =
        if (this === expected && source != Source.Off && (local != Source.Screen || publisher.isNotEmpty()))
            RemoteOffer(source, true, publisher) else this
    fun hide() = if (viewing) RemoteOffer(source, publisher = publisher) else this
}

// Incoming video can open in a visible accepted call. This never starts
// local capture, opens the gallery, or changes a participant selection.
internal fun RemoteOffer.autoView(
    directory: VideoSources, group: Boolean, visible: Boolean, hidden: Boolean, local: Source,
): Boolean {
    if (!visible || hidden || viewing || source == Source.Off || local == Source.Screen) return false
    if (!group) return publisher.isEmpty()
    val sole = directory.available.singleOrNull { it.kind == source } ?: return false
    return directory.focus.isEmpty() && directory.selected == sole && publisher == sole.id
}

internal const val STALE_VIDEO_MS = 3000L
