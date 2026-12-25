package org.telegram.friends

import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.media.ExifInterface
import android.net.Uri
import android.os.Build
import android.view.ActionMode
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import android.webkit.MimeTypeMap
import android.widget.EditText
import androidx.core.view.ContentInfoCompat
import androidx.core.view.ViewCompat
import androidx.core.view.inputmethod.EditorInfoCompat
import androidx.core.view.inputmethod.InputConnectionCompat
import app.shenzhen.friends.plugin.FriendsHost
import java.io.File

/**
 * Pictures given to a message field: pasted, from the keyboard, or dropped on it. Whoever takes them keeps [source]
 * until they are read, because the right to read them ends with it.
 */
internal class GivenPictures(val uris: List<Uri>, val source: Any)

/** A message field that takes pictures besides text. */
internal class MessageField(context: Context) : EditText(context) {
    /** Null: the field takes text only. */
    var take: ((GivenPictures) -> Unit)? = null
        set(value) {
            if ((field == null) != (value == null)) ViewCompat.setOnReceiveContentListener(this, if (value == null) null else arrayOf("image/*"),
                if (value == null) null else { _, content -> receive(content) })
            field = value
        }

    /** Told where the cursor is, or -1 while text is selected. */
    var moved: ((Int) -> Unit)? = null

    override fun onSelectionChanged(start: Int, end: Int) {
        super.onSelectionChanged(start, end)
        moved?.invoke(if (start == end) end else -1)
    }

    private var menu: ActionMode? = null

    override fun startActionMode(callback: ActionMode.Callback, type: Int): ActionMode? =
        super.startActionMode(callback, type).also { menu = it }

    private fun picture(item: ClipData.Item, about: ClipDescription): Boolean {
        val uri = item.uri?.takeIf { it.scheme == "content" } ?: return false
        val type = runCatching { context.contentResolver.getType(uri) }.getOrNull()
        return type?.startsWith("image/") ?: about.hasMimeType("image/*")
    }

    // What isn't a picture goes on to the field as ever.
    private fun receive(content: ContentInfoCompat): ContentInfoCompat? {
        val about = content.clip.description
        val split = content.partition { picture(it, about) }
        val pictures = split.first ?: return content
        take?.invoke(GivenPictures((0 until pictures.clip.itemCount).mapNotNull { pictures.clip.getItemAt(it).uri }, content))
        // The system closes the menu by itself only once text has changed.
        menu?.finish()
        menu = null
        return split.second
    }

    // From Android 12 on the system hands all of this to the listener by itself.
    override fun onCreateInputConnection(attributes: EditorInfo): InputConnection? {
        val connection = super.onCreateInputConnection(attributes) ?: return null
        if (Build.VERSION.SDK_INT >= 31 || take == null) return connection
        EditorInfoCompat.setContentMimeTypes(attributes, arrayOf("image/*"))
        return InputConnectionCompat.createWrapper(this, connection, attributes)
    }

    override fun onTextContextMenuItem(id: Int): Boolean {
        if (Build.VERSION.SDK_INT < 31 && take != null && (id == android.R.id.paste || id == android.R.id.pasteAsPlainText)) {
            val clip = context.getSystemService(ClipboardManager::class.java)?.primaryClip
            if (clip != null && (0 until clip.itemCount).any { picture(clip.getItemAt(it), clip.description) }) {
                receive(ContentInfoCompat.Builder(clip, ContentInfoCompat.SOURCE_CLIPBOARD).build())
                return true
            }
        }
        return super.onTextContextMenuItem(id)
    }
}

/** Copies of [given] in a folder of their own, as for attached files, without the place where they were taken. */
internal fun keepPictures(context: Context, given: GivenPictures): List<File> {
    val folder = FriendsHost.newOutgoingFolder()
    try {
        return given.uris.mapIndexed { index, uri ->
            val type = context.contentResolver.getType(uri).orEmpty()
            val form = when (type) { "image/heif" -> "heic"; else -> MimeTypeMap.getSingleton().getExtensionFromMimeType(type).orEmpty() }
            val place = File(folder, index.toString()).apply { mkdirs() }
            val name = if (index == 0) "Picture" else "Picture ${index + 1}"
            val raw = File(place, "$name.${form.ifEmpty { "img" }}")
            checkNotNull(context.contentResolver.openInputStream(uri)).use { input -> raw.outputStream().use { input.copyTo(it) } }
            check(raw.length() > 0)
            if (form in pictureForms && withoutPlace(raw)) raw
            else File(place, "$name.jpg.part").let { part ->
                jpeg(raw, part, 4096)
                raw.delete()
                File(place, "$name.jpg").also { check(part.renameTo(it)) }
            }
        }
    } catch (failure: Exception) {
        folder.deleteRecursively()
        throw failure
    }
}

private val placeTags = listOf("VersionID", "LatitudeRef", "Latitude", "LongitudeRef", "Longitude", "AltitudeRef", "Altitude", "TimeStamp",
    "Satellites", "Status", "MeasureMode", "DOP", "SpeedRef", "Speed", "TrackRef", "Track", "ImgDirectionRef", "ImgDirection", "MapDatum",
    "DestLatitudeRef", "DestLatitude", "DestLongitudeRef", "DestLongitude", "DestBearingRef", "DestBearing", "DestDistanceRef",
    "DestDistance", "ProcessingMethod", "AreaInformation", "DateStamp", "Differential").map { "GPS$it" }

/** Whether the file now says nothing about the place. False: it does, and can't be changed. */
private fun withoutPlace(file: File): Boolean {
    if (file.extension == "gif") return true // Has no such notes.
    fun noted() = ExifInterface(file.path).let { notes -> placeTags.any { notes.getAttribute(it) != null } }
    return runCatching {
        if (!noted()) return true
        ExifInterface(file.path).apply { placeTags.forEach { setAttribute(it, null) } }.saveAttributes()
        !noted()
    }.getOrDefault(false)
}
