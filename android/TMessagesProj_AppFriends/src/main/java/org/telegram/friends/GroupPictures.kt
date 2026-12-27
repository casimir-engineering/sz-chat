package org.telegram.friends

import android.graphics.Bitmap
import android.graphics.BitmapShader
import android.graphics.Canvas
import android.graphics.ImageDecoder
import android.graphics.Matrix
import android.graphics.Paint
import android.graphics.Shader
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import app.shenzhen.friends.plugin.FriendsHost
import org.json.JSONObject

/** The groups' own pictures, for places that show a group while the list of chats is closed. */
internal object GroupPictures {
    private var all by mutableStateOf<Map<String, JSONObject>>(emptyMap())

    fun install() = FriendsHost.keep("groups", "groups") { data ->
        all = data?.entries("groups").orEmpty().mapNotNull { row ->
            row.optJSONObject("avatar")?.takeIf { it.string("kind") == "image" }?.let { row.string("group_id") to it }
        }.toMap()
        MessageNotifications.picturesChanged()
        if (data != null) MessageNotifications.groupsChanged(data.entries("groups"))
    }

    fun of(group: String): JSONObject? = all[group]
}

/** A picture cut to a circle, or null when there is none that can be read. */
internal fun roundPicture(path: String, size: Int): Bitmap? = runCatching {
    val picture = ImageDecoder.decodeBitmap(ImageDecoder.createSource(privateFile(path))) { decoder, info, _ ->
        val shortest = minOf(info.size.width, info.size.height)
        if (shortest > size) decoder.setTargetSize((info.size.width.toLong() * size / shortest).toInt().coerceAtLeast(1),
            (info.size.height.toLong() * size / shortest).toInt().coerceAtLeast(1))
        decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
    }
    val scale = size / minOf(picture.width, picture.height).toFloat()
    Bitmap.createBitmap(size, size, Bitmap.Config.ARGB_8888).also { image ->
        val paint = Paint(Paint.ANTI_ALIAS_FLAG or Paint.FILTER_BITMAP_FLAG)
        paint.shader = BitmapShader(picture, Shader.TileMode.CLAMP, Shader.TileMode.CLAMP).apply {
            setLocalMatrix(Matrix().apply {
                setScale(scale, scale)
                postTranslate((size - picture.width * scale) / 2, (size - picture.height * scale) / 2)
            })
        }
        Canvas(image).drawCircle(size / 2f, size / 2f, size / 2f, paint)
    }
}.getOrNull()
