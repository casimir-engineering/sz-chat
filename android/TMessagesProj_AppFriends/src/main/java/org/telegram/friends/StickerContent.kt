package org.telegram.friends

import android.graphics.ImageDecoder
import android.graphics.drawable.AnimatedImageDrawable
import android.graphics.drawable.Drawable
import android.widget.ImageView
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.DpSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONObject

internal fun isSticker(item: JSONObject) = item.optBoolean("sticker") && item.string("kind") == "transfer" || comingSticker(item) != null

/** The place for a sticker whose picture isn't here yet, where only its message is. */
internal fun comingSticker(item: JSONObject): MessagePicture? =
    item.optJSONObject("coming")?.takeIf { it.string("kind") == "sticker" }?.let { MessagePicture("", it.optInt("width"), it.optInt("height")) }

// Whether its picture is on its way, and not given up.
private fun onItsWay(item: JSONObject) = item.optJSONObject("progress") != null || item.optJSONObject("coming")?.string("state") == "waiting"

/** How wide a chat is for what stands in it. On a tablet as wide as it is held upright, so that lines stay short enough to read. */
@Composable
internal fun chatWidth(): Dp = LocalConfiguration.current.run { if (smallestScreenWidthDp >= 600) minOf(screenWidthDp, screenHeightDp) else screenWidthDp }.dp

/** Half as wide as the chat, but no larger than its pixels allow: many are small pictures that would turn soft. */
@Composable
internal fun stickerSize(shown: MessagePicture): DpSize {
    val ratio = (shown.width.coerceAtLeast(1).toFloat() / shown.height.coerceAtLeast(1)).coerceIn(.25f, 4f)
    val most = chatWidth() * if (LocalConfiguration.current.smallestScreenWidthDp >= 600) .4f else .5f
    val longest = with(LocalDensity.current) { maxOf(shown.width, shown.height).toDp() }.coerceIn(minOf(160.dp, most), most)
    return if (ratio >= 1f) DpSize(longest, longest / ratio) else DpSize(longest * ratio, longest)
}

private class Sticker(val picture: Drawable, val filled: Boolean)

// Whether it has a background of its own up to its corners. One without is drawn as it is.
private fun filled(path: String): Boolean {
    val small = ImageDecoder.decodeBitmap(ImageDecoder.createSource(privateFile(path))) { decoder, _, _ ->
        decoder.setTargetSize(24, 24)
        decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
    }
    return listOf(1 to 1, 22 to 1, 1 to 22, 22 to 22).all { (x, y) -> small.getPixel(x, y) ushr 24 > 250 }
}

private val corners = RoundedCornerShape(12.dp)

/** Keeps the place of a sticker until its picture is here. */
@Composable
private fun StickerPlace(moving: Boolean, label: String, modifier: Modifier) {
    val color = MaterialTheme.colorScheme.onSurface
    val light = if (moving) rememberInfiniteTransition(label = "Sticker").animateFloat(.05f, .11f,
        infiniteRepeatable(tween(900), RepeatMode.Reverse), label = "Sticker") else remember { mutableFloatStateOf(.07f) }
    Box(modifier.drawBehind { drawRect(color, alpha = light.value) }.semantics { contentDescription = "Sticker" }, Alignment.Center) {
        if (label.isNotBlank()) Text(label, fontSize = 14.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

/** A sticker, moving if it can. It rests while nobody sees it: the view tells the picture. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
internal fun StickerContent(item: JSONObject, shown: MessagePicture, size: DpSize, menu: () -> Unit) {
    val edge = with(LocalDensity.current) { maxOf(size.width, size.height).roundToPx() }
    val sticker by produceState<Sticker?>(null, shown.path, edge) {
        value = if (shown.path.isBlank()) null else withContext(Dispatchers.IO) {
            runCatching {
                val picture = ImageDecoder.decodeDrawable(ImageDecoder.createSource(privateFile(shown.path))) { decoder, info, _ ->
                    val longest = maxOf(info.size.width, info.size.height)
                    require(longest in 1..8192)
                    if (longest > edge) decoder.setTargetSize((info.size.width * edge / longest).coerceAtLeast(1),
                        (info.size.height * edge / longest).coerceAtLeast(1))
                }
                Sticker(picture, runCatching { filled(shown.path) }.getOrDefault(false))
            }.getOrNull()
        }
    }
    val taps = Modifier.combinedClickable(onClickLabel = "Message options", onLongClickLabel = "Message options", onLongClick = menu, onClick = menu)
    if (shown.path.isBlank()) return StickerPlace(onItsWay(item), item.optJSONObject("coming")?.string("label").orEmpty(), Modifier.size(size).clip(corners).then(taps))
    val picture = sticker?.picture
    AndroidView({ ImageView(it).apply { scaleType = ImageView.ScaleType.FIT_CENTER; contentDescription = "Sticker" } },
        Modifier.size(size).then(if (sticker?.filled == true) Modifier.clip(corners) else Modifier).then(taps),
        update = { view ->
            if (view.drawable !== picture) {
                view.setImageDrawable(picture)
                (picture as? AnimatedImageDrawable)?.start()
            }
        })
}
