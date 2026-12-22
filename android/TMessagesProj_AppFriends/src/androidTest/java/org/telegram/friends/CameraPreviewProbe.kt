package org.telegram.friends

import android.Manifest
import android.app.Instrumentation
import android.app.UiAutomation
import android.content.pm.PackageManager
import android.graphics.Matrix
import android.os.SystemClock
import android.view.TextureView
import android.view.View
import android.view.ViewGroup
import androidx.activity.compose.setContent
import androidx.compose.ui.Modifier
import org.json.JSONObject
import java.util.concurrent.atomic.AtomicReference
import kotlin.math.abs

internal fun Instrumentation.checkCameraPreview(activity: MainActivity) {
    check(targetContext.checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED)
    val hardware = discoverHardware()
    val codec = hardware.encoders[Coding.AVC]?.let { Coding.AVC } ?: hardware.encoders.keys.first()
    val failure = AtomicReference<String?>(null)
    lateinit var video: CallVideo
    val packet = JSONObject().put("video_ready", true).put("video_send_codec", codec.tag).put("video_kbps", 160)

    fun preview(view: View): TextureView? {
        if (view is TextureView && view.contentDescription == "Your camera preview") return view
        if (view is ViewGroup) for (i in 0 until view.childCount) {
            preview(view.getChildAt(i))?.let { return it }
        }
        return null
    }

    fun await(condition: () -> Boolean) {
        val until = SystemClock.elapsedRealtime() + 12000
        do {
            check(failure.get() == null) { failure.get().orEmpty() }
            var passed = false
            runOnMainSync { passed = condition() }
            if (passed) return
            SystemClock.sleep(50)
        } while (SystemClock.elapsedRealtime() < until)
        error("Timed out waiting for synthetic camera frames and preview transform")
    }

    runOnMainSync {
        video = CallVideo(targetContext, failure::set, {}, probe = { hardware })
        activity.setContent { if (video.source == Source.Camera) CameraPreview(video, Modifier) }
    }
    try {
        await { video.receive(packet); video.ready }
        runOnMainSync {
            check(video.ask(Source.Camera))
            video.result(Source.Camera, true)
        }
        for (front in listOf(true, false)) {
            if (!front) runOnMainSync { video.switchCamera() }
            var lastFrame = 0L
            for (turns in 0..3) {
                check(uiAutomation.setRotation(turns)) { "Unable to rotate the disposable emulator" }
                await {
                    val view = preview(activity.window.decorView)
                    val shape = video.localShape
                    val timestamp = view?.surfaceTexture?.timestamp ?: 0L
                    if (view == null || shape == null || shape.front != front || view.display?.rotation != turns ||
                        view.width == 0 || view.height == 0 || timestamp == 0L || timestamp == lastFrame) {
                        false
                    } else {
                        val expectedRatio = shape.aspectRatio(turns * 90)
                        // A positive X vector tests the quarter turn direction independently
                        // of the preview size and the aspect-fit scaling.
                        val vector = floatArrayOf(1f, 0f)
                        view.getTransform(Matrix()).mapVectors(vector)
                        val expected = (if (front) turns else (4 - turns) % 4)
                        val direction = when (expected) {
                            0 -> vector[0] > 0f && abs(vector[1]) < .001f
                            1 -> vector[1] > 0f && abs(vector[0]) < .001f
                            2 -> vector[0] < 0f && abs(vector[1]) < .001f
                            else -> vector[1] < 0f && abs(vector[0]) < .001f
                        }
                        val correct = direction && abs(view.width.toFloat() / view.height - expectedRatio) < .02f
                        if (correct) lastFrame = timestamp
                        correct
                    }
                }
            }
        }
    } finally {
        runOnMainSync { video.close() }
        uiAutomation.setRotation(UiAutomation.ROTATION_UNFREEZE)
    }
}
