package org.telegram.friends

import android.graphics.Bitmap
import android.graphics.ImageDecoder
import android.content.ClipData
import android.content.ClipDescription
import android.os.Build
import android.os.PersistableBundle
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.Dispatchers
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
