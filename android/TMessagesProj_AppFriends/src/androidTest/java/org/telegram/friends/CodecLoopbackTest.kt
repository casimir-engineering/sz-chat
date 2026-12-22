package org.telegram.friends

import android.graphics.Color
import android.graphics.ImageFormat
import android.graphics.Paint
import android.hardware.HardwareBuffer
import android.media.ImageReader
import android.os.Handler
import android.os.HandlerThread
import android.os.SystemClock
import android.util.Size
import org.json.JSONObject
import java.util.concurrent.FutureTask
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicReference

// Callable from instrumentation or an isolated app_process test. No activity,
// account, sockets, call, camera, microphone, or projection required.
fun runCodecLoopbackTest(): String {
    val hardware = discoverHardware()
    fun probe(coding: Coding, encode: Boolean): String {
        val name = coding.tag + if (encode) " loopback" else " decode"
        return runCatching { "$name " + exercise(hardware, coding, encode) }.getOrElse {
            val cause = it.cause ?: it
            "$name FAILED: ${cause.javaClass.simpleName} ${cause.message} ${cause.stackTrace.firstOrNull()}"
        }
    }
    return buildList {
        add("send=${hardware.encoders.keys} receive=${hardware.decoders.keys}")
        for (coding in hardware.decoders.keys) {
            add(probe(coding, false))
            if (coding in hardware.encoders) add(probe(coding, true))
        }
    }.joinToString("\n")
}

internal fun runBluetoothCodecTest(): String {
    val hardware = discoverHardware()
    fun plan(rate: Int, bytes: Int) = VideoPlan.read(JSONObject().put("transport", "bluetooth")
        .put("video_kbps", rate).put("video_frame_bytes", bytes))
    val small = exercise(hardware, Coding.AVC, encode = true, constrained = plan(12, 2240))
    val radio = plan(24, 3360)
    val focused = exercise(hardware, Coding.AVC, encode = true, constrained = radio,
        faceScene = true, shape = Size(320, 240))
    val baseline = exercise(hardware, Coding.AVC, encode = true, constrained = radio,
        faceScene = false, shape = Size(192, 144))
    check(focused.bytes * baseline.frames < baseline.bytes * focused.frames) {
        "240p Face priority: $focused; 144p baseline: $baseline"
    }
    val ip32 = exercise(hardware, Coding.AVC, encode = true, constrained = VideoPlan(32),
        faceScene = true, shape = Size(192, 144))
    val ip48 = exercise(hardware, Coding.AVC, encode = true, constrained = VideoPlan(48),
        faceScene = true, shape = Size(320, 240))
    return "IP 32: $ip32; IP 48: $ip48; 128×96 bootstrap: $small; 320×240 Face priority: $focused; 192×144 baseline: $baseline"
}

private data class CodecResult(val report: String, val bytes: Int, val frames: Int) {
    override fun toString() = "PASS $report"
}

