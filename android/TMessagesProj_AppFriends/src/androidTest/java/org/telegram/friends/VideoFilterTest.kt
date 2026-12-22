package org.telegram.friends

import android.graphics.Color
import android.graphics.Paint
import android.graphics.PixelFormat
import android.media.ImageReader
import android.os.Handler
import android.os.HandlerThread
import android.util.Size
import java.util.concurrent.ArrayBlockingQueue
import java.util.concurrent.FutureTask
import java.util.concurrent.TimeUnit

// Generated patterns only. Verify the real shader's color and single-pixel
// brightness response with GPU output routed to an off-screen consumer.
internal fun runVideoFilterTest() {
    val worker = HandlerThread("FilterTest").apply { start() }
    val handler = Handler(worker.looper)
    val results = ArrayBlockingQueue<IntArray>(3)
    val size = Size(1280, 720)
    val reader = ImageReader.newInstance(size.width, size.height, PixelFormat.RGBA_8888, 3)
    var processor: VideoFilter? = null
    fun work(block: () -> Unit) {
        val task = FutureTask { block() }
        check(handler.post(task))
        task.get(6, TimeUnit.SECONDS)
    }
    try {
        work {
            reader.setOnImageAvailableListener({ sink ->
                sink.acquireLatestImage()?.use { image ->
                    val plane = image.planes[0]
                    val buffer = plane.buffer
                    fun channel(x: Int, c: Int = 0): Int =
                        buffer.get(360 * plane.rowStride + x * plane.pixelStride + c).toInt() and 255
                    results.offer(intArrayOf(channel(600), channel(640),
                        channel(100, 0) - channel(100, 2), channel(249, 0) - channel(249, 2),
                        channel(800), channel(900)))
                }
            }, handler)
            processor = VideoFilter(reader.surface, size, handler, true) { results.offer(IntArray(0)) }
        }
        fun frame(kbps: Int, priority: Boolean = true): IntArray {
            work {
                val filter = checkNotNull(processor)
                filter.textPriority = priority
                filter.update(kbps)
                val canvas = filter.input.lockCanvas(null)
                try {
                    canvas.drawColor(Color.rgb(180, 180, 180))
                    val paint = Paint().apply { isAntiAlias = false }
                    paint.color = Color.rgb(225, 85, 45)
                    canvas.drawRect(0f, 0f, 250f, 720f, paint)
                    paint.color = Color.rgb(90, 90, 90)
                    canvas.drawRect(640f, 0f, 641f, 720f, paint)
                    // Light glyph stroke and a background speck of the same
                    // contrast. The stroke is continuous along the y axis.
                    paint.color = Color.rgb(150, 150, 150)
                    canvas.drawRect(800f, 310f, 801f, 410f, paint)
                    canvas.drawRect(900f, 359f, 901f, 361f, paint)
                } finally {
                    filter.input.unlockCanvasAndPost(canvas)
                }
            }
            return checkNotNull(results.poll(5, TimeUnit.SECONDS)) { "Missing GLES frame" }.also {
                check(it.size == 6) { "Screen filter rendering failed" }
            }
        }
        val rich = frame(1600)
        frame(96)
        val lean = frame(96)
        val off = frame(96, priority = false)
        val on = frame(96)
        val recovered = frame(1600)
        for (row in listOf(rich, lean, recovered)) {
            check(row[0] in 177..183 && row[1] in 87..93 && row[3] >= 170) {
                "Stroke or colored edge changed: ${row.toList()}"
            }
        }
        check(lean[2] < 40 && rich[2] >= 173 && recovered[2] >= 173)
        for (row in listOf(lean, on)) {
            check(row[4] in 147..153 && row[5] in 160..181) {
                "Text priority must preserve strokes while reducing competing detail: ${row.toList()}"
            }
        }
        for (row in listOf(rich, off, recovered)) {
            check(row[2] >= 173 && row[4] in 147..153 && row[5] in 147..153) {
                "Neutral picture must preserve colors and detail: ${row.toList()}"
            }
        }
        val faces = FaceMasks()
        work {
            processor?.close()
            processor = VideoFilter(reader.surface, size, handler, false, faces) { results.offer(IntArray(0)) }
        }
        val noMask = frame(160)
        work {
            val now = android.os.SystemClock.elapsedRealtime()
            faces.update(now - 280, listOf(FaceBox(.02f, .35f, .15f, .65f)))
            faces.update(now, listOf(FaceBox(.02f, .35f, .15f, .65f)))
        }
        val masked = frame(160)
        check(masked[2] > noMask[2] + 65 && masked[1] > noMask[1] + 12) {
            "Face preservation: ${noMask.toList()} ${masked.toList()}"
        }
        android.os.SystemClock.sleep(1050)
        val faded = frame(160)
        check(kotlin.math.abs(noMask[2] - faded[2]) < 5 && faded[1] in 87..93)
        android.util.Log.i("SZFilterTest", "paper/stroke/color/edge: ${rich.toList()} ${lean.toList()} ${recovered.toList()}")
    } finally {
        work {
            processor?.close()
            reader.close()
        }
        worker.quitSafely()
        worker.join(2000)
    }
}
