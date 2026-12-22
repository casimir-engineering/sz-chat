package org.telegram.friends

import java.io.ByteArrayOutputStream
import org.json.JSONArray
import org.json.JSONObject

internal enum class Coding(val tag: String, val mime: String) {
    AV1("av1", "video/av01"), HEVC("hevc", "video/hevc"), AVC("avc", "video/avc");
    companion object {
        fun parse(tag: String) = entries.firstOrNull { it.tag == tag }
    }
}

internal data class CodecSupport(val send: Set<Coding>, val receive: Set<Coding>) {
    fun advertise(fields: JSONObject) {
        fields.put("video_ready", send.isNotEmpty() || receive.isNotEmpty())
        fields.put("video_encoders", JSONArray(Coding.entries.filter { it in send }.map { it.tag }))
        fields.put("video_decoders", JSONArray(Coding.entries.filter { it in receive }.map { it.tag }))
    }

    fun failed(codec: Coding, encoder: Boolean) =
        if (encoder) copy(send = send - codec) else copy(receive = receive - codec)

    // A response already in flight when a codec failed can still select
    // that codec. Don't tear down capture before the reduced list reaches Rust.
    fun stale(fields: JSONObject, current: Coding?, encoder: Boolean): Boolean {
        if (current == null || !fields.optBoolean("video_ready")) return false
        val allowed = if (encoder) send else receive
        return current !in allowed && fields.string(if (encoder) "video_send_codec" else "video_receive_codec") == current.tag
    }

    fun selected(fields: JSONObject, encoder: Boolean): Coding? {
        if (!fields.optBoolean("video_ready")) return null
        val name = if (encoder) "video_send_codec" else "video_receive_codec"
        val selected = if (fields.has(name)) Coding.parse(fields.string(name)) else Coding.AVC
        return selected?.takeIf { it in (if (encoder) send else receive) }
    }
}

internal fun validSize(w: Int, h: Int) =
    w in 16..1920 && h in 16..1920 && minOf(w, h) <= 1080 && w % 2 == 0 && h % 2 == 0

// The peer's dimensions are independent of our upload budget. Some
// Qualcomm decoders buffer many frames even with low-latency requested.
// Only prefer software for small pictures validated from the bitstream.
internal fun preferSmallDecoder(name: String, width: Int, height: Int) =
    (name.startsWith("c2.qti.") || name.startsWith("OMX.qcom.", ignoreCase = true)) &&
        maxOf(width, height) <= 480 && minOf(width, height) <= 240

internal fun <T> selectVideoDecoder(
    width: Int, height: Int, preferred: T, software: List<T>,
    preferSoftware: Boolean = false, supports: (T) -> Boolean,
): T? {
    if (!validSize(width, height)) return null
    val hardware = preferred.takeIf(supports)
    if (hardware != null && !preferSoftware) return hardware
    // These low-rate pictures fit the CPU budget of an Android software decoder.
    val longest = if (preferSoftware) 480 else 320
    if (maxOf(width, height) > longest || minOf(width, height) > 240) return hardware
    return software.firstOrNull(supports) ?: hardware
}

internal data class AccessUnit(
    val bytes: ByteArray, val key: Boolean, val config: List<ByteArray> = emptyList(),
    val size: Pair<Int, Int>? = null,
)

// Bounds-check fields used to select a decoder. Never allocate surfaces from
// the dimensions in JSON alone. Only progressive, 8-bit 4:2:0 streams.
private class Bits(val bytes: ByteArray) {
    private var at = 0
    fun read(n: Int): Int {
        require(n in 0..24 && at + n <= bytes.size * 8)
        var value = 0
        repeat(n) {
            val p = at++
            value = (value shl 1) or (bytes[p / 8].toInt() shr (7 - p % 8) and 1)
        }
        return value
    }
    fun skip(n: Int) { at += n; require(at <= bytes.size * 8) }
    fun number(): Int {
        var n = 0
        while (read(1) == 0) require(++n < 20)
        return (1 shl n) - 1 + read(n)
    }
}

