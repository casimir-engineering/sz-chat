package org.telegram.friends

import android.graphics.SurfaceTexture
import android.opengl.EGL14 as EGL
import android.opengl.EGLConfig
import android.opengl.EGLExt
import android.opengl.GLES11Ext
import android.opengl.GLES20 as GL
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.Size
import android.view.Surface
import java.nio.ByteBuffer
import java.nio.ByteOrder

// Preserve text strokes, colored syntax, and local camera face regions.
// Every operation is a convex blend; no edge sharpening or overshoot.
private const val VIDEO_FRAGMENT = """
    #extension GL_OES_EGL_image_external : require
    precision highp float;
    uniform samplerExternalOES source;
    uniform vec2 pixel;
    uniform vec2 loss;
    uniform bool screen;
    uniform bool textPriority;
    uniform bool constrainedCamera;
    uniform vec4 faces[4];
    uniform vec4 weights;
    varying vec2 uv;
    const vec3 luma = vec3(0.2126, 0.7152, 0.0722);
    float protection(vec4 face) {
        vec2 d = (uv - face.xy) / max(face.zw, vec2(0.02));
        return 1.0 - smoothstep(0.54, 1.2, dot(d, d));
    }
    float contrast(vec3 difference) {
        vec3 c = abs(difference);
        return max(abs(dot(difference, luma)), 0.58 * max(c.r, max(c.g, c.b)));
    }
    vec3 desaturate(vec3 rgb, float amount) {
        return mix(rgb, vec3(dot(rgb, luma)), amount);
    }
    float faceDetail(vec4 face) {
        vec2 d = (uv - face.xy) / max(face.zw * 0.59, vec2(0.02));
        return 1.0 - smoothstep(0.68, 1.36, dot(d, d));
    }
    void main() {
        vec3 rgb = texture2D(source, uv).rgb;
        if (loss.x <= 0.0 || (screen && !textPriority)) {
            gl_FragColor = vec4(rgb, 1.0);
            return;
        }
        float confidence = max(max(weights.x, weights.y), max(weights.z, weights.w));
        if (constrainedCamera) {
            // Quiet fine detail and sensor noise while face tracking starts or
            // temporarily loses the subject, while retaining the whole scene.
            vec2 d = 2.5 * pixel;
            vec3 near = (texture2D(source, uv + vec2(-d.x, -d.y)).rgb +
                         texture2D(source, uv + vec2( d.x, -d.y)).rgb +
                         texture2D(source, uv + vec2(-d.x,  d.y)).rgb +
                         texture2D(source, uv + vec2( d.x,  d.y)).rgb) * 0.25;
            vec3 quiet = desaturate(mix(rgb, near, loss.y), loss.x * 0.72);
            if (confidence == 0.0) {
                gl_FragColor = vec4(quiet, 1.0);
                return;
            }
            vec4 masks = vec4(faceDetail(faces[0]), faceDetail(faces[1]),
                              faceDetail(faces[2]), faceDetail(faces[3])) * weights;
            float keep = max(max(masks.x, masks.y), max(masks.z, masks.w));
            // A heavily blurred, mostly neutral background costs few bits even
            // with camera motion. Fade the effect with the detector's confidence.
            vec3 broad = (texture2D(source, uv + vec2(-0.07, -0.07)).rgb +
                          texture2D(source, uv + vec2( 0.07, -0.07)).rgb +
                          texture2D(source, uv + vec2(-0.07,  0.07)).rgb +
                          texture2D(source, uv + vec2( 0.07,  0.07)).rgb) * 0.25;
            vec3 background = mix(vec3(0.34), vec3(dot(broad, luma)), 0.045);
            gl_FragColor = vec4(mix(mix(quiet, background, confidence), rgb, keep), 1.0);
            return;
        }
        if (loss.y <= 0.0 || (!screen && confidence <= 0.0)) {
            gl_FragColor = vec4(desaturate(rgb, loss.x), 1.0);
            return;
        }
        vec2 dx = vec2(pixel.x, 0.0);
        vec2 dy = vec2(0.0, pixel.y);
        vec3 a = texture2D(source, uv - dx).rgb;
        vec3 b = texture2D(source, uv + dx).rgb;
        vec3 c = texture2D(source, uv - dy).rgb;
        vec3 d = texture2D(source, uv + dy).rgb;
        vec3 e = texture2D(source, uv - 2.5 * dx).rgb;
        vec3 f = texture2D(source, uv + 2.5 * dx).rgb;
        vec3 g = texture2D(source, uv - 2.5 * dy).rgb;
        vec3 h = texture2D(source, uv + 2.5 * dy).rgb;
        vec3 local = (a+b+c+d) * 0.25;
        vec3 wide = (e+f+g+h) * 0.25;
        float preserve;
        float blur;
        if (screen) {
            // Reuse the same samples for stroke width and continuity.
            // A thin glyph has opposing edges along one axis and a
            // continuous run of similar pixels along the other. Fine
            // isotropic texture competes less for the encoder's budget.
            vec4 closeEdges = vec4(contrast(rgb-a), contrast(rgb-b), contrast(rgb-c), contrast(rgb-d));
            vec4 farEdges = vec4(contrast(rgb-e), contrast(rgb-f), contrast(rgb-g), contrast(rgb-h));
            vec4 edges = max(closeEdges, 0.65 * farEdges);
            vec2 paired = min(edges.xz, edges.yw);
            vec2 across = max(closeEdges.xz, closeEdges.yw);
            vec2 runs = vec2(1.0) - smoothstep(vec2(0.018), vec2(0.075), across.yx);
            vec2 strokes = runs * smoothstep(vec2(0.015), vec2(0.065), paired);
            float strong = max(max(edges.x, edges.y), max(edges.z, edges.w));
            preserve = max(max(strokes.x, strokes.y), smoothstep(0.075, 0.24, strong));
            blur = loss.y * (1.0 - preserve);
        } else {
            vec4 masks = vec4(protection(faces[0]), protection(faces[1]),
                              protection(faces[2]), protection(faces[3])) * weights;
            preserve = max(max(masks.x, masks.y), max(masks.z, masks.w));
            blur = loss.y * (confidence - preserve);
        }
        vec3 filtered = mix(rgb, mix(local, wide, loss.y * 0.5), blur);
        float colorLoss = loss.x * (1.0 - preserve * (screen ? 1.0 : 0.75));
        gl_FragColor = vec4(desaturate(filtered, colorLoss), 1.0);
    }
"""
private const val SCREEN_VERTEX = """
    attribute vec2 position;
    uniform mat4 transform;
    varying vec2 uv;
    void main() {
        gl_Position = vec4(position, 0.0, 1.0);
        uv = (transform * vec4(position * 0.5 + 0.5, 0.0, 1.0)).xy;
    }
"""

