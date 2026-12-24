package org.telegram.friends

import android.graphics.Bitmap
import android.graphics.ImageDecoder
import android.graphics.Matrix
import android.content.ClipData
import android.content.ClipDescription
import android.os.Build
import android.os.PersistableBundle
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.detectTransformGestures
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File

private val documents = listOf("txt", "log", "csv", "md", "json")
private val audio = listOf("m4a", "aac", "ogg", "mp3", "wav")
private val images = listOf("jpg", "jpeg", "png", "webp", "heic", "gif")
val privateFormats = documents + audio + images

@Composable
fun PrivatePreview(path: String, close: () -> Unit) {
    val context = LocalContext.current
    // Photos in a channel have folders of their own: those that came, and those on their way.
    val roots = listOf("received", "feedback/in", "feedback/out").map { File(context.noBackupFilesDir, "Friends/$it") }
    var media by remember(path) { mutableStateOf<File?>(null) }
    var text by remember(path) { mutableStateOf("Loading…") }
    var validationDone by remember(path) { mutableStateOf(false) }
    LaunchedEffect(path) {
        val result = withContext(Dispatchers.IO) {
            runCatching {
                val file = File(path).canonicalFile
                require(FriendsHost.wasOffered(path) && roots.any { file.toPath().startsWith(it.canonicalFile.toPath()) })
                require(file.isFile && file.length() <= 32L * 1024 * 1024)
                val ext = file.extension.lowercase()
                require(ext in privateFormats)
                if (ext in documents) {
                    val bytes = ByteArray(65536)
                    val count = file.inputStream().use { it.read(bytes) }.coerceAtLeast(0)
                    null to (String(bytes, 0, count, Charsets.UTF_8) + if (file.length() > count) "\n… (preview)" else "")
                } else file to ""
            }.getOrElse { null to "No private preview available. This file stays in SZ Chat." }
        }
        media = result.first
        text = result.second
        validationDone = true
    }
    val image = media?.takeIf { it.extension.lowercase() in images }
    if (image != null) {
        // A channel's photos come without the name they had.
        val named = image.toPath().startsWith(roots[0].canonicalFile.toPath())
        PrivateImageViewer(image, name = if (named) image.name else "Photo", close = close)
    } else if (!validationDone && File(path).extension.lowercase() in images) {
        Dialog(onDismissRequest = close, properties = DialogProperties(usePlatformDefaultWidth = false,
            decorFitsSystemWindows = false)) {
            Box(Modifier.fillMaxSize().background(Color.Black), contentAlignment = Alignment.Center) {
                CircularProgressIndicator(color = Color.White)
            }
        }
    } else if (validationDone && media == null && File(path).extension.lowercase() in images) {
        AlertDialog(onDismissRequest = close, title = { Text(File(path).name, maxLines = 2) },
            text = { Text(text) }, confirmButton = { TextButton(onClick = close) { Text("Done") } })
    } else {
        AlertDialog(onDismissRequest = close,
            title = { Text(File(path).name, maxLines = 2) },
            confirmButton = { TextButton(onClick = close) { Text("Done") } },
            text = {
                media?.let { PrivateAudio(it) } ?: Text(text, Modifier.verticalScroll(rememberScrollState()))
            })
    }
}

private data class ImageRecognition(val text: String?, val qrCodes: List<String>)

internal fun copyPrivateText(context: android.content.Context, label: String, value: String) {
    val clip = ClipData.newPlainText(label, value)
    if (Build.VERSION.SDK_INT >= 33) {
        clip.description.extras = PersistableBundle().apply {
            putBoolean(ClipDescription.EXTRA_IS_SENSITIVE, true)
        }
    }
    context.getSystemService(android.content.ClipboardManager::class.java)?.setPrimaryClip(clip)
}

private fun decodePrivateImage(file: File): Bitmap {
    return ImageDecoder.decodeBitmap(ImageDecoder.createSource(file)) { decoder, info, _ ->
        val width = info.size.width
        val height = info.size.height
        require(width in 1..32768 && height in 1..32768 && width.toLong() * height <= 150_000_000L)
        val longest = maxOf(width, height)
        if (longest > 3200) decoder.setTargetSize(width * 3200 / longest, height * 3200 / longest)
        decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
    }
}

