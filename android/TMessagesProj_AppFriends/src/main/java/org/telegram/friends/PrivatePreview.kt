package org.telegram.friends

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.window.SecureFlagPolicy
import app.shenzhen.friends.plugin.FriendsHost
import coil3.compose.AsyncImage
import coil3.request.ImageRequest
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.io.File

private val documents = listOf("txt", "log", "csv", "md", "json")
private val audio = listOf("m4a", "aac", "ogg", "mp3", "wav")
val privateFormats = documents + audio + listOf("jpg", "jpeg", "png", "webp", "heic")

@Composable
fun PrivatePreview(path: String, close: () -> Unit) {
    val context = LocalContext.current
    val root = File(context.noBackupFilesDir, "Friends/received")
    var media by remember(path) { mutableStateOf<File?>(null) }
    var text by remember(path) { mutableStateOf("Loading…") }
    LaunchedEffect(path) {
        val result = withContext(Dispatchers.IO) {
            runCatching {
                val file = File(path).canonicalFile
                require(FriendsHost.wasOffered(path) && file.toPath().startsWith(root.canonicalFile.toPath()))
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
    }
    AlertDialog(onDismissRequest = close,
        properties = DialogProperties(securePolicy = SecureFlagPolicy.SecureOn),
        title = { Text(File(path).name, maxLines = 2) },
        confirmButton = { TextButton(onClick = close) { Text("Done") } },
        text = {
            media?.let { file ->
                if (file.extension.lowercase() in audio) PrivateAudio(file) else
                AsyncImage(model = remember(file) { ImageRequest.Builder(context).data(file).size(1600).build() },
                    contentDescription = file.name, modifier = Modifier.fillMaxWidth().heightIn(max = 420.dp),
                    onError = { media = null; text = "Unable to preview this image." })
            } ?: Text(text, Modifier.verticalScroll(rememberScrollState()))
        })
}
