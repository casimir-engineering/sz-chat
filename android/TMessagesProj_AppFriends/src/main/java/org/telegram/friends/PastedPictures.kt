package org.telegram.friends

import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.graphics.drawable.Drawable
import android.media.ExifInterface
import android.net.Uri
import android.os.Build
import android.text.TextUtils
import android.view.ActionMode
import android.view.accessibility.AccessibilityNodeInfo
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import android.webkit.MimeTypeMap
import android.widget.EditText
import androidx.core.view.ContentInfoCompat
import androidx.core.view.ViewCompat
import androidx.core.view.doOnPreDraw
import androidx.core.view.inputmethod.EditorInfoCompat
import androidx.core.view.inputmethod.InputConnectionCompat
import app.shenzhen.friends.plugin.FriendsHost
import java.io.File
import java.io.RandomAccessFile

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

    private var revealScheduled = false

    override fun onTextChanged(text: CharSequence?, start: Int, lengthBefore: Int, lengthAfter: Int) {
        super.onTextChanged(text, start, lengthBefore, lengthAfter)
        if (!isFocused || !isAttachedToWindow || revealScheduled) return
        revealScheduled = true
        doOnPreDraw {
            revealScheduled = false
            val lines = layout ?: return@doOnPreDraw
            val caret = selectionEnd
            if (!isFocused || caret != selectionStart || caret !in 0..lines.text.length) return@doOnPreDraw
            val line = lines.getLineForOffset(caret)
            val room = height - extendedPaddingTop - extendedPaddingBottom
            // A wrap can move the caret even when the capped editor does not grow.
            if (room > 0 && (lines.getLineTop(line) < scrollY || lines.getLineBottom(line) > scrollY + room)) {
                bringPointIntoView(caret)
            }
        }
    }

    override fun onDetachedFromWindow() {
        revealScheduled = false
        super.onDetachedFromWindow()
    }

    /** Told where the cursor is, or -1 while text is selected. */
    var moved: ((Int) -> Unit)? = null

    override fun onSelectionChanged(start: Int, end: Int) {
        super.onSelectionChanged(start, end)
        moved?.invoke(if (start == end) end else -1)
    }

    /** What the empty field says. It stays in one line: a long name in it would make the field higher. */
    var says = ""
        set(value) { if (field != value) { field = value; requestLayout() } }
    private var fitting = false

    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
        val room = MeasureSpec.getSize(widthMeasureSpec) - totalPaddingLeft - totalPaddingRight - 1
        val line = if (MeasureSpec.getMode(widthMeasureSpec) == MeasureSpec.UNSPECIFIED || room <= 0) says
            else TextUtils.ellipsize(says, paint, room.toFloat(), TextUtils.TruncateAt.END).toString()
        // It is being measured right now, so it needn't ask for that again.
        if (hint?.toString() != line) { fitting = true; hint = line; fitting = false }
        super.onMeasure(widthMeasureSpec, heightMeasureSpec)
    }

    override fun requestLayout() { if (!fitting) super.requestLayout() }

    override fun onInitializeAccessibilityNodeInfo(info: AccessibilityNodeInfo) {
        super.onInitializeAccessibilityNodeInfo(info)
        info.hintText = says
        if (text.isNullOrEmpty()) info.text = says
    }

    private var marked = 0

    /** The color of the cursor, its handles and, paler, of selected text. */
    fun mark(color: Int) {
        if (marked == color) return
        marked = color
        highlightColor = color and 0xFFFFFF or (0x59 shl 24)
        fun tinted(drawable: Drawable?) = drawable?.mutate()?.apply { setTint(color) }
        tinted(textCursorDrawable)?.let { setTextCursorDrawable(it) }
        tinted(textSelectHandle)?.let { setTextSelectHandle(it) }
        tinted(textSelectHandleLeft)?.let { setTextSelectHandleLeft(it) }
        tinted(textSelectHandleRight)?.let { setTextSelectHandleRight(it) }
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
internal fun keepPictures(context: Context, given: GivenPictures, folder: File = FriendsHost.newOutgoingFolder()): List<File> {
    try {
        val kept = given.uris.mapIndexed { index, uri ->
            val type = context.contentResolver.getType(uri).orEmpty()
            if (type.startsWith("video/")) return@mapIndexed keepVideo(context, uri, type, File(folder, index.toString()).apply { mkdirs() })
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
        given.uris.forEach { forgetShot(context, it) }
        return kept
    } catch (failure: Exception) {
        folder.deleteRecursively()
        throw failure
    }
}

private fun keepVideo(context: Context, uri: Uri, type: String, place: File): File {
    val form = when (type) { "video/quicktime" -> "mov"; "video/x-matroska" -> "mkv"; else -> MimeTypeMap.getSingleton().getExtensionFromMimeType(type) }
    val video = File(place, "Video.${form?.takeIf { it in videoForms } ?: "mp4"}")
    checkNotNull(context.contentResolver.openInputStream(uri)).use { input -> video.outputStream().use { input.copyTo(it) } }
    check(video.length() > 0)
    videoWithoutPlace(video)
    return video
}

private val spot = Regex("""[+-]\d{1,2}\.\d+[+-]\d{1,3}\.\d+(?:[+-][\d.]+)?""")

/** Blanks where a video was taken. Cameras write it as text, or as a "loci" part, into the "moov" part at the start or the end of the file. */
private fun videoWithoutPlace(file: File) = RandomAccessFile(file, "rw").use { all ->
    var at = 0L
    while (at + 8 <= all.length()) {
        all.seek(at)
        val short = all.readInt().toLong() and 0xffffffffL
        val name = ByteArray(4).also(all::readFully).toString(Charsets.ISO_8859_1)
        val head = if (short == 1L) 16 else 8
        val size = when (short) { 0L -> all.length() - at; 1L -> all.readLong(); else -> short }
        if (size < head || at + size > all.length()) return@use
        if (name == "moov" && size <= 64 * 1024 * 1024) {
            val bytes = ByteArray((size - head).toInt()).also { all.seek(at + head); all.readFully(it) }
            val text = bytes.toString(Charsets.ISO_8859_1)
            for (found in spot.findAll(text)) bytes.fill(0, found.range.first, found.range.last + 1)
            var loci = text.indexOf("loci", 4)
            while (loci >= 0) {
                val long = java.nio.ByteBuffer.wrap(bytes, loci - 4, 4).int
                if (long in 24..1024 && loci - 4 + long <= bytes.size) {
                    "free".toByteArray().copyInto(bytes, loci)
                    bytes.fill(0, loci + 4, loci - 4 + long)
                }
                loci = text.indexOf("loci", loci + 4)
            }
            all.seek(at + head)
            all.write(bytes)
        }
        at += size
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
