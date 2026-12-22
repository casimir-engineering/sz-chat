package org.telegram.friends

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.graphics.Rect
import android.graphics.SurfaceTexture
import android.hardware.camera2.*
import android.hardware.display.DisplayManager
import android.hardware.display.VirtualDisplay
import android.media.MediaCodec
import android.media.projection.MediaProjection
import android.os.Handler
import android.os.SystemClock
import android.util.Size
import android.view.Display
import android.view.Surface
import kotlin.math.abs
import kotlin.math.roundToInt

// Owned by one handler thread. One source at a time. A projection grant is
// used for a single virtual display, even across bitrate and size changes.
internal class VideoPublisher(
    private val context: Context,
    private val handler: Handler,
    private val source: Source,
    private val devices: Map<Coding, CodecRef>,
    private var coding: Coding,
    plan: VideoPlan,
    private val output: (CompressedFrame) -> Boolean,
    private val codecFailed: (Coding) -> Unit,
    private val previewReady: (VideoShape) -> Unit,
    private val failed: () -> Unit,
) {
    private var encoder: CallEncoder? = null
    private var filter: VideoFilter? = null
    var textPriority = true
        set(value) {
            field = value
            filter?.textPriority = value
        }
    private var filtered = true
    private var allowHints = true
    private var faces = FaceMasks()
    private var appliedCrop: Rect? = null
    private var autoFraming: FaceFraming? = null
    private val strength = FilterStrength()
    private var unavailable = false
    private var camera: CameraDevice? = null
    private var session: CameraCaptureSession? = null
    private var cameraInfo: CameraCharacteristics? = null
    private var preview: Surface? = null
    private var texture: SurfaceTexture? = null
    private var previewSize: Size? = null
    private var display: VirtualDisplay? = null
    private var projection: MediaProjection? = null
    private var closed = false
    private val software get() = devices[coding]?.software == true
    private fun bounded(value: VideoPlan) = if (software && value.kbps > 720) value.copy(kbps = 720) else value
    private var plan = bounded(plan)
    private val kbps get() = plan.kbps
    private var configured = this.plan
    private var fps = 0
    private val changes = CaptureChanges(source)
    private var front = true
    private var width = context.resources.displayMetrics.widthPixels
    private var height = context.resources.displayMetrics.heightPixels
    private val resize = object : MediaProjection.Callback() {
        override fun onCapturedContentResize(w: Int, h: Int) {
            if (!closed && w > 0 && h > 0 && (width != w || height != h)) {
                val changed = abs(width.toDouble() / height - w.toDouble() / h) > .05
                width = w
                height = h
                if (changed) attempt { configure() }
            }
        }
    }

    private inline fun attempt(work: () -> Unit) {
        if (!closed) try { work() } catch (_: Exception) { failed() }
    }

    private fun degrees(): Int {
        if (source == Source.Screen) return 0
        val angle = context.getSystemService(DisplayManager::class.java)?.getDisplay(Display.DEFAULT_DISPLAY)?.rotation ?: 0
        return rotation(cameraInfo?.get(CameraCharacteristics.SENSOR_ORIENTATION) ?: 0, angle * 90, front)
    }

    fun startCamera(frontLens: Boolean, view: SurfaceTexture) {
        attempt {
            check(context.checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED)
            front = frontLens
            texture = view
            val cameras = requireNotNull(context.getSystemService(CameraManager::class.java))
            val facing = if (front) CameraCharacteristics.LENS_FACING_FRONT else CameraCharacteristics.LENS_FACING_BACK
            val id = cameras.cameraIdList.first { cameras.getCameraCharacteristics(it)[CameraCharacteristics.LENS_FACING] == facing }
            cameraInfo = cameras.getCameraCharacteristics(id)
            cameras.openCamera(id, object : CameraDevice.StateCallback() {
                override fun onOpened(device: CameraDevice) {
                    if (closed) { device.close(); return }
                    camera = device
                    attempt { configure() }
                }
                override fun onDisconnected(device: CameraDevice) { device.close(); if (!closed) failed() }
                override fun onError(device: CameraDevice, error: Int) { device.close(); if (!closed) failed() }
            }, handler)
        }
    }

    fun startScreen(screen: MediaProjection) {
        attempt {
            projection = screen
            screen.registerCallback(resize, handler)
            configure()
        }
    }

    private fun format(): EncoderFormat {
        val device = requireNotNull(devices[coding])
        if (source == Source.Camera) {
            val sizes = requireNotNull(cameraInfo?.get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP))
            val matching = sizes.getOutputSizes(SurfaceTexture::class.java).toSet()
            val eligible = sizes.getOutputSizes(MediaCodec::class.java).filter {
                it in matching && (!plan.stream || maxOf(it.width, it.height) <= 768) &&
                    (!software || maxOf(it.width, it.height) <= 640)
            }
            val ratio = if (kbps < 160 || plan.stream) 4.0 / 3 else 16.0 / 9
            val budget = if (plan.stream && kbps >= 160) 640 * 480 else videoTier(kbps).cameraPixels
            val preferred = if (plan.stream || kbps < 160) eligible else eligible.filter {
                maxOf(it.width, it.height) >= 960 && validSize(it.width, it.height) &&
                    device.caps.areSizeAndRateSupported(it.width, it.height, fps.toDouble())
            }
            return encoderFormat(coding, device, preferred.ifEmpty { eligible }, ratio, budget, fps)
        }
        val widths = when {
            plan.probing -> listOf(640, 480, 320)
            plan.stream -> listOf(768, 640, 480, 320)
            software -> listOf(960, 768, 640, 480, 320)
            else -> listOf(1920, 1600, 1440, 1280, 1120, 960, 800, 640, 480)
        }
        val sizes = widths.map { long ->
            val short = ((long.toDouble() * minOf(width, height) / maxOf(width, height) / 8).roundToInt() * 8).coerceAtLeast(160)
            if (width > height) Size(long, short) else Size(short, long)
        }
        return encoderFormat(coding, device, sizes, width.toDouble() / height, screenPixelBudget(kbps), fps)
    }

    @Suppress("DEPRECATION")
    private fun configure() {
        releaseEncoder()
        fps = frameRate(source, kbps)
        if (software) fps = minOf(fps, if (source == Source.Camera) 15 else 10)
        changes.configured(SystemClock.elapsedRealtime())
        configured = plan
        if (unavailable || plan.paused) return
        val spec = try { format() } catch (_: Exception) { encoderFailure(); return }
        lateinit var active: CallEncoder
        active = CallEncoder(handler, source, ::degrees, { frame ->
            // The recovery path accepts one small independently decodable picture.
            if (plan.probing && frame.data.length > ((20 * 1024 + 2) / 3) * 4) false else output(frame)
        }, {
            if (encoder === active) encoderFailure()
        })
        encoder = active
        val tier = videoTier(kbps)
        val surface = try { active.start(spec, kbps, fps, allowHints && tier.faceBias > 0) }
        catch (_: Exception) { encoderFailure(); return }
        val size = spec.size
        val hot = (context.getSystemService(android.os.PowerManager::class.java)?.currentThermalStatus ?: 0) >=
                android.os.PowerManager.THERMAL_STATUS_MODERATE
        if (filtered && !hot && tier.chromaLoss > 0f) filter = runCatching {
            VideoFilter(surface, size, handler, source == Source.Screen, faces, strength) {
                handler.post {
                    if (!closed && encoder === active) {
                        filtered = false
                        attempt { configure() }
                    }
                }
            }.also { it.textPriority = textPriority; it.update(kbps) }
        }.getOrNull()
        val target = filter?.input ?: surface
        if (source == Source.Screen) {
            val dpi = context.resources.displayMetrics.densityDpi
            val previous = display
            if (previous == null) {
                display = requireNotNull(projection?.createVirtualDisplay("SZ Chat", size.width, size.height, dpi,
                    DisplayManager.VIRTUAL_DISPLAY_FLAG_AUTO_MIRROR, target, null, handler))
            } else {
                previous.resize(size.width, size.height, dpi)
                previous.surface = target
            }
            return
        }
        val device = requireNotNull(camera)
        val view = requireNotNull(texture)
        view.setDefaultBufferSize(size.width, size.height)
        val local = Surface(view)
        preview = local
        previewSize = size
        refreshOrientation()
        device.createCaptureSession(listOf(target, local), object : CameraCaptureSession.StateCallback() {
            override fun onConfigured(created: CameraCaptureSession) {
                if (closed || encoder !== active) { created.close(); return }
                session = created
                attempt {
                    val capture = device.createCaptureRequest(CameraDevice.TEMPLATE_RECORD)
                    capture.addTarget(target)
                    capture.addTarget(local)
                    val ranges = cameraInfo?.get(CameraCharacteristics.CONTROL_AE_AVAILABLE_TARGET_FPS_RANGES)
                    ranges?.minByOrNull { abs(it.upper - fps) + abs(it.lower - fps) }?.let {
                        capture.set(CaptureRequest.CONTROL_AE_TARGET_FPS_RANGE, it)
                    }
                    val tracking = faceTracking(capture, size)
                    try {
                        created.setRepeatingRequest(capture.build(), tracking, handler)
                    } catch (_: Exception) {
                        if (tracking == null) throw IllegalStateException("Camera session failed")
                        capture.set(CaptureRequest.SCALER_CROP_REGION, null)
                        appliedCrop = null
                        autoFraming = null
                        capture.set(CaptureRequest.STATISTICS_FACE_DETECT_MODE, CaptureRequest.STATISTICS_FACE_DETECT_MODE_OFF)
                        created.setRepeatingRequest(capture.build(), null, handler)
                    }
                }
            }
            override fun onConfigureFailed(created: CameraCaptureSession) {
                if (!closed && encoder === active) {
                    if (filter != null) {
                        filtered = false
                        attempt { configure() }
                    } else encoderFailure()
                }
            }
        }, handler)
    }

    private fun faceTracking(request: CaptureRequest.Builder, size: Size): CameraCaptureSession.CaptureCallback? {
        val info = cameraInfo ?: return null
        if ((info[CameraCharacteristics.STATISTICS_INFO_MAX_FACE_COUNT] ?: 0) == 0) return null
        val modes = info[CameraCharacteristics.STATISTICS_INFO_AVAILABLE_FACE_DETECT_MODES] ?: return null
        // SIMPLE provides only bounds and scores. Do not request face IDs or landmarks.
        val simple = CaptureRequest.STATISTICS_FACE_DETECT_MODE_SIMPLE
        if (simple !in modes) return null
        val sensor = info[CameraCharacteristics.SENSOR_INFO_ACTIVE_ARRAY_SIZE] ?: return null
        if (sensor.isEmpty) return null
        val zoom = info[CameraCharacteristics.SCALER_AVAILABLE_MAX_DIGITAL_ZOOM] ?: 1f
        val framing = if (front && zoom > 1f &&
            info[CameraCharacteristics.SCALER_CROPPING_TYPE] == CameraCharacteristics.SCALER_CROPPING_TYPE_FREEFORM)
            autoFraming ?: FaceFraming(zoom).also { autoFraming = it } else null
        if (framing != null) appliedCrop?.let { request.set(CaptureRequest.SCALER_CROP_REGION, it) }
        if (framing == null && filter == null && encoder?.hints != true) return null
        fun normalized(b: Rect) = FaceBox(
            (b.left - sensor.left).toFloat() / sensor.width(), (b.top - sensor.top).toFloat() / sensor.height(),
            (b.right - sensor.left).toFloat() / sensor.width(), (b.bottom - sensor.top).toFloat() / sensor.height())
        val sensorAspect = sensor.width().toFloat() / sensor.height()
        val outputAspect = size.width.toFloat() / size.height
        request.set(CaptureRequest.STATISTICS_FACE_DETECT_MODE, simple)
        return object : CameraCaptureSession.CaptureCallback() {
            private var last = -1000L
            private var disabled = false
            override fun onCaptureCompleted(active: CameraCaptureSession, shot: CaptureRequest, result: TotalCaptureResult) {
                val now = SystemClock.elapsedRealtime()
                if (closed || active !== session || now - last < 100) return
                last = now
                val bounds = result[CaptureResult.STATISTICS_FACES].orEmpty()
                    .filter { it.score >= 55 }.map { normalized(it.bounds) }
                if (filter != null || encoder?.hints == true) {
                    val viewport = normalized(result[CaptureResult.SCALER_CROP_REGION] ?: sensor)
                    faces.update(now, bounds.mapNotNull { it.project(viewport, sensorAspect, outputAspect) })
                    if (!updateHints(now)) return
                }
                if (disabled) return
                val crop = framing?.sample(now, bounds) ?: return
                val half = crop.span / 2f
                fun x(offset: Float) = sensor.left + (offset * sensor.width()).roundToInt().coerceIn(0, sensor.width())
                fun y(offset: Float) = sensor.top + (offset * sensor.height()).roundToInt().coerceIn(0, sensor.height())
                val region = Rect(x(crop.x - half), y(crop.y - half), x(crop.x + half), y(crop.y + half))
                try {
                    request.set(CaptureRequest.SCALER_CROP_REGION, region)
                    active.setRepeatingRequest(request.build(), this, handler)
                    appliedCrop = region
                } catch (_: Exception) {
                    disabled = true
                    appliedCrop = null
                    autoFraming = null
                    runCatching {
                        request.set(CaptureRequest.SCALER_CROP_REGION, sensor)
                        active.setRepeatingRequest(request.build(), this, handler)
                    }
                }
            }
        }
    }

    fun refreshOrientation() {
        if (!closed) previewSize?.let { previewReady(VideoShape(it.width, it.height, degrees())) }
    }

    private fun updateHints(now: Long): Boolean {
        val active = encoder ?: return true
        if (!active.hints || active.updateHints(faces.sample(now), videoTier(kbps))) return true
        encoderFailure()
        return false
    }

    private fun encoderFailure() {
        if (unavailable || closed) return
        if (allowHints && encoder?.hints == true) {
            // A device that rejects optional ROI must still get the normal encoder.
            allowHints = false
            releaseEncoder()
            handler.post { if (encoder == null && !unavailable) attempt { configure() } }
            return
        }
        unavailable = true
        releaseEncoder()
        codecFailed(coding)
    }

    fun feedback(selected: Coding, next: VideoPlan, idr: Boolean) {
        attempt {
            val previous = plan
            val codecChanged = coding != selected
            if (codecChanged) {
                coding = selected
                unavailable = false
                allowHints = true
            }
            plan = bounded(next)
            if (next.paused) {
                if (!previous.paused) {
                    releaseEncoder()
                    faces = FaceMasks()
                }
                return
            }
            if (unavailable) return
            val now = SystemClock.elapsedRealtime()
            val refresh = codecChanged || previous.paused || (plan.probing && !previous.probing) ||
                changes.due(now, configured, plan, filter != null, allowHints && devices[coding]?.roi == true)
            if (refresh && (projection != null || camera != null)) {
                configure()
            } else if (previous.kbps != kbps) {
                try { encoder?.setRate(kbps) } catch (_: Exception) { encoderFailure(); return }
                filter?.update(kbps)
            }
            if (updateHints(now) && idr) encoder?.requestKey()
        }
    }

    private fun releaseEncoder() {
        runCatching { session?.close() }
        session = null
        runCatching { display?.surface = null }
        runCatching { filter?.close() }
        filter = null
        preview?.release()
        preview = null
        encoder?.close()
        encoder = null
    }

    fun close() {
        closed = true
        runCatching { projection?.unregisterCallback(resize) }
        runCatching { display?.release() }
        display = null
        projection = null
        runCatching { camera?.close() }
        camera = null
        releaseEncoder()
        texture = null
    }
}