private fun rotateBitmap(bitmap: Bitmap, degrees: Int): Bitmap {
    if (degrees % 360 == 0) return bitmap
    val matrix = Matrix().apply { postRotate(degrees.toFloat()) }
    return Bitmap.createBitmap(bitmap, 0, 0, bitmap.width, bitmap.height, matrix, true)
}

/** [title]: for a person's picture, which is only shown. */
@Composable
internal fun PrivateImageViewer(file: File, title: String? = null, name: String = file.name, close: () -> Unit) {
    val context = LocalContext.current.applicationContext
    var bitmap by remember(file) { mutableStateOf<Bitmap?>(null) }
    var loadError by remember(file) { mutableStateOf(false) }
    var rotation by remember(file) { mutableIntStateOf(0) }
    var chrome by remember(file) { mutableStateOf(true) }
    var scale by remember(file) { mutableFloatStateOf(1f) }
    var panX by remember(file) { mutableFloatStateOf(0f) }
    var panY by remember(file) { mutableFloatStateOf(0f) }
    var showingResults by remember(file) { mutableStateOf(false) }
    var scanGeneration by remember(file) { mutableIntStateOf(0) }
    var scanning by remember(file) { mutableStateOf(false) }
    var scanError by remember(file) { mutableStateOf(false) }
    var result by remember(file) { mutableStateOf<ImageRecognition?>(null) }
    var copied by remember(file) { mutableStateOf<String?>(null) }
    var handing by remember(file) { mutableStateOf(false) }
    val scope = rememberCoroutineScope()

    LaunchedEffect(copied) {
        if (copied != null) {
            kotlinx.coroutines.delay(1800)
            copied = null
        }
    }

    LaunchedEffect(file) {
        val loaded = withContext(Dispatchers.IO) { runCatching { decodePrivateImage(file) } }
        bitmap = loaded.getOrNull()
        loadError = loaded.isFailure
    }
    LaunchedEffect(file, scanGeneration, showingResults) {
        if (!showingResults || !scanning) return@LaunchedEffect
        val source = bitmap ?: return@LaunchedEffect
        scanError = false
        result = null
        try {
            result = withContext(Dispatchers.IO) {
                val rotated = rotateBitmap(source, rotation)
                try {
                    val longest = maxOf(rotated.width, rotated.height)
                    val factor = minOf(1f, 2200f / longest)
                    val scan = if (factor < 1f) Bitmap.createScaledBitmap(rotated,
                        (rotated.width * factor).toInt().coerceAtLeast(1),
                        (rotated.height * factor).toInt().coerceAtLeast(1), true) else rotated
                    try {
                        val pixels = ScanPixels.image(scan)
                        val codes = qrPayloads(pixels, maskForOcr = true)
                        val text = try {
                            FriendsRecognition(context).use { it.extractText(pixels) }
                        } catch (failure: Exception) {
                            if (codes.isEmpty()) throw failure else null
                        }
                        ImageRecognition(text, codes)
                    } finally { if (scan !== rotated) scan.recycle() }
                } finally { if (rotated !== source) rotated.recycle() }
            }
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (_: Exception) {
            scanError = true
        } finally {
            scanning = false
        }
    }

    Dialog(onDismissRequest = { if (showingResults) showingResults = false else close() },
        properties = DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false)) {
        Box(Modifier.fillMaxSize().background(Color.Black).safeDrawingPadding()) {
            val image = bitmap
            if (image != null) {
                Box(Modifier.fillMaxSize().pointerInput(Unit) {
                    detectTapGestures(onTap = { chrome = !chrome }, onDoubleTap = {
                        scale = if (scale > 1f) 1f else 2.5f
                        if (scale == 1f) { panX = 0f; panY = 0f }
                    })
                }.pointerInput(rotation, image.width, image.height) {
                    detectTransformGestures { centroid, pan, zoom, _ ->
                        val nextScale = (scale * zoom).coerceIn(1f, 6f)
                        val factor = nextScale / scale
                        val cx = centroid.x - size.width / 2f
                        val cy = centroid.y - size.height / 2f
                        val nextX = (panX - cx) * factor + cx + pan.x
                        val nextY = (panY - cy) * factor + cy + pan.y
                        val imageWidth = if (rotation % 180 == 0) image.width else image.height
                        val imageHeight = if (rotation % 180 == 0) image.height else image.width
                        val fit = minOf(size.width / imageWidth.toFloat(), size.height / imageHeight.toFloat())
                        val limitX = maxOf(0f, (imageWidth * fit * nextScale - size.width) / 2f)
                        val limitY = maxOf(0f, (imageHeight * fit * nextScale - size.height) / 2f)
                        scale = nextScale
                        panX = nextX.coerceIn(-limitX, limitX)
                        panY = nextY.coerceIn(-limitY, limitY)
                    }
                }, contentAlignment = Alignment.Center) {
                    Image(image.asImageBitmap(), name, Modifier.fillMaxSize()
                        .layout { measurable, constraints ->
                            val rotated = rotation % 180 != 0
                            val childConstraints = if (rotated) {
                                androidx.compose.ui.unit.Constraints.fixed(constraints.maxHeight, constraints.maxWidth)
                            } else constraints
                            val child = measurable.measure(childConstraints)
                            layout(constraints.maxWidth, constraints.maxHeight) {
                                child.place((constraints.maxWidth - child.width) / 2,
                                    (constraints.maxHeight - child.height) / 2)
                            }
                        }.graphicsLayer(rotationZ = rotation.toFloat(), scaleX = scale, scaleY = scale,
                            translationX = panX, translationY = panY))
                }
            } else if (loadError) {
                Text("Unable to open this image.", Modifier.align(Alignment.Center).padding(24.dp),
                    color = Color.White, textAlign = TextAlign.Center)
            } else CircularProgressIndicator(Modifier.align(Alignment.Center), color = Color.White)

            if (chrome && !showingResults) {
                Row(Modifier.align(Alignment.TopCenter).fillMaxWidth().keepClear()
                    .background(Color(0xCC101820)).padding(horizontal = 8.dp, vertical = 4.dp),
                    verticalAlignment = Alignment.CenterVertically) {
                    IconButton(onClick = { if (showingResults) showingResults = false else close() },
                        modifier = Modifier.size(48.dp).semantics { contentDescription = "Back" }) {
                        Icon(painterResource(R.drawable.msg_arrow_back), "Back", tint = Color.White)
                    }
                    Text(title ?: name, Modifier.weight(1f).padding(horizontal = 8.dp), color = Color.White,
                        maxLines = 1, fontWeight = FontWeight.Medium)
                    if (image != null) TextButton(onClick = {
                        rotation = (rotation + 90) % 360
                        scale = 1f; panX = 0f; panY = 0f
                    }, modifier = Modifier.sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                        .semantics { contentDescription = "Rotate image" }) { Text("Rotate", color = Color.White) }
                }
                if (image != null && title == null) Row(Modifier.align(Alignment.BottomCenter).fillMaxWidth().padding(12.dp),
                    horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally)) {
                    val calm = ButtonDefaults.buttonColors(containerColor = Color(0xCC152431), contentColor = Color.White)
                    fun hand(failure: String, done: String? = null, run: suspend () -> Unit) {
                        if (handing) return
                        handing = true
                        scope.launch {
                            val said = try { run(); done }
                                catch (cancel: CancellationException) { throw cancel }
                                catch (_: Exception) { failure }
                                finally { handing = false }
                            said?.let { android.widget.Toast.makeText(context, it, android.widget.Toast.LENGTH_SHORT).show() }
                        }
                    }
                    Button({ hand("Couldn’t save this picture. Try again.", "Saved to your photos") { savePicture(context, file) } },
                        Modifier.heightIn(min = 48.dp), enabled = !handing, shape = RoundedCornerShape(24.dp), colors = calm) {
                        Text("Save", fontSize = 16.sp)
                    }
                    Button({ hand("Couldn’t share this picture. Try again.") { sharePicture(context, file) } },
                        Modifier.heightIn(min = 48.dp), enabled = !handing, shape = RoundedCornerShape(24.dp), colors = calm) {
                        Text("Share", fontSize = 16.sp)
                    }
                    Button(onClick = {
                        result = null; scanError = false; scanning = true; showingResults = true; scanGeneration++
                    }, enabled = !scanning,
                        modifier = Modifier.heightIn(min = 48.dp), shape = RoundedCornerShape(24.dp),
                        contentPadding = PaddingValues(horizontal = 22.dp),
                        colors = calm) {
                        Icon(painterResource(R.drawable.msg_qrcode), null, Modifier.size(20.dp), tint = Color.White)
                        Text("Text & QR", Modifier.padding(start = 8.dp), fontSize = 16.sp)
                    }
                }
            }

            if (showingResults) {
                Box(Modifier.fillMaxSize().background(Color(0x99000000)).clickable { showingResults = false })
                val matches = result?.takeIf { it.qrCodes.isNotEmpty() || !it.text.isNullOrBlank() }
                Column(Modifier.align(Alignment.BottomCenter).fillMaxWidth()
                    .then(if (matches == null) Modifier else Modifier.fillMaxHeight(.88f))
                    .clip(RoundedCornerShape(topStart = 24.dp, topEnd = 24.dp))
                    .background(MaterialTheme.colorScheme.surface).clickable(enabled = false) {}
                    .padding(horizontal = 20.dp, vertical = 12.dp)) {
                    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                        Text("Text & QR", Modifier.weight(1f), style = MaterialTheme.typography.titleLarge)
                        TextButton(onClick = { showingResults = false },
                            modifier = Modifier.sizeIn(minWidth = 48.dp, minHeight = 48.dp)) { Text("Done") }
                    }
                    when {
                        scanning -> Column(Modifier.fillMaxWidth().padding(vertical = 32.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                            CircularProgressIndicator()
                            Text("Reading on this device…", Modifier.padding(top = 16.dp), color = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                        scanError -> Column(Modifier.fillMaxWidth().padding(vertical = 20.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                            Text("Couldn’t read this image. Try again.", textAlign = TextAlign.Center)
                            Button(onClick = { scanning = true; scanGeneration++ }, Modifier.padding(top = 16.dp)) { Text("Retry") }
                        }
                        matches == null -> Text("No text or QR code found.", Modifier.padding(vertical = 20.dp),
                            color = MaterialTheme.colorScheme.onSurfaceVariant)
                        else -> {
                            val found = matches
                            LazyColumn(Modifier.fillMaxWidth().weight(1f), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                                itemsIndexed(found.qrCodes) { index, payload ->
                                    RecognitionCard("QR code ${index + 1}", payload, copied == "qr-$index", {
                                        copyPrivateText(context, "QR code ${index + 1}", payload); copied = "qr-$index"
                                    })
                                }
                                if (!found.text.isNullOrBlank()) item {
                                    RecognitionCard("Recognized text", found.text, copied == "text", {
                                        copyPrivateText(context, "Recognized text", found.text); copied = "text"
                                    })
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun RecognitionCard(title: String, value: String, copied: Boolean, copy: () -> Unit) {
    Surface(shape = RoundedCornerShape(16.dp), color = MaterialTheme.colorScheme.surfaceContainerHigh) {
        Column(Modifier.fillMaxWidth().padding(16.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(title, Modifier.weight(1f), style = MaterialTheme.typography.titleMedium)
                TextButton(onClick = copy, modifier = Modifier.sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                    .semantics { contentDescription = "Copy $title" }) {
                    Text(if (copied) "Copied" else "Copy")
                }
            }
            SelectionContainer {
                Text(value, Modifier.fillMaxWidth().padding(top = 0.dp), style = MaterialTheme.typography.bodyLarge)
            }
        }
    }
}
