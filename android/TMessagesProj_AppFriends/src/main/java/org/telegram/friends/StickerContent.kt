package org.telegram.friends

import android.graphics.ImageDecoder
import android.graphics.drawable.AnimatedImageDrawable
import android.graphics.drawable.Drawable
import android.widget.ImageView
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONObject

internal fun isSticker(item: JSONObject) = item.optBoolean("sticker") && item.string("kind") == "transfer"

/** A sticker, moving if it can. It rests while nobody sees it: the view tells the picture. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
internal fun StickerContent(shown: MessagePicture, menu: () -> Unit) {
    val ratio = (shown.width.coerceAtLeast(1).toFloat() / shown.height.coerceAtLeast(1)).coerceIn(.4f, 2.6f)
    val width = if (ratio >= 1f) 160.dp else 160.dp * ratio
    val edge = with(LocalDensity.current) { 160.dp.roundToPx() }
    val picture by produceState<Drawable?>(null, shown.path, edge) {
        value = if (shown.path.isBlank()) null else withContext(Dispatchers.IO) {
            runCatching {
                ImageDecoder.decodeDrawable(ImageDecoder.createSource(privateFile(shown.path))) { decoder, info, _ ->
                    val longest = maxOf(info.size.width, info.size.height)
                    require(longest in 1..8192)
                    if (longest > edge) decoder.setTargetSize((info.size.width * edge / longest).coerceAtLeast(1),
                        (info.size.height * edge / longest).coerceAtLeast(1))
                }
            }.getOrNull()
        }
    }
    AndroidView({ ImageView(it).apply { scaleType = ImageView.ScaleType.FIT_CENTER; contentDescription = "Sticker" } },
        Modifier.width(width).aspectRatio(ratio).combinedClickable(onClickLabel = "Message options",
            onLongClickLabel = "Message options", onLongClick = menu, onClick = menu),
        update = { view ->
            if (view.drawable !== picture) {
                view.setImageDrawable(picture)
                (picture as? AnimatedImageDrawable)?.start()
            }
        })
}