private fun exercise(
    hardware: CodecHardware, coding: Coding, encode: Boolean, constrained: VideoPlan? = null,
    faceScene: Boolean? = null, shape: Size? = null,
): CodecResult {
    val thread = HandlerThread("TestCodec").apply { start() }
    val handler = Handler(thread.looper)
    val problem = AtomicReference<String?>(null)
    val size = shape ?: when {
        constrained != null -> Size(128, 96)
        encode -> Size(640, 360)
        else -> Size(320, 240)
    }
    val delivered = AtomicInteger()
    val decoded = AtomicInteger()
    val sent = AtomicInteger()
    val keys = AtomicInteger()
    val largest = AtomicInteger()
    val rejected = AtomicInteger()
    val total = AtomicInteger()
    val faces = FaceMasks()
    var sink: ImageReader? = null
    var encoder: CallEncoder? = null
    var decoder: CallDecoder? = null
    var producer: VideoFilter? = null

    fun work(block: () -> Unit) {
        val task = FutureTask { block() }
        check(handler.post(task))
        task.get(5, TimeUnit.SECONDS)
    }

    fun consume(frame: CompressedFrame): Boolean {
        if (constrained != null && faceScene != false && frame.byteCount > constrained.pictureLimit) {
            rejected.accumulateAndGet(frame.byteCount, ::maxOf)
            return false
        }
        val fields = JSONObject()
        frame.put(fields)
        val parsed = requireNotNull(ReceivedFrame.from(JSONObject(fields.toString()), coding))
        val checked = parsed.checked()
        sent.incrementAndGet()
        largest.accumulateAndGet(frame.byteCount, ::maxOf)
        total.addAndGet(frame.byteCount)
        if (checked.key) keys.incrementAndGet()
        decoder!!.receive(parsed)
        return true
    }

    try {
        work {
            val reader = ImageReader.newInstance(size.width, size.height, ImageFormat.PRIVATE, 4, HardwareBuffer.USAGE_GPU_SAMPLED_IMAGE)
            sink = reader
            reader.setOnImageAvailableListener({ images ->
                runCatching { images.acquireLatestImage()?.use { delivered.incrementAndGet() } }
                    .onFailure { problem.set("reader: " + it.message) }
            }, handler)
            val player = CallDecoder(handler, hardware.decoders, {
                if (it.width == size.width && it.height == size.height) decoded.incrementAndGet()
            }, { encoder?.requestKey() }, { it == coding }, { problem.set("decoder rejected " + it.tag) })
            decoder = player
            player.attach(reader.surface)
            if (encode) {
                val spec = EncoderFormat(coding, hardware.encoders.getValue(coding), size)
                val source = if (constrained == null) Source.Screen else Source.Camera
                val tx = CallEncoder(handler, source, { 0 }, ::consume, { problem.set("encoder rejected " + coding.tag) })
                encoder = tx
                val rate = constrained?.let { VideoFrameBudget().payloadKbps(it, source) } ?: 480
                val input = tx.start(spec, rate, constrained?.fps(Source.Camera) ?: 15,
                    keyInterval = if (constrained != null) 8 else 2)
                if (constrained == null) {
                    producer = VideoFilter(input, size, handler, true) { problem.set("EGL render failed") }
                } else {
                    producer = VideoFilter(input, size, handler, false, faces, inputSize = Size(320, 240)) {
                        problem.set("EGL Bluetooth scaler failed")
                    }.also { it.update(constrained) }
                    if (faceScene == true) faces.update(SystemClock.elapsedRealtime() - 300,
                        listOf(FaceBox(.40f, .31f, .60f, .68f)))
                }
            }
        }
        for (index in 0 until 38) {
            work {
                if (encode) {
                    val filter = requireNotNull(producer)
                    if (constrained == null && (index == 7 || index == 15)) {
                        val kbps = if (index == 7) 256 else 720
                        filter.update(kbps)
                        encoder!!.setRate(kbps)
                        encoder!!.requestKey()
                    }
                    val canvas = filter.input.lockCanvas(null)
                    try {
                        if (faceScene == null) {
                            canvas.drawColor(Color.rgb(24, 120, 175))
                            val x = (12f * index) % (if (constrained == null) 640 else 320)
                            canvas.drawRect(x, 80f, x + 60f, 240f, Paint().apply { color = Color.WHITE })
                        } else {
                            if (faceScene) faces.update(SystemClock.elapsedRealtime(),
                                listOf(FaceBox(.40f, .31f, .60f, .68f)))
                            drawFaceFixture(canvas, index)
                        }
                    } finally { filter.input.unlockCanvasAndPost(canvas) }
                } else {
                    val data = when (coding) {
                        Coding.AV1 -> AV1_BARS
                        Coding.HEVC -> HEVC_BARS
                        Coding.AVC -> COLOR_BARS
                    }
                    consume(CompressedFrame(data, Source.Camera, 0, true, coding, size.width, size.height))
                }
            }
            Thread.sleep(75)
            check(problem.get() == null) { problem.get().orEmpty() }
            if (faceScene == null && delivered.get() >= 3 &&
                (!encode || index >= 17 && keys.get() >= if (constrained == null) 2 else 1)) break
        }
        val report = "sent=${sent.get()} keys=${keys.get()} decoded=${decoded.get()} rendered=${delivered.get()} " +
            "largest=${largest.get()}B total=${total.get()}B largestOversize=${rejected.get()}B"
        if (constrained == null) {
            check(decoded.get() > 0 && delivered.get() > 0 && (!encode || keys.get() >= 2)) { report }
        } else check(delivered.get() >= 3 && keys.get() >= 1 &&
            (faceScene == false || largest.get() <= constrained.pictureLimit)) { report }
        return CodecResult(report, total.get(), sent.get())
    } finally {
        try {
            work { producer?.close(); encoder?.close(); decoder?.close(); sink?.close() }
        } finally {
            thread.quitSafely()
            thread.join(1000)
        }
    }
}

private fun drawFaceFixture(canvas: android.graphics.Canvas, index: Int) {
    val paint = Paint()
    // An identical moving, detailed background around a simple synthetic face.
    for (y in 0 until 240 step 8) for (x in 0 until 320 step 8) {
        val value = ((x + index * 11) * 39 xor (y - index * 7) * 57) and 255
        paint.color = Color.rgb(value, (3 * value) and 255, (5 * value) and 255)
        canvas.drawRect(x.toFloat(), y.toFloat(), x + 8f, y + 8f, paint)
    }
    paint.color = Color.rgb(198, 154, 121)
    canvas.drawOval(126f, 74f, 194f, 164f, paint)
    paint.color = Color.rgb(31, 23, 17)
    canvas.drawCircle(146f, 107f, 4f, paint)
    canvas.drawCircle(174f, 107f, 4f, paint)
    canvas.drawRect(149f, 140f, 171f, 143f, paint)
}

