package org.telegram.friends

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Picture
import android.os.Build
import android.view.View
import android.view.ViewGroup
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.node.RootForTest
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.core.content.edit
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.io.File
import java.util.Locale
import java.util.UUID

/** The screen twice, from the same moment: once without personal content, once as it is. */
internal class FeedbackPicture private constructor(val hidden: Bitmap, val open: Bitmap) {
    companion object {
        /** While either picture is made. The feedback button isn't part of it. */
        var taking = false
            private set
        /** While the picture without personal content is made. */
        var hiding = false
            private set

        // The window stays protected from screenshots: it draws itself here, nothing reads the screen.
        fun take(root: View): FeedbackPicture? {
            if (root.width <= 0 || root.height <= 0 || taking) return null
            taking = true
            return try {
                // First the open one: it brings the layers up to date, so that none is recorded with covers in it.
                val open = draw(root) {}
                hiding = true
                FeedbackPicture(draw(root) { coverUnknown(root, it) }, open)
            } catch (_: Exception) {
                null
            } finally {
                hiding = false
                taking = false
                refresh(root)
            }
        }

        private fun draw(root: View, finish: (Canvas) -> Unit): Bitmap {
            // Not a bitmap's own canvas, which can't draw the pictures that live in graphics memory.
            val picture = Picture()
            val canvas = picture.beginRecording(root.width, root.height)
            root.draw(canvas)
            finish(canvas)
            picture.endRecording()
            return Bitmap.createBitmap(picture, root.width, root.height, Bitmap.Config.ARGB_8888)
        }

        // A text that went around the components of FeedbackCover is covered as a whole.
        private fun coverUnknown(view: View, canvas: Canvas) {
            val paint = Paint().apply { color = android.graphics.Color.GRAY }
            fun visit(node: SemanticsNode) {
                if (node.config.contains(CoverKey)) return
                if (node.config.getOrNull(SemanticsProperties.Text) != null ||
                    node.config.getOrNull(SemanticsProperties.EditableText) != null) {
                    val area = node.boundsInWindow
                    canvas.drawRect(area.left, area.top, area.right, area.bottom, paint)
                } else node.children.forEach(::visit)
            }
            each(view) { if (it is RootForTest) visit(it.semanticsOwner.unmergedRootSemanticsNode) }
        }

        private fun refresh(root: View) = each(root) { it.invalidate() }

        private fun each(view: View, act: (View) -> Unit) {
            act(view)
            if (view is ViewGroup) for (i in 0 until view.childCount) each(view.getChildAt(i), act)
        }
    }
}

/** One feedback being written. */
internal class FeedbackDraft(val picture: FeedbackPicture?, val screen: String)

internal object Feedback {
    /** The library can take feedback. */
    var available by mutableStateOf(false)
    var draft by mutableStateOf<FeedbackDraft?>(null)
    // Stays until it is sent, also when the sheet is closed.
    var text by mutableStateOf("")
    // Where controls reach the edge of a window. The feedback button keeps out of there.
    val taken = mutableStateMapOf<Any, Pair<View, Rect>>()

    fun open(view: View, screen: String) {
        if (draft == null) draft = FeedbackDraft(FeedbackPicture.take(view.rootView), screen)
    }

    /** Null [picture]: without one. */
    suspend fun send(context: Context, picture: Bitmap?, hidden: Boolean, contact: Boolean, screen: String) {
        val file = picture?.let { bitmap ->
            withContext(Dispatchers.IO) {
                val folder = File(context.noBackupFilesDir, "Friends/Feedback").apply { mkdirs() }
                // The library deletes them. These are left from a send that was cut short.
                folder.listFiles()?.filter { System.currentTimeMillis() - it.lastModified() > 86_400_000 }?.forEach(File::delete)
                File(folder, "${UUID.randomUUID()}.jpg").also { target ->
                    // Leaves room for the text within the 2 MB of one item.
                    for (quality in listOf(88, 70, 50, 30)) {
                        target.outputStream().use { check(bitmap.compress(Bitmap.CompressFormat.JPEG, quality, it)) }
                        if (target.length() <= 1_500_000) break
                    }
                }
            }
        }
        try {
            withContext(NonCancellable) { FriendsHost.call("feedback_send", JSONObject().put("text", text.trim()).put("screen", screen)
                .put("language", Locale.getDefault().toLanguageTag()).put("hidden", hidden).put("contact", contact)
                .put("build", BuildConfig.VERSION_CODE.toString())
                .put("system", "Android ${Build.VERSION.RELEASE}").put("device", "${Build.MANUFACTURER} ${Build.MODEL}")
                .putOpt("image_path", file?.absolutePath)) }
        } catch (late: TimeoutCancellationException) {
            // It may have been accepted, then the picture is still needed.
            throw IllegalStateException(late)
        } catch (failure: Exception) {
            file?.delete()
            throw failure
        }
        text = ""
    }
}

/** The feedback button: whether it shows, and how far down the edge it sits. */
internal class FeedbackButton(context: Context) {
    private val prefs = context.getSharedPreferences("feedback", Context.MODE_PRIVATE)
    var shown by mutableStateOf(prefs.getBoolean("button", true))
        private set
    var place by mutableStateOf(prefs.getFloat("place", .5f).coerceIn(0f, 1f))
        private set

    fun show(value: Boolean) {
        shown = value
        prefs.edit { putBoolean("button", value) }
    }

    fun move(value: Float) {
        place = value.coerceIn(0f, 1f)
        prefs.edit { putFloat("place", place) }
    }

    companion object {
        private var shared: FeedbackButton? = null
        fun of(context: Context) = shared ?: FeedbackButton(context.applicationContext).also { shared = it }
    }
}

/** The free spot nearest to [wanted] for something [height] tall, or null if there is none. */
internal fun freeSpot(wanted: Float, height: Float, top: Float, bottom: Float, taken: List<ClosedFloatingPointRange<Float>>): Float? {
    if (bottom - top < height) return null
    val spots = taken.flatMap { listOf(it.start - height, it.endInclusive) } + wanted.coerceIn(top, bottom - height)
    return spots.filter { spot ->
        spot >= top && spot + height <= bottom && taken.none { spot < it.endInclusive && spot + height > it.start }
    }.minByOrNull { kotlin.math.abs(it - wanted) }
}