// Camera2 turns the texture upright and mirrors the front camera. The encoder needs the sensor's own
// picture, as it gets it without the filter: video_rotation tells the receiver how to turn it. Keep only
// the part of the buffer that is used, whatever turn and mirroring this device applied.
internal fun sensorPicture(matrix: FloatArray) {
    val left = matrix[12] + minOf(0f, matrix[0]) + minOf(0f, matrix[4])
    val right = matrix[12] + maxOf(0f, matrix[0]) + maxOf(0f, matrix[4])
    val top = matrix[13] + minOf(0f, matrix[1]) + minOf(0f, matrix[5])
    val bottom = matrix[13] + maxOf(0f, matrix[1]) + maxOf(0f, matrix[5])
    matrix.fill(0f)
    matrix[0] = right - left
    matrix[5] = top - bottom // OpenGL counts rows from the bottom.
    matrix[10] = 1f
    matrix[12] = left
    matrix[13] = bottom
    matrix[15] = 1f
}

// Camera2 and MediaProjection surfaces. No bitmap readback, capture storage
// or CPU pixel copies. All callbacks and teardown run on the publisher thread.
internal class VideoFilter(
    output: Surface,
    private val size: Size,
    private val handler: Handler,
    private val screen: Boolean,
    private val faces: FaceMasks = FaceMasks(),
    private val strength: FilterStrength = FilterStrength(),
    private val inputSize: Size = size,
    private val onError: () -> Unit,
) : AutoCloseable {
    private val display = EGL.eglGetDisplay(EGL.EGL_DEFAULT_DISPLAY)
    private var context = EGL.EGL_NO_CONTEXT
    private var window = EGL.EGL_NO_SURFACE
    private var initialized = false
    private var producer: SurfaceTexture? = null
    private var surface: Surface? = null
    val input: Surface get() = checkNotNull(surface)
    private var program = 0
    private val texture = IntArray(1)
    private val matrix = FloatArray(16)
    private val vertices = ByteBuffer.allocateDirect(32).order(ByteOrder.nativeOrder()).asFloatBuffer().apply {
        put(floatArrayOf(-1f, -1f, 1f, -1f, -1f, 1f, 1f, 1f))
        rewind()
    }
    private var transform = -1
    private var lossUniform = -1
    private var priorityUniform = -1
    private var constrainedUniform = -1
    private var constrainedCamera = false
    private var paused = false
    var textPriority = true
    private var masksUniform = -1
    private var weightsUniform = -1
    private val regions = FloatArray(16)
    private val weights = FloatArray(4)
    private var next = 0L
    private var pending = false
    private var ended = false
    private var tier = videoTier(INITIAL_RATE)
    private var minInterval = 66L
    private var lastTimestamp = 0L
    private val paint = Runnable {
        pending = false
        if (!ended) {
            try {
                draw()
            } catch (_: Exception) {
                close()
                onError()
            }
        }
    }

    init {
        check(Looper.myLooper() == handler.looper)
        require(size.width in 1..1920 && size.height in 1..1920)
        try {
            check(display != EGL.EGL_NO_DISPLAY && EGL.eglInitialize(display, null, 0, null, 0))
            initialized = true
            val options = intArrayOf(
                EGL.EGL_SURFACE_TYPE, EGL.EGL_WINDOW_BIT,
                EGL.EGL_RENDERABLE_TYPE, EGL.EGL_OPENGL_ES2_BIT,
                EGL.EGL_RED_SIZE, 8, EGL.EGL_GREEN_SIZE, 8, EGL.EGL_BLUE_SIZE, 8,
                EGL.EGL_ALPHA_SIZE, 8, 0x3142, 1, // EGL_RECORDABLE_ANDROID
                EGL.EGL_NONE
            )
            val configs = arrayOfNulls<EGLConfig>(1)
            val count = IntArray(1)
            check(EGL.eglChooseConfig(display, options, 0, configs, 0, 1, count, 0) && count[0] > 0)
            context = EGL.eglCreateContext(display, configs[0], EGL.EGL_NO_CONTEXT,
                intArrayOf(EGL.EGL_CONTEXT_CLIENT_VERSION, 2, EGL.EGL_NONE), 0)
            check(context != EGL.EGL_NO_CONTEXT)
            window = EGL.eglCreateWindowSurface(display, configs[0], output, intArrayOf(EGL.EGL_NONE), 0)
            check(window != EGL.EGL_NO_SURFACE && EGL.eglMakeCurrent(display, window, window, context))
            program = GL.glCreateProgram()
            attach(GL.GL_VERTEX_SHADER, SCREEN_VERTEX)
            attach(GL.GL_FRAGMENT_SHADER, VIDEO_FRAGMENT)
            GL.glLinkProgram(program)
            val status = IntArray(1)
            GL.glGetProgramiv(program, GL.GL_LINK_STATUS, status, 0)
            check(status[0] == GL.GL_TRUE)
            GL.glUseProgram(program)
            GL.glViewport(0, 0, size.width, size.height)
            val position = GL.glGetAttribLocation(program, "position")
            GL.glEnableVertexAttribArray(position)
            GL.glVertexAttribPointer(position, 2, GL.GL_FLOAT, false, 0, vertices)
            transform = GL.glGetUniformLocation(program, "transform")
            lossUniform = GL.glGetUniformLocation(program, "loss")
            priorityUniform = GL.glGetUniformLocation(program, "textPriority")
            constrainedUniform = GL.glGetUniformLocation(program, "constrainedCamera")
            masksUniform = GL.glGetUniformLocation(program, "faces[0]")
            weightsUniform = GL.glGetUniformLocation(program, "weights")
            GL.glUniform1i(GL.glGetUniformLocation(program, "screen"), if (screen) 1 else 0)
            GL.glUniform2f(GL.glGetUniformLocation(program, "pixel"), 1f / size.width, 1f / size.height)
            GL.glUniform1i(GL.glGetUniformLocation(program, "source"), 0)
            GL.glGenTextures(1, texture, 0)
            val target = GLES11Ext.GL_TEXTURE_EXTERNAL_OES
            GL.glBindTexture(target, texture[0])
            GL.glTexParameteri(target, GL.GL_TEXTURE_MIN_FILTER, GL.GL_LINEAR)
            GL.glTexParameteri(target, GL.GL_TEXTURE_MAG_FILTER, GL.GL_LINEAR)
            GL.glTexParameteri(target, GL.GL_TEXTURE_WRAP_S, GL.GL_CLAMP_TO_EDGE)
            GL.glTexParameteri(target, GL.GL_TEXTURE_WRAP_T, GL.GL_CLAMP_TO_EDGE)
            check(GL.glGetError() == GL.GL_NO_ERROR)
            val source = SurfaceTexture(texture[0])
            producer = source
            source.setDefaultBufferSize(inputSize.width, inputSize.height)
            surface = Surface(source)
            source.setOnFrameAvailableListener({
                if (!pending && !ended) {
                    pending = true
                    handler.postAtTime(paint, maxOf(next, SystemClock.uptimeMillis()))
                }
            }, handler)
        } catch (e: Exception) {
            close()
            throw e
        }
    }

    private fun attach(type: Int, source: String) {
        val shader = GL.glCreateShader(type)
        try {
            GL.glShaderSource(shader, source)
            GL.glCompileShader(shader)
            val status = IntArray(1)
            GL.glGetShaderiv(shader, GL.GL_COMPILE_STATUS, status, 0)
            check(status[0] == GL.GL_TRUE)
            GL.glAttachShader(program, shader)
        } finally {
            GL.glDeleteShader(shader)
        }
    }

    fun update(kbps: Int) = update(VideoPlan(kbps))

    fun update(plan: VideoPlan, maxFps: Int = 30) {
        check(Looper.myLooper() == handler.looper)
        if (paused != plan.paused) moveNext(SystemClock.uptimeMillis())
        paused = plan.paused
        val fps = plan.fps(if (screen) Source.Screen else Source.Camera).coerceIn(1, maxFps)
        minInterval = 1000L / fps
        tier = plan.tier
        constrainedCamera = plan.constrained && !screen
    }

    fun paceCamera(bytes: Int, kbps: Int) {
        if (!constrainedCamera || paused) return
        // kb/s is also bits per millisecond. Delay after large pictures so
        // the next capture cannot immediately refill the send queue.
        moveNext(maxOf(next, SystemClock.uptimeMillis() + (bytes * 8L + kbps - 1) / kbps))
    }

    private fun moveNext(time: Long) {
        if (next == time) return
        next = time
        if (pending) {
            handler.removeCallbacks(paint)
            handler.postAtTime(paint, next)
        }
    }

    private fun draw() {
        val source = producer ?: return
        next = SystemClock.uptimeMillis() + minInterval
        check(EGL.eglMakeCurrent(display, window, window, context))
        source.updateTexImage() // Always take the most recent frame.
        if (paused) return // Drain the camera surface without feeding the encoder.
        source.getTransformMatrix(matrix)
        if (!screen) sensorPicture(matrix)
        GL.glUniformMatrix4fv(transform, 1, false, matrix, 0)
        val now = SystemClock.elapsedRealtime()
        strength.sample(now, tier)
        GL.glUniform2f(lossUniform, strength.chroma, strength.smoothing)
        GL.glUniform1i(constrainedUniform, if (constrainedCamera) 1 else 0)
        if (screen) GL.glUniform1i(priorityUniform, if (textPriority) 1 else 0)
        if (!screen) {
            weights.fill(0f)
            faces.sample(now).forEachIndexed { index, mask ->
                regions[index * 4] = mask.x
                regions[index * 4 + 1] = mask.y
                regions[index * 4 + 2] = mask.rx
                regions[index * 4 + 3] = mask.ry
                weights[index] = mask.weight
            }
            GL.glUniform4fv(masksUniform, 4, regions, 0)
            GL.glUniform4fv(weightsUniform, 1, weights, 0)
        }
        GL.glDrawArrays(GL.GL_TRIANGLE_STRIP, 0, 4)
        check(GL.glGetError() == GL.GL_NO_ERROR)
        lastTimestamp = maxOf(lastTimestamp + 1, source.timestamp)
        EGLExt.eglPresentationTimeANDROID(display, window, lastTimestamp)
        check(EGL.eglSwapBuffers(display, window))
    }

    override fun close() {
        check(Looper.myLooper() == handler.looper)
        if (ended) return
        ended = true
        handler.removeCallbacks(paint)
        producer?.setOnFrameAvailableListener(null)
        surface?.release()
        surface = null
        producer?.release()
        producer = null
        if (initialized) {
            if (context != EGL.EGL_NO_CONTEXT && EGL.eglGetCurrentContext() == context) {
                GL.glDeleteTextures(1, texture, 0)
                if (program != 0) GL.glDeleteProgram(program)
                EGL.eglMakeCurrent(display, EGL.EGL_NO_SURFACE, EGL.EGL_NO_SURFACE, EGL.EGL_NO_CONTEXT)
            }
            if (window != EGL.EGL_NO_SURFACE) EGL.eglDestroySurface(display, window)
            if (context != EGL.EGL_NO_CONTEXT) EGL.eglDestroyContext(display, context)
            EGL.eglTerminate(display)
        }
    }
}
