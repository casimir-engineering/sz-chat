package org.telegram.friends

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Rect
import android.util.DisplayMetrics
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import org.json.JSONObject

/** An icon that a folder or a group can have as its picture. The name is spoken by screen readers. */
internal class PictureIcon(val name: String, val drawing: Int)

internal class PictureColor(val name: String, val color: Color)

/** How much of the picture's width the icon takes. */
internal const val ICON_SHARE = .5f

internal val pictureColors = listOf(
    PictureColor("Blue", Color(0xFF2F74B5)), PictureColor("Teal", Color(0xFF1E786A)),
    PictureColor("Green", Color(0xFF3F8440)), PictureColor("Orange", Color(0xFFB8601A)),
    PictureColor("Red", Color(0xFFC04343)), PictureColor("Pink", Color(0xFFA8447F)),
    PictureColor("Purple", Color(0xFF764F9D)), PictureColor("Gray", Color(0xFF5D6773)))

internal val pictureIcons = listOf(
    PictureIcon("Work", R.drawable.msg_jobtitle), PictureIcon("Office", R.drawable.msg_work),
    PictureIcon("Home", R.drawable.picture_home), PictureIcon("Family", R.drawable.msg_groups),
    PictureIcon("Person", R.drawable.msg_contacts), PictureIcon("Smile", R.drawable.msg_smile_status),
    PictureIcon("Heart", R.drawable.msg_input_like), PictureIcon("Star", R.drawable.msg_fave),
    PictureIcon("Gift", R.drawable.msg_input_gift), PictureIcon("Food", R.drawable.msg_emoji_food),
    PictureIcon("Shopping", R.drawable.menu_shop), PictureIcon("Money", R.drawable.menu_cashtag),
    PictureIcon("Bank card", R.drawable.msg_payment_card), PictureIcon("Travel", R.drawable.picture_plane),
    PictureIcon("Car", R.drawable.msg_emoji_travel), PictureIcon("Delivery", R.drawable.msg_payment_delivery),
    PictureIcon("Place", R.drawable.msg_location), PictureIcon("Map", R.drawable.msg_map),
    PictureIcon("World", R.drawable.msg_language), PictureIcon("Mountains", R.drawable.msg_satellite),
    PictureIcon("Sun", R.drawable.msg_brightness_high), PictureIcon("School", R.drawable.picture_school),
    PictureIcon("Notes", R.drawable.menu_intro), PictureIcon("Tasks", R.drawable.msg_log),
    PictureIcon("Calendar", R.drawable.msg_calendar2), PictureIcon("Clock", R.drawable.msg_recent),
    PictureIcon("Health", R.drawable.msg_report_drugs), PictureIcon("Pets", R.drawable.msg_emoji_cat),
    PictureIcon("Sport", R.drawable.msg_emoji_activities), PictureIcon("Games", R.drawable.menu_random),
    PictureIcon("Music", R.drawable.files_music), PictureIcon("Theater", R.drawable.msg_mask),
    PictureIcon("Camera", R.drawable.msg_camera), PictureIcon("Art", R.drawable.msg_palette),
    PictureIcon("Tools", R.drawable.picture_tools), PictureIcon("Gear", R.drawable.msg_settings),
    PictureIcon("Computer", R.drawable.msg2_devices), PictureIcon("Robot", R.drawable.msg_bot),
    PictureIcon("Ideas", R.drawable.msg_emoji_objects), PictureIcon("Charts", R.drawable.msg_stats),
    PictureIcon("News", R.drawable.msg_channel), PictureIcon("Mail", R.drawable.msg2_email),
    PictureIcon("Phone", R.drawable.msg_calls), PictureIcon("Lock", R.drawable.msg_secret),
    PictureIcon("Key", R.drawable.msg_permissions), PictureIcon("Fire", R.drawable.filled_fire),
    PictureIcon("Energy", R.drawable.msg2_battery), PictureIcon("Flag", R.drawable.msg_emoji_flags))

/** The icon on its color, drawn into an ordinary picture. */
internal fun iconPicture(context: Context, icon: PictureIcon, color: PictureColor): JSONObject {
    val side = 256
    val image = Bitmap.createBitmap(side, side, Bitmap.Config.ARGB_8888)
    try {
        val canvas = Canvas(image)
        canvas.drawColor(color.color.toArgb())
        val drawing = checkNotNull(context.resources.getDrawableForDensity(icon.drawing, DisplayMetrics.DENSITY_XXXHIGH, context.theme)).mutate()
        drawing.setTint(android.graphics.Color.WHITE)
        // Not every icon is square.
        val scale = side * ICON_SHARE / maxOf(drawing.intrinsicWidth, drawing.intrinsicHeight)
        val width = (drawing.intrinsicWidth * scale).toInt()
        val height = (drawing.intrinsicHeight * scale).toInt()
        drawing.setBounds((side - width) / 2, (side - height) / 2, (side + width) / 2, (side + height) / 2)
        drawing.draw(canvas)
        return JSONObject().put("kind", "image").put("data_base64", profileJpeg(image, Rect(0, 0, side, side)))
    } finally { image.recycle() }
}
