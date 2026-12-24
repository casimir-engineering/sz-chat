package org.telegram.friends

import android.graphics.ImageDecoder
import android.util.LruCache
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.unit.dp
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.io.File

private const val LONGEST = 900

// In memory only, for pictures that a chat shows again while it scrolls.
private val pictures = object : LruCache<String, ImageBitmap>(48 * 1024 * 1024) {
    override fun sizeOf(key: String, value: ImageBitmap) = value.width * value.height * 4
}

/** A picture in a message: where it is, once it is, and the size that it shows at. */
internal data class MessagePicture(val path: String, val width: Int, val height: Int)

internal val pictureForms = setOf("jpg", "jpeg", "png", "webp", "heic", "gif")
private val sizes = LruCache<String, MessagePicture>(400)

internal fun privateFile(path: String) = File(path).canonicalFile.also {
    require(it.toPath().startsWith(FriendsHost.home.canonicalFile.toPath()) && it.isFile && it.length() <= 32L * 1024 * 1024)
}

// Only the start of the file is read here, so that the bubble has its size from the first frame.
private fun localPicture(path: String): MessagePicture? {
    if (path.substringAfterLast('.', "").lowercase() !in pictureForms) return null
    sizes.get(path)?.let { return it }
    return runCatching {
        val file = privateFile(path)
        val bounds = android.graphics.BitmapFactory.Options().apply { inJustDecodeBounds = true }
        android.graphics.BitmapFactory.decodeFile(file.path, bounds)
        require(bounds.outWidth > 0 && bounds.outHeight > 0)
        val turned = runCatching { android.media.ExifInterface(file).getAttributeInt(android.media.ExifInterface.TAG_ORIENTATION, 1) }
            .getOrDefault(1) in 5..8
        MessagePicture(path, if (turned) bounds.outHeight else bounds.outWidth, if (turned) bounds.outWidth else bounds.outHeight)
    }.getOrNull()?.also { sizes.put(path, it) }
}

/** Whether the picture says all there is, unlike that of a document, which needs its name beside it. */
internal fun isPhotoOrVideo(item: JSONObject) = item.string("media") in setOf("photo", "video") ||
    item.optJSONObject("file")?.string("name").orEmpty().substringAfterLast('.', "").lowercase() in pictureForms

/** The picture itself once it is on this phone. Before that, the small one that came with it. */
internal fun messagePicture(item: JSONObject): MessagePicture? {
    // A Mac sends a picture of a note along with a voice message.
    if (item.string("kind") != "transfer" || isVoice(item)) return null
    return localPicture(item.optJSONObject("file")?.string("path").orEmpty())
        ?: item.optJSONObject("thumbnail")?.let { MessagePicture(it.string("path"), it.optInt("width"), it.optInt("height")) }
            ?.takeIf { it.path.isNotBlank() || it.width > 0 }
}

/** A small picture from this app's own storage. Null until it is read, or when it can't be. */
@Composable
internal fun rememberPicture(path: String, most: Int = LONGEST): ImageBitmap? {
    val key = if (most == LONGEST) path else "$path|$most"
    val picture = remember(key) { mutableStateOf(if (path.isBlank()) null else pictures.get(key)) }
    LaunchedEffect(key) {
        if (path.isBlank() || picture.value != null ) return@LaunchedEffect
        picture.value = withContext(Dispatchers.IO) {
            runCatching {
                val file = privateFile(path)
                ImageDecoder.decodeBitmap(ImageDecoder.createSource(file)) { decoder, info, _ ->
                    val longest = maxOf(info.size.width, info.size.height)
                    require(longest in 1..32768)
                    if (longest > most) decoder.setTargetSize((info.size.width * most / longest).coerceAtLeast(1),
                        (info.size.height * most / longest).coerceAtLeast(1))
                    decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
                }.asImageBitmap()
            }.getOrNull()
        }?.also { pictures.put(key, it) }
    }
    return picture.value
}

/** The picture of a photo or video, in its place and size before it is read, so that nothing moves. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
internal fun PictureContent(item: JSONObject, shown: MessagePicture, open: (() -> Unit)?, menu: () -> Unit) {
    val ratio = (shown.width.coerceAtLeast(1).toFloat() / shown.height.coerceAtLeast(1)).coerceIn(.4f, 2.6f)
    val wide = if (ratio >= .86f) 270.dp else 312.dp * ratio
    val picture = rememberPicture(shown.path)
    Box(Modifier.padding(top = 2.dp, bottom = 3.dp).width(wide.coerceAtLeast(120.dp)).aspectRatio(ratio)
        .clip(RoundedCornerShape(10.dp)).background(LocalContentColor.current.copy(alpha = .08f))
        .combinedClickable(onClickLabel = if (open == null) "Message options" else "Open",
            onLongClickLabel = "Message options", onLongClick = menu, onClick = open ?: menu),
        contentAlignment = Alignment.Center) {
        if (picture != null) Image(picture, mediaName(item).ifBlank { "Photo" }, Modifier.fillMaxSize(), ContentScale.Crop)
        if (item.string("media") == "video") Surface(shape = androidx.compose.foundation.shape.CircleShape,
            color = Color.Black.copy(alpha = .5f), contentColor = Color.White) {
            Icon(androidx.compose.ui.res.painterResource(R.drawable.ic_play), null, Modifier.padding(10.dp).size(28.dp))
        }
    }
}
