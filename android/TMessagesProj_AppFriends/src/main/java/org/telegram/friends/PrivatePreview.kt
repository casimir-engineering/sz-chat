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

/** [name]: as the chat calls it. [elsewhere]: opens it in another app. */
@Composable
fun PrivatePreview(path: String, name: String = File(path).name, elsewhere: (() -> Unit)? = null, close: () -> Unit) {
    val context = LocalContext.current
    var media by remember(path) { mutableStateOf<File?>(null) }
    var text by remember(path) { mutableStateOf("Loading…") }
    var validationDone by remember(path) { mutableStateOf(false) }
    LaunchedEffect(path) {
        val result = withContext(Dispatchers.IO) {
            runCatching {
                require(FriendsHost.wasOffered(path))
                val file = fileOfChats(context, path)
                val ext = file.extension.lowercase()
                require(ext in privateFormats)
                if (ext in documents) {
                    val bytes = ByteArray(65536)
                    val count = file.inputStream().use { it.read(bytes) }.coerceAtLeast(0)
                    null to (String(bytes, 0, count, Charsets.UTF_8) + if (file.length() > count) "\n… (preview)" else "")
                } else file to ""
            }.getOrElse { null to "This file can’t be shown here." }
        }
        media = result.first
        text = result.second
        validationDone = true
    }
    val image = media?.takeIf { it.extension.lowercase() in images }
    if (image != null) {
        PrivateImageViewer(image, name = name, close = close)
    } else if (!validationDone && File(path).extension.lowercase() in images) {
        Dialog(onDismissRequest = close, properties = DialogProperties(usePlatformDefaultWidth = false,
            decorFitsSystemWindows = false)) {
            Box(Modifier.fillMaxSize().background(Color.Black), contentAlignment = Alignment.Center) {
                CircularProgressIndicator(color = Color.White)
            }
        }
    } else if (validationDone && media == null && File(path).extension.lowercase() in images) {
        AlertDialog(onDismissRequest = close, title = { Text(name, maxLines = 2) },
            text = { Text(text) }, confirmButton = { TextButton(onClick = close) { Text("Done") } })
    } else {
        AlertDialog(onDismissRequest = close,
            title = { Text(name, maxLines = 2) },
            dismissButton = elsewhere?.let { { TextButton(onClick = it) { Text("Open in another app") } } },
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

internal fun decodePrivateImage(file: File): Bitmap {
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

/** The text and QR codes in a photo, over it. */
@Composable
internal fun ReadImage(source: Bitmap, rotation: Int, close: () -> Unit) {
    val context = LocalContext.current.applicationContext
    var scanGeneration by remember { mutableIntStateOf(0) }
    var scanning by remember { mutableStateOf(true) }
    var scanError by remember { mutableStateOf(false) }
    var result by remember { mutableStateOf<ImageRecognition?>(null) }
    var copied by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(copied) {
        if (copied != null) {
            kotlinx.coroutines.delay(1800)
            copied = null
        }
    }
    LaunchedEffect(source, scanGeneration) {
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
    Box(Modifier.fillMaxSize()) {
        Box(Modifier.fillMaxSize().background(Color(0x99000000)).clickable { close() })
        val matches = result?.takeIf { it.qrCodes.isNotEmpty() || !it.text.isNullOrBlank() }
        Column(Modifier.align(Alignment.BottomCenter).fillMaxWidth()
            .then(if (matches == null) Modifier else Modifier.fillMaxHeight(.88f))
            .clip(RoundedCornerShape(topStart = 24.dp, topEnd = 24.dp))
            .background(MaterialTheme.colorScheme.surface).clickable(enabled = false) {}
            .padding(horizontal = 20.dp, vertical = 12.dp)) {
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                Text("Text & QR", Modifier.weight(1f), style = MaterialTheme.typography.titleLarge)
                TextButton(onClick = { close() },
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