private fun hevcSize(sps: ByteArray): Pair<Int, Int> {
    require(sps.size in 15..4096)
    val unescaped = ByteArrayOutputStream()
    for (i in 2 until sps.size) {
        if (i >= 4 && sps[i].toInt() == 3 && sps[i - 1].toInt() == 0 && sps[i - 2].toInt() == 0) continue
        unescaped.write(sps[i].toInt())
    }
    with(Bits(unescaped.toByteArray())) {
        skip(4)
        val layers = read(3)
        skip(1 + 3)
        require(read(5) == 1)
        skip(32 + 48 + 8)
        val extra = List(layers) { read(2) }
        if (layers > 0) skip((8 - layers) * 2)
        extra.forEach { if (it and 2 != 0) skip(88); if (it and 1 != 0) skip(8) }
        require(number() < 16 && number() == 1)
        var w = number()
        var h = number()
        require(maxOf(w, h) <= 1920 && minOf(w, h) <= 1088)
        if (read(1) != 0) {
            w -= (number() + number()) * 2
            h -= (number() + number()) * 2
        }
        require(number() == 0 && number() == 0 && validSize(w, h))
        return w to h
    }
}

private val ByteArray.hevcType get() = (first().toInt() shr 1) and 63

private data class Obu(val type: Int, val raw: ByteArray, val payload: ByteArray)

// AV1 low-overhead OBUs. No unsized, truncated, unknown or unbounded units.
private fun obus(bytes: ByteArray): List<Obu> {
    require(bytes.size in 1..VIDEO_LIMIT)
    var at = 0
    fun next(): Int { require(at < bytes.size); return bytes[at++].toInt() and 255 }
    val result = mutableListOf<Obu>()
    while (at < bytes.size) {
        val start = at
        val head = next()
        require(head and 0x83 == 2 && result.size < 128)
        val type = head shr 3 and 15
        require(type in 1..8 || type == 15)
        if (head and 4 != 0) require(next() and 7 == 0)
        var length = 0
        var shift = 0
        while (true) {
            val value = next()
            length = length or ((value and 127) shl shift)
            if (value < 128) break
            shift += 7
            require(shift <= 14)
        }
        require(length <= bytes.size - at && (length != 0 || type == 2 || type == 15))
        val end = at + length
        result += Obu(type, bytes.copyOfRange(start, end), bytes.copyOfRange(at, end))
        at = end
    }
    return result
}

private fun av1Size(sequence: ByteArray): Pair<Int, Int> = with(Bits(sequence)) {
    require(sequence.size <= 4096 && read(3) == 0)
    skip(1)
    require(read(1) == 0) // reduced still-picture headers are not call video
    var delayBits = 0
    if (read(1) != 0) {
        skip(64)
        if (read(1) == 1) number()
        if (read(1) == 1) { delayBits = read(5) + 1; skip(42) }
    }
    val displayDelay = read(1) == 1
    repeat(read(5) + 1) {
        skip(12)
        if (read(5) > 7) skip(1)
        if (delayBits != 0 && read(1) == 1) skip(delayBits * 2 + 1)
        if (displayDelay && read(1) == 1) skip(4)
    }
    val wb = read(4) + 1
    val hb = read(4) + 1
    val width = read(wb) + 1
    val height = read(hb) + 1
    require(validSize(width, height))
    if (read(1) != 0) skip(7)
    skip(3 + 4)
    val order = read(1) != 0
    if (order) skip(2)
    val screenTools = read(1) != 0 || read(1) != 0
    if (screenTools && read(1) == 0) skip(1)
    if (order) skip(3)
    skip(3)
    require(read(1) == 0) // high_bitdepth
    width to height
}

private fun frameObu(parts: List<Obu>): Obu? {
    val headers = parts.filter { it.type == 3 || it.type == 6 }
    if (headers.isEmpty()) return null
    val frame = headers.single()
    require(frame.type == 6 || parts.any { it.type == 4 })
    return frame
}

private fun Obu.isKey() = payload.first().toInt() and 0xf0 == 0x10

