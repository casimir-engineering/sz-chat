package org.telegram.friends

import android.graphics.BitmapFactory
import android.util.Base64
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.io.File

/** So many pictures go with one message to the Assistant. */
internal const val MOST_PICTURES = 6

internal const val BLIND = "This agent’s model can’t look at pictures. Choose another model for it, or remove the pictures."

/** [file] as the model gets it: a JPEG large enough to read a screenshot. Kept in memory only. */
internal suspend fun pictureForModel(file: File): ByteArray = withContext(Dispatchers.IO) {
    val small = File(file.path + ".small")
    try { jpeg(file, small, 2048); small.readBytes() } finally { small.delete() }
}

/** [words] with pictures, in the form of a chat completion. */
internal fun withPictures(words: String, pictures: List<ByteArray>) = JSONArray()
    .put(JSONObject().put("type", "text").put("text", words.ifBlank { "(The person sent this without any words.)" }))
    .apply { pictures.forEach { put(JSONObject().put("type", "image_url").put("image_url",
        JSONObject().put("url", "data:image/jpeg;base64," + Base64.encodeToString(it, Base64.NO_WRAP)))) } }

private fun count(pictures: Int) = if (pictures == 1) "1 picture" else "$pictures pictures"

/** What stays in the field when [words] and [files] are sent: whatever was added while they were prepared. */
internal fun Draft.after(words: String, files: List<File>) =
    Draft(if (body.startsWith(words)) body.removePrefix(words).trimStart() else body).withFiles(this.files - files.toSet())

/** Deletes the app's own copies of pictures, with the folders made for them. */
internal fun discard(files: List<File>) = files.forEach { file ->
    file.delete()
    // Only an empty folder can be deleted.
    if (file.parentFile?.delete() == true) file.parentFile?.parentFile?.delete()
}

/** What is told about pictures that were in a message and aren't there any more. */
internal fun goneNote(pictures: Int) = "(${count(pictures)} sent with this message can’t be seen any more.)"

/** The pictures of a message that was sent. [gone]: how many there were before the app was closed. [away]: they don’t go along any more. */
@Composable
internal fun SentPictures(pictures: List<ByteArray>, gone: Int, away: Boolean) = Column(Modifier.fillMaxWidth(), Arrangement.spacedBy(3.dp), Alignment.End) {
    if (gone > 0) Text("${count(gone)}, not kept after SZ Chat was closed", color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 13.sp,
        modifier = Modifier.background(MaterialTheme.colorScheme.surfaceVariant, RoundedCornerShape(8.dp)).padding(horizontal = 10.dp, vertical = 5.dp))
    if (away) Text("Add ${if (pictures.size == 1) "it" else "them"} again to ask about ${if (pictures.size == 1) "it" else "them"}.", color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 13.sp,
        modifier = Modifier.background(MaterialTheme.colorScheme.surfaceVariant, RoundedCornerShape(8.dp)).padding(horizontal = 10.dp, vertical = 5.dp))
    pictures.chunked(3).forEach { row ->
        Row(horizontalArrangement = Arrangement.spacedBy(3.dp)) {
            row.forEach { bytes ->
                val still by produceState<androidx.compose.ui.graphics.ImageBitmap?>(null, bytes) {
                    value = withContext(Dispatchers.Default) { runCatching {
                        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, BitmapFactory.Options().apply { inSampleSize = 4 })?.asImageBitmap()
                    }.getOrNull() }
                }
                Box(Modifier.size(100.dp).clip(RoundedCornerShape(12.dp)).background(MaterialTheme.colorScheme.surfaceVariant)) {
                    still?.let { Image(it, "Picture", Modifier.fillMaxSize(), contentScale = ContentScale.Crop) }
                }
            }
        }
    }
}

/** The files of a message that was sent, each with what goes along of it. */
@Composable
internal fun SentFiles(files: List<Attachment>, takes: Takes?) = Column(Modifier.fillMaxWidth(), Arrangement.spacedBy(3.dp), Alignment.End) {
    val colors = MaterialTheme.colorScheme
    val shares = remember(files, takes, files.map { it.refused }) { takes?.let { shares(files, it) } }
    files.forEachIndexed { index, file ->
        val note = if (file.inside is Inside.Gone) "Attach it again to ask about it." else shares?.get(index)?.note
        Row(Modifier.widthIn(max = 300.dp).background(colors.surfaceVariant, RoundedCornerShape(12.dp)).padding(horizontal = 10.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            Icon(painterResource(R.drawable.msg_view_file), null, Modifier.size(20.dp), tint = colors.onSurfaceVariant)
            Column(Modifier.padding(start = 8.dp)) {
                Text(file.name, color = colors.onSurface, fontSize = 14.sp, maxLines = 1, overflow = TextOverflow.MiddleEllipsis)
                if (!note.isNullOrEmpty()) Text(note, color = colors.onSurfaceVariant, fontSize = 12.sp, lineHeight = 15.sp)
            }
        }
    }
}

/** The pictures and files of a message that isn't sent yet, above the field. [notes]: what goes along of each file, null while that isn't known. */
@Composable
internal fun DraftPictures(files: List<File>, notes: Map<File, String?>, reading: Boolean, enabled: Boolean, show: (File) -> Unit, remove: (File) -> Unit) {
    val colors = MaterialTheme.colorScheme
    Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = 12.dp, vertical = 6.dp), verticalAlignment = Alignment.CenterVertically) {
        files.forEach { file -> key(file) {
            if (file in notes) FileCard(file, notes[file], enabled) { remove(file) }
            else {
                val still = rememberStill(file, 256)
                Row(Modifier.padding(end = 6.dp).clip(RoundedCornerShape(8.dp)).background(colors.secondaryContainer), verticalAlignment = Alignment.CenterVertically) {
                    Box(Modifier.size(52.dp).clickable(enabled, onClickLabel = "Show") { show(file) }) {
                        if (still != null) Image(still, "Picture", Modifier.fillMaxSize(), contentScale = ContentScale.Crop)
                    }
                    Box(Modifier.size(40.dp, 52.dp).clickable(enabled) { remove(file) }.semantics { contentDescription = "Remove picture" }, Alignment.Center) {
                        Text("×", color = colors.onSecondaryContainer, fontSize = 22.sp)
                    }
                }
            }
        } }
        if (reading) CircularProgressIndicator(Modifier.padding(12.dp).size(26.dp).semantics { contentDescription = "Reading" }, strokeWidth = 2.5.dp)
    }
}

@Composable
private fun FileCard(file: File, note: String?, enabled: Boolean, remove: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    Row(Modifier.padding(end = 6.dp).widthIn(max = 270.dp).heightIn(min = 52.dp).clip(RoundedCornerShape(8.dp)).background(colors.secondaryContainer), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f, false).padding(start = 12.dp, top = 6.dp, bottom = 6.dp)) {
            Text(file.name, color = colors.onSecondaryContainer, fontSize = 14.sp, maxLines = 1, overflow = TextOverflow.MiddleEllipsis)
            if (!note.isNullOrEmpty()) Text(note, color = colors.onSecondaryContainer.copy(alpha = .75f), fontSize = 12.sp, lineHeight = 15.sp)
        }
        Box(Modifier.size(40.dp, 52.dp).clickable(enabled, onClick = remove).semantics { contentDescription = "Remove ${file.name}" }, Alignment.Center) {
            Text("×", color = colors.onSecondaryContainer, fontSize = 22.sp)
        }
    }
}
