package org.telegram.friends

import android.graphics.ImageDecoder
import android.media.MediaMetadataRetriever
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
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.isActive
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.io.File

private const val LONGEST = 900
internal val messagePictureCorner = 10.dp

private data class PictureKey(val path: String, val most: Int)

// In memory only, for pictures that a chat shows again while it scrolls.
private val pictures = object : LruCache<PictureKey, ImageBitmap>(48 * 1024 * 1024) {
    override fun sizeOf(key: PictureKey, value: ImageBitmap) = value.width * value.height * 4
}

/** A picture in a message: where it is, once it is, and the size that it shows at. */
internal data class MessagePicture(val path: String, val width: Int, val height: Int)

internal val pictureForms = setOf("jpg", "jpeg", "png", "webp", "heic", "gif")
private val sizes = LruCache<String, MessagePicture>(400)

internal fun privateFile(path: String, most: Long = 32L * 1024 * 1024) = File(path).canonicalFile.also {
    require(it.toPath().startsWith(FriendsHost.home.canonicalFile.toPath()) && it.isFile && it.length() <= most)
}

private fun formOf(name: String) = name.substringAfterLast('.', "").lowercase()

/** What [read] finds in a video, of any length. */
private fun <T> fromVideo(path: String, read: MediaMetadataRetriever.() -> T): T = MediaMetadataRetriever().run {
    try { setDataSource(privateFile(path, Long.MAX_VALUE).path); read() } finally { release() }
}

private fun MediaMetadataRetriever.number(key: Int) = extractMetadata(key)?.toIntOrNull() ?: 0

private fun MediaMetadataRetriever.videoDimensions(path: String): MessagePicture {
    val width = number(MediaMetadataRetriever.METADATA_KEY_VIDEO_WIDTH)
    val height = number(MediaMetadataRetriever.METADATA_KEY_VIDEO_HEIGHT)
    require(width > 0 && height > 0)
    return if (number(MediaMetadataRetriever.METADATA_KEY_VIDEO_ROTATION) % 180 != 0) MessagePicture(path, height, width)
    else MessagePicture(path, width, height)
}

