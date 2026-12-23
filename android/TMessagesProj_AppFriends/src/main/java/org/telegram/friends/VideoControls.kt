package org.telegram.friends

import android.Manifest
import android.app.Activity
import android.content.pm.PackageManager
import android.graphics.Matrix
import android.graphics.SurfaceTexture
import android.hardware.display.DisplayManager
import android.media.projection.MediaProjectionManager
import android.util.Log
import android.view.Surface
import android.view.TextureView
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.Alignment
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.window.SecureFlagPolicy

internal data class VideoActions(
    val source: Source,
    val startCamera: () -> Unit,
    val startScreen: () -> Unit,
    val flip: () -> Unit,
    val stop: () -> Unit,
    val cameraSending: Boolean = false,
)

@Composable
internal fun videoActions(video: CallVideo, group: Boolean): VideoActions {
    val context = LocalContext.current
    var confirm by remember(video) { mutableStateOf(false) }
    val camera = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {
        video.result(Source.Camera, it)
    }
    val screen = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) {
        video.result(Source.Screen, it.resultCode == Activity.RESULT_OK && it.data != null, it.data)
    }
    if (confirm) AlertDialog(onDismissRequest = { confirm = false },
        title = { Text("Share your screen?") },
        properties = DialogProperties(securePolicy = SecureFlagPolicy.SecureOn),
        text = {
            val audience = if (group) "Everyone who joins this call" else "The other person"
            Text("$audience can see the app or screen you choose, including any visible notifications. " +
                "SZ Chat stays hidden. Your call will continue while you switch apps. Locking your phone stops sharing.")
        },
        confirmButton = {
            TextButton(onClick = {
                confirm = false
                if (video.ask(Source.Screen)) {
                    try {
                        val manager = requireNotNull(context.getSystemService(MediaProjectionManager::class.java))
                        screen.launch(manager.createScreenCaptureIntent())
                    } catch (_: Exception) { video.result(Source.Screen, false) }
                }
            }) { Text("Choose what to share") }
        },
        dismissButton = { TextButton(onClick = { confirm = false }) { Text("Cancel") } })
    return VideoActions(video.source, startCamera = {
        if (video.ask(Source.Camera)) {
            if (context.checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) {
                video.result(Source.Camera, true)
            } else {
                try { camera.launch(Manifest.permission.CAMERA) }
                catch (_: Exception) { video.result(Source.Camera, false) }
            }
        }
    }, startScreen = { confirm = true }, video::switchCamera, video::stop, video.cameraSending)
}

@Composable
internal fun TextPrioritySwitch(video: CallVideo) {
    Row(Modifier.heightIn(min = 48.dp).toggleable(video.textPriority, role = Role.Switch,
        onValueChange = video::prioritizeText), verticalAlignment = Alignment.CenterVertically) {
        Text("Text priority", color = Color.White, modifier = Modifier.padding(end = 12.dp))
        Switch(checked = video.textPriority, onCheckedChange = null)
    }
}

@Composable
internal fun VideoButtons(actions: VideoActions) {
    Row(Modifier.fillMaxWidth().padding(vertical = 12.dp), horizontalArrangement = Arrangement.SpaceEvenly) {
        when (actions.source) {
            Source.Off -> {
                CallControl(R.drawable.msg_videocall, "Start video", click = actions.startCamera)
                CallControl(R.drawable.msg_screencast, "Share screen", click = actions.startScreen)
            }
            Source.Camera -> {
                CallControl(R.drawable.msg_videocall, "Stop video", selected = actions.cameraSending, click = actions.stop)
                CallControl(R.drawable.msg_photo_switch2, "Flip camera", click = actions.flip)
            }
            Source.Screen -> CallControl(R.drawable.msg_screencast_off, "Stop sharing", selected = true, click = actions.stop)
        }
    }
}

private fun transform(view: TextureView, shape: VideoShape?, mirror: Boolean) {
    if (shape == null || view.width == 0 || view.height == 0) return
    val w = view.width.toFloat()
    val h = view.height.toFloat()
    val swap = shape.degrees % 180 != 0
    val scale = minOf(w / (if (swap) shape.height else shape.width), h / (if (swap) shape.width else shape.height))
    val x = w / 2f
    val y = h / 2f
    view.setTransform(Matrix().apply {
        setScale(scale * shape.width / w, scale * shape.height / h, x, y)
        postRotate(shape.degrees.toFloat(), x, y)
        if (mirror) postScale(-1f, 1f, x, y)
    })
}

