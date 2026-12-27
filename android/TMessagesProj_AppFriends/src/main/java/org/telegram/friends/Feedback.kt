package org.telegram.friends

import android.app.Activity
import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Picture
import android.os.Build
import android.view.View
import android.view.ViewGroup
import android.view.WindowManager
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

        // The windows draw themselves here, nothing reads the screen. [windows] begins with the one of the screen.
        fun take(windows: List<View>): FeedbackPicture? {
            val screen = windows.firstOrNull() ?: return null
            if (screen.width <= 0 || screen.height <= 0 || taking || Feedback.withoutPicture > 0) return null
            taking = true
            return try {
                // First the open one: it brings the layers up to date, so that none is recorded with covers in it.
                val open = draw(windows) { _, _ -> }
                hiding = true
                FeedbackPicture(draw(windows, ::coverUnknown), open)
            } catch (_: Exception) {
                null
            } finally {
                hiding = false
                taking = false
                windows.forEach(::refresh)
            }
        }

        /**
         * The same with the keyboard, from [frame], the whole display as the system shows it. Without personal content, only
         * the keys come from there: the status bar, notifications and other apps are not in it, and what the keyboard
         * suggests is covered. [whole]: the keyboard fills the screen and shows the text itself.
         */
        fun withKeyboard(windows: List<View>, frame: Bitmap, keyboard: Int, whole: Boolean): FeedbackPicture? {
            val own = take(windows) ?: return null
            val at = IntArray(2).also(windows.first()::getLocationOnScreen)
            val width = own.hidden.width
            val height = own.hidden.height
            val top = keyboard - at[1]
            if (at[0] < 0 || at[1] < 0 || at[0] + width > frame.width || at[1] + height > frame.height || top !in 0 until height) return null
            val open = Bitmap.createBitmap(frame, at[0], at[1], width, height)
            val hidden = own.hidden.copy(Bitmap.Config.ARGB_8888, true)
            val density = windows.first().resources.displayMetrics.density
            val words = if (whole || height - top > height * .65f) height - top else maxOf((56 * density).toInt(), (height - top) / 5)
            val keys = android.graphics.Rect(0, minOf(top + words, height), width, height)
            Canvas(hidden).apply {
                drawBitmap(open, keys, keys, null)
                drawRect(0f, top.toFloat(), width.toFloat(), keys.top.toFloat(), Paint().apply { color = android.graphics.Color.GRAY })
            }
            return FeedbackPicture(hidden, open)
        }

        private fun draw(windows: List<View>, finish: (View, Canvas) -> Unit): Bitmap {
            val screen = windows.first()
            val origin = IntArray(2).also(screen::getLocationOnScreen)
            // Not a bitmap's own canvas, which can't draw the pictures that live in graphics memory.
            val picture = Picture()
            val canvas = picture.beginRecording(screen.width, screen.height)
            for (window in windows) {
                val params = window.layoutParams as? WindowManager.LayoutParams
                if (window !== screen && params != null && params.flags and WindowManager.LayoutParams.FLAG_DIM_BEHIND != 0)
                    canvas.drawColor(android.graphics.Color.argb((params.dimAmount * 255).toInt().coerceIn(0, 255), 0, 0, 0))
                val at = IntArray(2).also(window::getLocationOnScreen)
                canvas.save()
                canvas.translate((at[0] - origin[0]).toFloat(), (at[1] - origin[1]).toFloat())
                window.draw(canvas)
                finish(window, canvas)
                canvas.restore()
            }
            picture.endRecording()
            return Bitmap.createBitmap(picture, screen.width, screen.height, Bitmap.Config.ARGB_8888)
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
            var known = false
            each(view) { if (it is RootForTest) { known = true; visit(it.semanticsOwner.unmergedRootSemanticsNode) } }
            // A window that isn't made of our components: nothing is known about what it shows.
            if (!known) canvas.drawRect(0f, 0f, view.width.toFloat(), view.height.toFloat(), paint)
        }

        private fun refresh(root: View) = each(root) { it.invalidate() }

        private fun each(view: View, act: (View) -> Unit) {
            act(view)
            if (view is ViewGroup) for (i in 0 until view.childCount) each(view.getChildAt(i), act)
        }
    }
}

/** One feedback being written. */
internal class FeedbackDraft(picture: FeedbackPicture?, val screen: String, val owner: Class<*>, field: View?) {
    var picture by mutableStateOf(picture)
    /** Where the person was typing, while the picture doesn't show the keyboard. */
    var field by mutableStateOf(field)
    /** The form is away while the screen is as it was. */
    var retaking by mutableStateOf(false)
    /** A screenshot the person chose instead. It can show what the app can't draw, and nothing in it is covered. */
    var own by mutableStateOf<Bitmap?>(null)
}

internal object Feedback {
    /** The library can take feedback. */
    var available by mutableStateOf(false)
    var draft by mutableStateOf<FeedbackDraft?>(null)
    // Stays until it is sent, also when the sheet is closed.
    var text by mutableStateOf("")
    // Where controls reach the edge of a window. The feedback button keeps out of there.
    val taken = mutableStateMapOf<Any, Pair<View, Rect>>()
    /** How many pages are open that no picture is made of, not even one the person would agree to. */
    var withoutPicture = 0

    fun open(activity: Activity, screen: String) {
        if (draft != null) return
        val windows = shownWindows(activity)
        draft = FeedbackDraft(FeedbackPicture.take(windows), screen + layer(windows), activity.javaClass, if (withoutPicture > 0) null else typingIn(windows))
    }

    /** What is open above the screen, in the app's own words. */
    private fun layer(windows: List<View>): String {
        // During a call its own window lies above the screen.
        if (windows.size <= if (inCall) 2 else 1) return ""
        val top = windows.last()
        val type = (top.layoutParams as? WindowManager.LayoutParams)?.type ?: 0
        if (type in WindowManager.LayoutParams.FIRST_SUB_WINDOW..WindowManager.LayoutParams.LAST_SUB_WINDOW) return " · menu"
        val title = firstText(top)?.takeIf { it.length <= 60 && isLabel(it) } ?: "dialog"
        return " · $title"
    }

    private fun firstText(view: View): String? {
        fun find(node: SemanticsNode): String? = node.config.getOrNull(SemanticsProperties.Text)?.firstOrNull()?.text
            ?: node.children.firstNotNullOfOrNull(::find)
        if (view is RootForTest) return find(view.semanticsOwner.unmergedRootSemanticsNode)
        if (view is ViewGroup) for (i in 0 until view.childCount) firstText(view.getChildAt(i))?.let { return it }
        return null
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
