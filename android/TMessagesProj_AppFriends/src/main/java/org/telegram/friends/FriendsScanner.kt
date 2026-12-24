package org.telegram.friends

import android.Manifest
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.net.Uri
import android.view.TextureView
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts.*
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.*
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.*
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

@Composable
internal fun FriendsScanner(onCancel: () -> Unit, anyCode: Boolean = false, onText: (String) -> Unit) {
    val wanted = if (anyCode) "QR code or Friends ID" else "unique Friends ID"
    val context = LocalContext.current.applicationContext
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    val state by lifecycle.currentStateFlow.collectAsState()
    val currentResult by rememberUpdatedState(onText)
    fun permitted() = context.checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED
    var live by remember { mutableStateOf(permitted()) }
    var selected by remember { mutableStateOf<Uri?>(null) }
    var shutter by remember { mutableStateOf<FriendsCamera?>(null) }
    var capturing by remember { mutableStateOf(false) }
    var jpeg by remember { mutableStateOf<ByteArray?>(null) }
    var photo by remember { mutableStateOf<Bitmap?>(null) }
    var notice by remember { mutableStateOf<String?>(null) }
    val permission = rememberLauncherForActivityResult(RequestPermission()) { granted ->
        live = granted
        notice = if (granted) null else "Allow camera access in Settings or choose an image."
    }
    val picker = rememberLauncherForActivityResult(PickVisualMedia()) { uri ->
        selected = uri
        if (uri != null) notice = null
    }
    val resumed = state == Lifecycle.State.RESUMED
    LaunchedEffect(jpeg, resumed) {
        val bytes = jpeg ?: return@LaunchedEffect
        if (!resumed) return@LaunchedEffect
        val bitmap = withContext(Dispatchers.Default) { runCatching { ScanPixels.photo(bytes) }.getOrNull() }
        photo = bitmap
        val found = if (bitmap == null) null else withContext(Dispatchers.IO) {
            runCatching {
                val pixels = ScanPixels.image(bitmap)
                FriendsRecognition(context).use { it.recognize(pixels, anyCode = anyCode) }
            }.getOrNull()
        }
        jpeg = null
        if (found != null) currentResult(found)
        else notice = if (bitmap == null) "Couldn’t open the photo. Try again."
            else "No $wanted found. Move closer and retake the photo."
    }
    LaunchedEffect(selected, resumed) {
        val uri = selected ?: return@LaunchedEffect
        if (!resumed) return@LaunchedEffect
        val found = withContext(Dispatchers.IO) {
            runCatching { FriendsRecognition(context).use { it.recognize(ScanPixels.picked(context, uri), anyCode = anyCode) } }
        }
        selected = null
        val id = found.getOrNull()
        if (id != null) currentResult(id)
        else notice = if (found.isFailure) "Couldn’t read this image. Try another."
            else "No $wanted found. Try a closer crop."
    }
    val reading = jpeg != null || selected != null
    val active = live && resumed && !reading && photo == null && permitted()
    Dialog(onDismissRequest = onCancel, properties = DialogProperties(
        usePlatformDefaultWidth = false, decorFitsSystemWindows = false, securePolicy = SecureFlagPolicy.SecureOn)) {
        Box(Modifier.fillMaxSize().background(Color(0xFF101F2C)).safeDrawingPadding()) { Column(Modifier.fillMaxSize().padding(horizontal = 16.dp),
            horizontalAlignment = Alignment.CenterHorizontally) {
            Box(Modifier.fillMaxWidth().heightIn(min = 56.dp), contentAlignment = Alignment.Center) {
                IconButton(onClick = onCancel, modifier = Modifier.align(Alignment.CenterStart)) {
                    Icon(painterResource(R.drawable.msg_arrow_back), "Cancel scan", tint = Color.White)
                }
                Text(if (anyCode) "Scan QR code" else "Scan Friends ID", color = Color.White, fontSize = 20.sp, fontWeight = FontWeight.Medium)
            }
            BoxWithConstraints(Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.Center) {
                Box(Modifier.size(minOf(maxWidth, maxHeight, 520.dp)).clip(RoundedCornerShape(24.dp))
                    .background(Color(0xFF1A3349)), contentAlignment = Alignment.Center) {
                    val picture = photo
                    if (picture != null) {
                        Image(picture.asImageBitmap(), "Captured photo", Modifier.fillMaxSize())
                    } else if (active) {
                        val orientation = LocalConfiguration.current.orientation
                        val view = remember(orientation) { TextureView(context) }
                        key(view) { AndroidView({ view }, Modifier.fillMaxSize()) }
                        DisposableEffect(view) {
                            lateinit var camera: FriendsCamera
                            camera = FriendsCamera(view, onReady = { shutter = camera }, onPhoto = { bytes ->
                                if (lifecycle.currentState == Lifecycle.State.RESUMED) {
                                    capturing = false
                                    live = false
                                    jpeg = bytes
                                    if (bytes == null) notice = "Couldn’t take the photo. Try again."
                                }
                            }, anyCode) { id ->
                                if (lifecycle.currentState == Lifecycle.State.RESUMED) {
                                    live = false
                                    if (id != null) currentResult(id)
                                    else notice = "Camera unavailable. Try again or choose an image."
                                }
                            }
                            camera.start()
                            onDispose {
                                shutter = null
                                capturing = false
                                camera.close()
                            }
                        }
                    } else if (!reading) Button(onClick = {
                        notice = null
                        if (permitted()) live = true else permission.launch(Manifest.permission.CAMERA)
                    }) { Text("Use camera") }
                    if (reading || capturing) CircularProgressIndicator(color = Color.White)
                    if (active) Canvas(Modifier.fillMaxSize()) {
                        val side = size.minDimension
                        val edge = side * .07f
                        val corner = side * .095f
                        val paint = Color(0xFF8BDCFF)
                        for (x in listOf(edge, side - edge)) for (y in listOf(edge, side - edge)) {
                            val origin = Offset(x, y)
                            drawLine(paint, origin, Offset(x + if (x == edge) corner else -corner, y), 3.dp.toPx())
                            drawLine(paint, origin, Offset(x, y + if (y == edge) corner else -corner), 3.dp.toPx())
                        }
                        drawRoundRect(Color.White.copy(.6f), Offset(edge / 2, side * .375f),
                            Size(side - edge, side / 4), CornerRadius(12.dp.toPx()), Stroke(1.dp.toPx()))
                    }
                }
            }
            Text(notice ?: when {
                capturing -> "Taking photo…"
                reading -> "Reading on this device…"
                active -> "Center the QR code or line up ${if (anyCode) "a printed Friends ID" else "the ID"} in the box. If it won’t scan, take a photo."
                else -> "Scan a QR code or a printed ID on this device."
            }, Modifier.padding(vertical = 12.dp).semantics { liveRegion = LiveRegionMode.Polite },
                textAlign = TextAlign.Center, color = Color.White, fontSize = 15.sp)
            if (active || photo != null) {
                Button(onClick = {
                    notice = null
                    if (photo != null) {
                        photo = null
                        live = true
                    } else {
                        capturing = shutter?.takePhoto() == true
                        if (!capturing) notice = "Camera is starting. Try again."
                    }
                }, enabled = !reading && !capturing && (photo != null || shutter != null),
                    modifier = Modifier.widthIn(max = 360.dp).fillMaxWidth().keepClear().heightIn(min = 56.dp),
                    colors = ButtonDefaults.buttonColors(containerColor = Color(0xFF8BDCFF),
                        contentColor = Color(0xFF0B2030))) {
                    Text(if (photo != null) "Retake" else "Take photo", fontSize = 17.sp, fontWeight = FontWeight.SemiBold)
                }
                Spacer(Modifier.height(8.dp))
            }
            OutlinedButton(onClick = {
                live = false
                photo = null
                try { picker.launch(PickVisualMediaRequest(PickVisualMedia.ImageOnly)) }
                catch (_: Exception) { notice = "Image picker unavailable." }
            }, enabled = !capturing && !reading, modifier = Modifier.heightIn(min = 48.dp)) {
                Icon(painterResource(R.drawable.msg_gallery), null, Modifier.size(20.dp), tint = Color.White)
                Text("Choose image", Modifier.padding(start = 8.dp), color = Color.White)
            }
            Spacer(Modifier.height(12.dp))
        }
            FeedbackEdge("Scanner")
        }
    }
}