@Composable
internal fun VideoTexture(
    modifier: Modifier, label: String, shape: VideoShape?, mirror: Boolean,
    remote: Source = Source.Off, recentTiles: (() -> Int)? = null,
    attach: (SurfaceTexture?) -> Unit,
) {
    val currentShape by rememberUpdatedState(shape)
    AndroidView(modifier = modifier, factory = { context ->
        TextureView(context).apply {
            isOpaque = false
            contentDescription = label
            surfaceTextureListener = object : TextureView.SurfaceTextureListener {
                private var timestamp = 0L
                private var frames = 0L
                private var lastReport = 0L
                private var active = 0
                override fun onSurfaceTextureAvailable(texture: SurfaceTexture, width: Int, height: Int) {
                    attach(texture)
                    transform(this@apply, currentShape, mirror)
                }
                override fun onSurfaceTextureSizeChanged(texture: SurfaceTexture, width: Int, height: Int) {
                    transform(this@apply, currentShape, mirror)
                }
                override fun onSurfaceTextureDestroyed(texture: SurfaceTexture): Boolean { attach(null); return true }
                override fun onSurfaceTextureUpdated(texture: SurfaceTexture) {
                    // Only remote textures. Ignore redraws of the same buffer.
                    if (!BuildConfig.DEBUG || remote == Source.Off || texture.isReleased) return
                    val next = texture.timestamp
                    if (next <= 0 || next == timestamp) return
                    timestamp = next
                    frames++
                    val count = recentTiles?.invoke() ?: 0
                    val now = android.os.SystemClock.elapsedRealtime()
                    if (frames == 1L || frames == 30L || now - lastReport >= 1000L || count != active) {
                        lastReport = now
                        Log.i("SZChat.Calls", "video source=${remote.tag} rendered=$frames recentTiles=$count")
                    }
                    active = count
                }
            }
        }
    }, update = { transform(it, shape, mirror) })
}

@Composable
internal fun CameraPreview(video: CallVideo, modifier: Modifier) {
    key(video, video.front) {
        val host = LocalView.current
        var degrees by remember(host) { mutableIntStateOf((host.display?.rotation ?: 0) * 90) }
        DisposableEffect(host) {
            val manager = host.context.getSystemService(DisplayManager::class.java)
            val listener = object : DisplayManager.DisplayListener {
                override fun onDisplayAdded(id: Int) = Unit
                override fun onDisplayRemoved(id: Int) = Unit
                override fun onDisplayChanged(id: Int) {
                    val display = host.display
                    if (display?.displayId == id) degrees = display.rotation * 90
                }
            }
            manager?.registerDisplayListener(listener, null)
            degrees = (host.display?.rotation ?: 0) * 90
            onDispose { manager?.unregisterDisplayListener(listener) }
        }
        val shape = video.localShape
        val updateTransform by rememberUpdatedState<(TextureView) -> Unit> { view ->
            val w = view.width.toFloat()
            val h = view.height.toFloat()
            if (shape != null && w > 0f && h > 0f) {
                val fit = shape.fit(w, h, degrees)
                view.setTransform(Matrix().apply {
                    setScale(fit.scaleX, fit.scaleY, w / 2f, h / 2f)
                    postRotate(fit.degrees.toFloat(), w / 2f, h / 2f)
                })
            }
        }
        AndroidView(
            modifier = modifier.width(90.dp).aspectRatio(shape?.aspectRatio(degrees) ?: .75f)
                .clip(RoundedCornerShape(14.dp)).background(Color.Black),
            factory = { context ->
                TextureView(context).apply {
                    isOpaque = false
                    contentDescription = "Your camera preview"
                    surfaceTextureListener = object : TextureView.SurfaceTextureListener {
                        override fun onSurfaceTextureAvailable(texture: SurfaceTexture, width: Int, height: Int) {
                            video.cameraPreview(texture)
                            updateTransform(this@apply)
                        }
                        override fun onSurfaceTextureSizeChanged(texture: SurfaceTexture, width: Int, height: Int) {
                            updateTransform(this@apply)
                        }
                        override fun onSurfaceTextureDestroyed(texture: SurfaceTexture): Boolean {
                            video.cameraPreview(null)
                            return true
                        }
                        override fun onSurfaceTextureUpdated(texture: SurfaceTexture) = Unit
                    }
                }
            }, update = updateTransform,
        )
    }
}

@Composable
internal fun RemoteVideo(video: CallVideo) {
    val consent = video.offer
    key(video, consent) {
        VideoTexture(Modifier.fillMaxSize().background(Color.Black),
            video.sources.selected?.let { "${it.name} · ${it.label}" }
                ?: if (video.remote == Source.Screen) "Shared screen" else "Incoming video", video.remoteShape, false,
            remote = consent.source) {
            video.receiver(consent, it?.let(::Surface))
        }
    }
}