internal fun accessUnit(coding: Coding, data: ByteArray): AccessUnit {
    require(data.size in 5..VIDEO_LIMIT)
    if (coding == Coding.AV1) {
        val parts = obus(data)
        val frame = requireNotNull(frameObu(parts))
        val sequences = parts.filter { it.type == 1 }
        if (!frame.isKey()) {
            require(sequences.isEmpty())
            return AccessUnit(data, false)
        }
        require(sequences.size == 1)
        val sequence = sequences.single()
        require(parts.indexOf(sequence) < parts.indexOf(frame))
        return AccessUnit(data, true, listOf(sequence.raw), av1Size(sequence.payload))
    }
    val units = nalUnits(data)
    val hevc = coding == Coding.HEVC
    val types = units.map {
        require(it.size >= if (hevc) 3 else 2)
        if (hevc) {
            require(it[1].toInt() and 7 != 0)
            it.hevcType
        } else it.nalType
    }
    val configTypes = if (hevc) listOf(32, 33, 34) else listOf(7, 8)
    val allowed = if (hevc) setOf(35, 38, 39, 40) else setOf(6, 9, 12)
    val idr = if (hevc) 19..20 else 5..5
    val delta = if (hevc) 0..9 else 1..1
    require(types.all { it in idr || it in delta || it in configTypes || it in allowed })
    if (types.none { it in idr }) {
        require(types.any { it in delta } && types.none { it in configTypes })
        return AccessUnit(data, false)
    }
    require(types.none { it in delta })
    val configuration = types.filter { it in configTypes }
    require(configuration == configTypes && types.indexOf(configTypes.last()) < types.indexOfFirst { it in idr })
    val config = configTypes.map { units[types.indexOf(it)] }
    val shape = if (hevc) hevcSize(config[1]) else requireNotNull(baselineSize(config[0]))
    require(validSize(shape.first, shape.second))
    return AccessUnit(data, true, if (hevc) listOf(config.annexB()) else config.map { listOf(it).annexB() }, shape)
}

// One cache per MediaCodec instance. Every restart frame includes its own
// parameter sets, even when Android emits them only in the format callback.
internal class FrameAssembler(private val coding: Coding) {
    private val avc = ParameterSets()
    private val headers = mutableMapOf<Int, ByteArray>()
    fun append(data: ByteArray): AccessUnit? {
        if (data.size !in 1..VIDEO_LIMIT) return null
        val bytes = when (coding) {
            Coding.AVC -> avc.collect(data) ?: return null
            Coding.HEVC -> {
                val units = nalUnits(data, true)
                for (unit in units) if (unit.hevcType in 32..34) headers[unit.hevcType] = unit
                val body = units.filter { it.hevcType < 32 }
                if (body.isEmpty()) return null
                if (body.first().hevcType in 19..20) {
                    ((32..34).map { headers[it] ?: return null } + body).annexB()
                } else body.annexB()
            }
            Coding.AV1 -> {
                val raw = if (data.size > 4 && data[0].toInt() and 255 == 0x81) data.copyOfRange(4, data.size) else data
                val units = obus(raw)
                for (unit in units) if (unit.type == 1) headers[1] = unit.raw
                val frame = frameObu(units) ?: return null
                val output = ByteArrayOutputStream()
                units.filter { it.type == 2 }.forEach { output.write(it.raw) }
                if (frame.isKey()) output.write(headers[1] ?: return null)
                units.filter { it.type in 3..8 }.forEach { output.write(it.raw) }
                output.toByteArray()
            }
        }
        if (bytes.size > VIDEO_LIMIT) return null
        return accessUnit(coding, bytes)
    }
}

internal data class ReceivedFrame(
    val coding: Coding, val data: String, val degrees: Int, val size: Pair<Int, Int>?, val key: Boolean?,
) {
    fun checked(): AccessUnit {
        require(validRotation(degrees))
        val unit = accessUnit(coding, requireNotNull(compressedBytes(data)))
        if (key != null) require(key == unit.key)
        if (size != null && unit.key) require(size == unit.size)
        return unit
    }

    companion object {
        fun from(fields: JSONObject, negotiated: Coding): ReceivedFrame? {
            val data = fields.string("video")
            if (data.isEmpty() || data.length > ((VIDEO_LIMIT + 2) / 3) * 4) return null
            val codec = if (fields.has("video_codec")) Coding.parse(fields.string("video_codec")) else Coding.AVC
            if (codec != negotiated) return null
            val w = fields.optInt("video_width")
            val h = fields.optInt("video_height")
            val key = fields.opt("video_key") as? Boolean
            if (codec != Coding.AVC && key == null) return null
            val size = if (validSize(w, h)) w to h else if (codec == Coding.AVC && w == 0 && h == 0) null else return null
            return ReceivedFrame(codec, data, fields.optInt("video_rotation", 0), size, key)
        }
    }
}
