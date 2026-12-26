package org.telegram.friends

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.graphics.ImageFormat
import android.graphics.Matrix
import android.graphics.SurfaceTexture
import android.hardware.camera2.*
import android.media.ImageReader
import android.os.Handler
import android.os.HandlerThread
import android.os.Looper
import android.os.SystemClock
import android.view.Surface
import android.view.TextureView
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.math.abs

// One session per visible viewfinder. Image analysis never holds a camera
// image while recognizing text. Drop frames if the recognizer is busy.
internal class FriendsCamera(
    private val preview: TextureView,
    private val onReady: () -> Unit,
    private val onPhoto: (ByteArray?) -> Unit,
    private val anyCode: Boolean,
    private val result: (Scanned?) -> Unit,
) : TextureView.SurfaceTextureListener {
    private val context = preview.context.applicationContext
    private val main = Handler(Looper.getMainLooper())
    private val thread = HandlerThread("Scanner camera").also { it.start() }
    private val handler = Handler(thread.looper)
    private val worker = Executors.newSingleThreadExecutor()
    private val engine = FriendsRecognition(context)
    private val processing = AtomicBoolean()
    @Volatile private var closed = false
    private var camera: CameraDevice? = null
    private var reader: ImageReader? = null
    private var surface: Surface? = null
    private var rotation = 0
    private var ratio = 1f
    private var portrait = true
    private var nextFrame = 0L
    @Volatile private var capturing = false
    private var still: ImageReader? = null
    private var takeStill: (() -> Unit)? = null
    private val timeout = Runnable { deliverPhoto(null) }

    // The shutter wins over a live OCR job already running. Capture a still at
    // higher resolution without keeping a third stream running during preview.
    fun takePhoto(): Boolean {
        if (closed || capturing) return false
        val shoot = takeStill ?: return false
        capturing = true
        main.postDelayed(timeout, 5000)
        handler.post {
            if (!closed) try { shoot() } catch (_: Exception) { deliverPhoto(null) }
        }
        return true
    }

    private fun deliverPhoto(bytes: ByteArray?) {
        main.post {
            if (!closed && capturing) {
                close()
                onPhoto(bytes)
            }
        }
    }

    @Suppress("DEPRECATION")
    private fun shoot(device: CameraDevice, info: CameraCharacteristics, angle: Int, focus: Int?) {
        val sizes = requireNotNull(info[CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP])
            .getOutputSizes(ImageFormat.JPEG)
        val size = sizes.filter { maxOf(it.width, it.height) <= 3200 }
            .maxByOrNull { minOf(it.width, it.height) } ?: sizes.minBy { it.width * it.height }
        val output = ImageReader.newInstance(size.width, size.height, ImageFormat.JPEG, 1)
        still = output
        output.setOnImageAvailableListener({ source ->
            if (!closed) deliverPhoto(runCatching {
                source.acquireNextImage()?.use { image ->
                    val buffer = image.planes[0].buffer
                    ByteArray(buffer.remaining()).also { buffer.get(it) }
                }
            }.getOrNull())
        }, handler)
        val request = device.createCaptureRequest(CameraDevice.TEMPLATE_STILL_CAPTURE).apply {
            addTarget(output.surface)
            set(CaptureRequest.JPEG_ORIENTATION, angle)
            if (focus != null) set(CaptureRequest.CONTROL_AF_MODE, focus)
        }.build()
        device.createCaptureSession(listOf(output.surface), object : CameraCaptureSession.StateCallback() {
            override fun onConfigured(session: CameraCaptureSession) {
                if (closed) { session.close(); return }
                try {
                    session.capture(request, object : CameraCaptureSession.CaptureCallback() {
                        override fun onCaptureFailed(session: CameraCaptureSession, request: CaptureRequest,
                                                     failure: CaptureFailure) = deliverPhoto(null)
                    }, handler)
                } catch (_: Exception) { deliverPhoto(null) }
            }
            override fun onConfigureFailed(session: CameraCaptureSession) = deliverPhoto(null)
        }, handler)
    }

    fun start() {
        preview.surfaceTextureListener = this
        preview.surfaceTexture?.takeIf { preview.isAvailable }?.let {
            onSurfaceTextureAvailable(it, preview.width, preview.height)
        }
    }

    private fun finish(value: Scanned?) {
        main.post {
            if (!closed && !capturing) {
                close()
                result(value)
            }
        }
    }

    fun close() {
        if (closed) return
        closed = true
        main.removeCallbacks(timeout)
        takeStill = null
        preview.surfaceTextureListener = null
        handler.post {
            camera?.close()
            still?.close()
            reader?.close()
            surface?.release()
            worker.execute { engine.close() }
            worker.shutdown()
            thread.quitSafely()
        }
    }

    private fun transform(width: Int, height: Int) {
        if (width <= 0 || height <= 0) return
        val cx = width * .5f
        val cy = height * .5f
        preview.setTransform(Matrix().apply {
            setScale(if (portrait) 1f else ratio, if (portrait) ratio else 1f, cx, cy)
            postRotate(-rotation.toFloat(), cx, cy)
        })
    }

    override fun onSurfaceTextureAvailable(texture: SurfaceTexture, width: Int, height: Int) {
        if (closed) return
        rotation = (preview.display?.rotation ?: 0) * 90
        handler.post {
            try { if (!closed) open(texture, width, height) }
            catch (_: Exception) { finish(null) }
        }
    }

    override fun onSurfaceTextureSizeChanged(texture: SurfaceTexture, width: Int, height: Int) = transform(width, height)
    override fun onSurfaceTextureUpdated(texture: SurfaceTexture) = Unit
    override fun onSurfaceTextureDestroyed(texture: SurfaceTexture): Boolean { close(); return true }

    private fun open(texture: SurfaceTexture, width: Int, height: Int) {
        val manager = requireNotNull(context.getSystemService(CameraManager::class.java))
        val id = manager.cameraIdList.first {
            manager.getCameraCharacteristics(it)[CameraCharacteristics.LENS_FACING] == CameraCharacteristics.LENS_FACING_BACK
        }
        val info = manager.getCameraCharacteristics(id)
        val map = requireNotNull(info[CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP])
        val previews = map.getOutputSizes(SurfaceTexture::class.java).toSet()
        val size = map.getOutputSizes(ImageFormat.YUV_420_888)
            .filter { it in previews && it.width in 320..1920 && it.height in 240..1080 }
            .minByOrNull { abs(it.height - 900) * 2 + abs(it.width - 1280) }
            ?: error("Unsupported preview")
        val sensor = info[CameraCharacteristics.SENSOR_ORIENTATION] ?: 90
        val angle = Math.floorMod(sensor - rotation, 360)
        val modes = info[CameraCharacteristics.CONTROL_AF_AVAILABLE_MODES] ?: intArrayOf()
        val focus = listOf(CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_PICTURE,
            CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_VIDEO).firstOrNull { it in modes }
        main.post {
            if (!closed) {
                portrait = sensor % 180 != 0
                ratio = size.width.toFloat() / size.height
                transform(width, height)
            }
        }
        texture.setDefaultBufferSize(size.width, size.height)
        val display = Surface(texture).also { surface = it }
        val frames = ImageReader.newInstance(size.width, size.height, ImageFormat.YUV_420_888, 3)
        reader = frames
        frames.setOnImageAvailableListener({ images ->
            if (!closed) runCatching { images.acquireLatestImage()?.use { image ->
                val now = SystemClock.elapsedRealtime()
                if (capturing || now < nextFrame || !processing.compareAndSet(false, true)) return@use
                nextFrame = now + 300
                val pixels = try {
                    val plane = image.planes[0]
                    ScanPixels.camera(plane.buffer, image.width, image.height, plane.rowStride, angle)
                } catch (e: Exception) { processing.set(false); throw e }
                worker.execute {
                    try {
                        if (!closed) engine.recognize(pixels, live = true, anyCode)?.let(::finish)
                    } catch (_: Exception) { finish(null) }
                    catch (_: LinkageError) { finish(null) }
                    finally { processing.set(false) }
                }
            } }.onFailure { finish(null) }
        }, handler)
        if (context.checkSelfPermission(Manifest.permission.CAMERA) != PackageManager.PERMISSION_GRANTED) {
            finish(null)
            return
        }
        manager.openCamera(id, object : CameraDevice.StateCallback() {
            @Suppress("DEPRECATION")
            override fun onOpened(device: CameraDevice) {
                if (closed) { device.close(); return }
                camera = device
                try {
                    val request = device.createCaptureRequest(CameraDevice.TEMPLATE_PREVIEW).apply {
                        addTarget(display)
                        addTarget(frames.surface)
                        if (focus != null) set(CaptureRequest.CONTROL_AF_MODE, focus)
                    }.build()
                    device.createCaptureSession(listOf(display, frames.surface), object : CameraCaptureSession.StateCallback() {
                        override fun onConfigured(session: CameraCaptureSession) {
                            if (closed) { session.close(); return }
                            try {
                                session.setRepeatingRequest(request, null, handler)
                                main.post {
                                    if (!closed) {
                                        takeStill = { shoot(device, info, angle, focus) }
                                        onReady()
                                    }
                                }
                            }
                            catch (_: Exception) { finish(null) }
                        }
                        override fun onConfigureFailed(session: CameraCaptureSession) { finish(null) }
                    }, handler)
                } catch (_: Exception) { finish(null) }
            }
            override fun onDisconnected(device: CameraDevice) { device.close(); finish(null) }
            override fun onError(device: CameraDevice, error: Int) { device.close(); finish(null) }
        // An in-flight open can complete after the preview is gone. Deliver
        // it on the process looper so the closed branch can release it even
        // if the scanner's private handler thread has already exited.
        }, main)
    }
}