internal const val AV1_BARS = "EgAKDgIAAAUh5/3iV8iBAQKCMuYGEACLAIFFCCBPvAC0koIZ9J7NSe5qz0jJesyqSoukbA2fl7uMXH05LmwUEG6IjQSMFrzTtE8mV5zRy1RrxFwgObdz7HS23x0CBoqCkaLq5w0wWKqR6gX7hu84NKjnqMq4XLlUmuazvz/pjI4JD4E134h0BGu0lBFsZJ1fQwyaH0aytiBc7sP0xR7WWfAeKLtfMdPH3mLibxFTr6WfpzqP67q5SxYpnq+XXGsg789UaUd3TD8TMjYjHeD/zK9+l89N1HMseO8V88s33qeI8I4iCjtwvi5nDgE8wVCoqkjvDTQfSTKTRdXBN78NXOSL7J8jy4A07vMGHjHtiDYXwACUxIoV63mAR74kTZCPyQ2//yAxdStUwd730iIYeuk/WRd5B7JtMQQWOH5/B3NlNAzCxW6fwqWp/DLe5dEpnx65pkbvR/dVt5eOfMW8q0shv9SZlFEpYiazUv+YQC7OsH6Jtbc/H5qZbmtZo1tWVyIdMGryqQnkAg1vrOe4d1ZHkO1XxvTzoQk2yDXMx/wJ1rICV8NKnXpkSwZ3qtWOQs9JBqjkz2ttszeaigswaB/2V6FGgVlKDfsrXsL8DoTH1Jwzs8YPjMM0QqU9C+KhpzjMxoCVB3j6l6cs94pXA2sFba8IE6+vzKO4RtnR8ApOoZ7MHa3YROuQkjCnf91vExoaCaerKVjf+r4N8gpxFKFmA2EefDKtHT77IM3K9tQ6MtlgceNnbYRz0pcPROvaDAdTqFE73pW8xpsKT2rSu0F5u6twroCI6mzYeQp7uLg2VKP9C8Hfap97/Uk6ZL/rOcfpj+4U5StlJAvXPkm//Gt6TK7QWI0mny7P2Dt2yW3FiPuYryqlUbnGqELPTbv5oMqL4Bx8gvr1nXLxYq9Nhl5aTSMKlO8V1UoBn28NZMEds+HOil/0MWE+j3Vg2G2bxbP41I3zv+nQkecwd7DfW9LD5VUxKAJH8mzUjnp3BArvnNzPkTD8R6NcbmhtMAQPktLUNpcQ/XsOGhaCtrcWAFOxT5c5lRDmF27m1s+8zekoJm98DYbTzakiLfBODJlbrK69Dh/mLsfK0w4I6D7gwulMYzsfqd2d5eUFk3vwg5uVUYiXWH/6OgBPfy63Z1bUM9vQ5DPaT+8XsVaJ/0bxgEfj4pmK5UeEcQ5I"

internal const val HEVC_BARS = "AAAAAUABDAH//wFgAAADAJAAAAMAAAMAPJKAkAAAAAFCAQEBYAAAAwCQAAADAAADADygCggPFlkqSTK8BagQECggAAADACAAAAMB4QAAAAFEAcFytGJAAAABKAGvcglGBGxQgVgu1yPvC+GCSWmRyp4bI62BY8Hdm7JZOTKP4kSHa8ZI/0WKvDjSDfmJZiTn2VW0zEfI3vJMYq4gX5s/Td14jOPcebPnRgfQYBQCzc9kVaqfm9uC5bqLg5fr5R0pVEqxBQBUwxzPLUlYIWqUmUCuJguBnTdVLtnaWVJyz2ksVEWGReriqt3RXzSA/xLApI3HBb6edl8CLOy+HmOVrzTAndnO3//9DrLNuoOsvrtn2AotVFClYc/ga5OBK96/HLQbhP081HrxOLs5eEgD5NgqmL672ZbfxRueFoXC34VdResa0FDpBFEebACT4Vy4pI/TdKGHyCBtWcv/9xo6RBIWUupfZGp/zbKZuU7ypnz4xyz84JABJ2aP8an8GO1+oTQWzdkxM/NYBImFYVpDzSNdDMYLz2dAxZTCwPMShw4g1hWQYKW96qy5xW249ogFpefxCED5mpasCWocSJyRAaUhHh/3IB503GJDCxoTmqnNJ/HKBZTCUVkhMSiJaay2ViuNjyoFkSWoTqOFeOoS824whjRFc9Nk7MILafXXC7Z9ZI2ltL3S/bNxlDoQn0VsxCAAMNlPBCN649B6DyazOdVbRh6OcM0T4rVsDkr8KNKn9Sqz/hEUQY0rzQ5WVGxQucD5HMIMyO03OSKoTIhP5N/6n6wyXjkOu+WGQwRLFhkgjHsbPDoqijnWdws0wg/e4ik8OAAAAwEykQ0S9IkVOAqEvzmyvAyvqh2RrdH+muFqXEM7/2Xj/w=="