// Only the start of the file is read here, so that the bubble has its size from the first frame.
private fun localPicture(path: String): MessagePicture? {
    val form = formOf(path)
    if (form !in pictureForms && form !in videoForms) return null
    sizes.get(path)?.let { return it }
    if (form in videoForms) return runCatching { fromVideo(path) { videoDimensions(path) } }.getOrNull()?.also { sizes.put(path, it) }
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
    formOf(item.optJSONObject("file")?.string("name").orEmpty()) in pictureForms || isVideo(item)

internal fun isVideo(item: JSONObject) = item.string("media") == "video" ||
    item.string("media").isEmpty() && formOf(item.optJSONObject("file")?.string("name").orEmpty()) in videoForms

// A Mac sends a picture of a note along with a voice message.
private fun pictureTransfer(item: JSONObject) = item.string("kind") == "transfer" && !isVoice(item)

private fun pictureThumbnail(item: JSONObject): MessagePicture? = item.optJSONObject("thumbnail")
    ?.let { MessagePicture(it.string("path"), it.optInt("width"), it.optInt("height")) }
    ?.takeIf { it.path.isNotBlank() || it.width > 0 }

/** Grouping only needs availability. The visible album resolves the original dimensions for its mosaic. */
internal fun hasAlbumPicture(item: JSONObject): Boolean = pictureTransfer(item) &&
    (pictureThumbnail(item) != null || localPicture(item.optJSONObject("file")?.string("path").orEmpty()) != null)

/** The picture itself once it is on this phone. A bubble can use advertised dimensions for its layout. */
internal fun messagePicture(item: JSONObject, thumbnailSizeFirst: Boolean = false): MessagePicture? {
    if (!pictureTransfer(item)) return null
    val thumbnail = pictureThumbnail(item)
    val path = item.optJSONObject("file")?.string("path").orEmpty()
    // The linked helper uses a 320×320 square when it does not know the photo's dimensions.
    if (thumbnailSizeFirst && thumbnail != null && thumbnail.width > 0 && thumbnail.height > 0 &&
        (path.isBlank() || thumbnail.width != 320 || thumbnail.height != 320) &&
        isPhotoOrVideo(item) && !isVideo(item) && !isSticker(item)) return thumbnail
    return localPicture(path) ?: thumbnail
}

private val pictureReads = mutableMapOf<PictureKey, CompletableDeferred<ImageBitmap?>>()

// Called on IO. Readers of the same path and size share the active decode, including a failed result.
private suspend fun readPicture(key: PictureKey): ImageBitmap? {
    val (path, most) = key
    val reading = CompletableDeferred<ImageBitmap?>()
    val pending = synchronized(pictureReads) {
        pictures.get(key)?.let { return it }
        pictureReads.getOrPut(key) { reading }
    }
    if (pending !== reading) return pending.await()?.also {
        if (currentCoroutineContext().isActive) pictures.put(key, it)
    }
    try {
        val result = runCatching {
            if (formOf(path) in videoForms) return@runCatching fromVideo(path) {
                val image = checkNotNull(getScaledFrameAtTime(0, MediaMetadataRetriever.OPTION_CLOSEST_SYNC, most, most)).asImageBitmap()
                if (sizes.get(path) == null) runCatching { videoDimensions(path) }.getOrNull()?.let { sizes.put(path, it) }
                image
            }
            val file = privateFile(path)
            ImageDecoder.decodeBitmap(ImageDecoder.createSource(file)) { decoder, info, _ ->
                val longest = maxOf(info.size.width, info.size.height)
                require(longest in 1..32768)
                if (longest > most) decoder.setTargetSize((info.size.width * most / longest).coerceAtLeast(1),
                    (info.size.height * most / longest).coerceAtLeast(1))
                decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
            }.asImageBitmap()
        }.getOrNull()
        if (result != null && currentCoroutineContext().isActive) pictures.put(key, result)
        reading.complete(result)
        return result
    } finally {
        reading.complete(null)
        synchronized(pictureReads) { pictureReads.remove(key) }
    }
}

/** A fixed-size preview needs candidate files, with no measurement of their original bounds. */
internal fun previewPaths(item: JSONObject): List<String> {
    if (item.string("kind") != "transfer" || isVoice(item)) return emptyList()
    val file = item.optJSONObject("file")?.string("path").orEmpty()
    val thumbnail = item.optJSONObject("thumbnail")?.string("path").orEmpty()
    val original = file.takeIf { formOf(it) in pictureForms || formOf(it) in videoForms }.orEmpty()
    return listOf(original, thumbnail).filter(String::isNotBlank).distinct()
}

/** A fixed preview tries its original first. Both candidates share the existing off-thread cache. */
@Composable
internal fun rememberFixedPicture(paths: List<String>, most: Int): ImageBitmap? {
    val keys = remember(paths, most) { paths.map { PictureKey(it, most) } }
    val picture = remember(keys) { mutableStateOf(keys.firstNotNullOfOrNull(pictures::get)) }
    LaunchedEffect(keys) {
        val first = keys.firstOrNull() ?: return@LaunchedEffect
        picture.value = pictures.get(first)
            ?: withContext(Dispatchers.IO) {
                keys.firstNotNullOfOrNull {
                    ensureActive()
                    readPicture(it)
                }
            }
    }
    return picture.value
}

/** Hold the thumbnail independently while the original is loading or could not be decoded. */
@Composable
internal fun rememberMessageImage(item: JSONObject, most: Int = LONGEST): ImageBitmap? =
    if (item.string("kind") != "transfer" || isVoice(item)) null else key(item.string("item_id")) {
        val thumbnail = item.optJSONObject("thumbnail")?.string("path").orEmpty()
        val file = item.optJSONObject("file")?.string("path").orEmpty()
        val original = file.takeIf { formOf(it) in pictureForms || formOf(it) in videoForms }.orEmpty()
        val full = rememberPicture(original.takeUnless { it == thumbnail }.orEmpty(), most)
        val small = rememberPicture(if (full == null) thumbnail else "", most)
        full ?: small
    }

/** A small picture from this app's own storage. Null until it is read, or when it can't be. */
@Composable
internal fun rememberPicture(path: String, most: Int = LONGEST): ImageBitmap? {
    val key = PictureKey(path, most)
    val picture = remember(key) { mutableStateOf(if (path.isBlank()) null else pictures.get(key)) }
    LaunchedEffect(key) {
        if (path.isBlank() || picture.value != null) return@LaunchedEffect
        picture.value = withContext(Dispatchers.IO) { readPicture(key) }
    }
    return picture.value
}

/** On the picture of one that isn't here yet: a tap gets it. */
@Composable
private fun ToLoad(size: String) = Surface(shape = RoundedCornerShape(24.dp), color = Color.Black.copy(alpha = .5f), contentColor = Color.White) {
    Row(Modifier.padding(10.dp), Arrangement.spacedBy(5.dp), Alignment.CenterVertically) {
        Icon(androidx.compose.ui.res.painterResource(R.drawable.msg_download), "Not here yet", Modifier.size(28.dp))
        if (size.isNotBlank()) Text(size, Modifier.padding(end = 4.dp), fontSize = 13.sp)
    }
}

/** How large a photo or video stands in a message. */
internal fun pictureSize(shown: MessagePicture): Modifier {
    val ratio = (shown.width.coerceAtLeast(1).toFloat() / shown.height.coerceAtLeast(1)).coerceIn(.4f, 2.6f)
    return Modifier.width((if (ratio >= .86f) 270.dp else 312.dp * ratio).coerceAtLeast(120.dp)).aspectRatio(ratio)
}

/** The picture of a photo or video, in its place and size before it is read, so that nothing moves. A tap opens or gets it, only a
 *  long press shows the [menu]. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
internal fun PictureContent(item: JSONObject, shown: MessagePicture, open: (() -> Unit)?, doubleTap: (() -> Unit)?,
                            openFrom: ((BubblePicture) -> Unit)? = null, menu: () -> Unit) {
    val picture = rememberMessageImage(item)
    val view = if (openFrom != null && picture != null) LocalView.current else null
    val source = view?.let { remember(it, item.string("item_id")) { PicturePlace(it) } }
    if (source != null) DisposableEffect(source) { onDispose { source.coordinates = null } }
    val position = if (source == null) Modifier else Modifier.onGloballyPositioned { source.coordinates = it }
    val video = isVideo(item)
    val progress = item.optJSONObject("progress")
    val waiting = progress == null && !hasFile(item) &&
        (item.optJSONObject("get") != null || item.entries("actions").any { it.string("action") in downloads })
    Box(Modifier.padding(top = 2.dp, bottom = 3.dp).then(pictureSize(shown))
        .then(position).clip(RoundedCornerShape(messagePictureCorner)).background(LocalContentColor.current.copy(alpha = .08f))
        .combinedClickable(onClickLabel = if (open == null) null else if (waiting) (if (video) "Get this video" else "Get this photo") else "Open",
            onLongClickLabel = "Message options", onLongClick = menu, onDoubleClick = doubleTap, onClick = {
                val insets = view?.let(ViewCompat::getRootWindowInsets)
                if (source != null && picture != null && openFrom != null &&
                    insets?.isVisible(WindowInsetsCompat.Type.ime()) == false && android.animation.ValueAnimator.areAnimatorsEnabled()) {
                    openFrom(BubblePicture(source, picture))
                } else open?.invoke()
            }),
        contentAlignment = Alignment.Center) {
        if (picture != null) Image(picture, mediaName(item).ifBlank { if (video) "Video" else "Photo" },
            Modifier.fillMaxSize().then(if (source == null) Modifier else Modifier.graphicsLayer {
                alpha = if (source.away) 0f else 1f
            }), ContentScale.Crop)
        if (waiting) ToLoad(item.optJSONObject("file")?.string("size_label").orEmpty())
        else if (progress != null || video && hasFile(item)) Surface(shape = androidx.compose.foundation.shape.CircleShape,
            color = Color.Black.copy(alpha = .5f), contentColor = Color.White) {
            val sign = Modifier.padding(10.dp).size(28.dp)
            if (progress?.optBoolean("determinate") == true) CircularProgressIndicator(
                { progress.optDouble("fraction", 0.0).toFloat().coerceIn(.03f, 1f) }, sign, Color.White, 2.5.dp, Color.White.copy(alpha = .3f))
            else if (progress != null) CircularProgressIndicator(sign, Color.White, 2.5.dp)
            else Icon(androidx.compose.ui.res.painterResource(R.drawable.ic_play), null, sign)
        }
        // Says that it is a video, also while nothing of it is here.
        if (video) Row(Modifier.align(Alignment.TopStart).padding(6.dp).background(Color.Black.copy(alpha = .5f), RoundedCornerShape(9.dp))
            .padding(horizontal = 6.dp, vertical = 2.dp), Arrangement.spacedBy(3.dp), Alignment.CenterVertically) {
            val length = item.optLong("duration_ms")
            Icon(androidx.compose.ui.res.painterResource(R.drawable.ic_play), null, Modifier.size(12.dp), Color.White)
            Text(if (length > 0) voiceTime(length).asLabel() else "Video", color = Color.White, fontSize = 12.sp)
        }
    }
}
