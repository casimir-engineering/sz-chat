package org.telegram.friends

import android.app.Instrumentation
import android.graphics.Rect
import android.os.Build
import android.os.SystemClock
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import android.view.accessibility.AccessibilityNodeInfo
import android.view.inputmethod.InputMethodManager
import android.widget.EditText
import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.*
import androidx.compose.material3.Surface
import androidx.compose.ui.Modifier
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.runBlocking
import org.json.JSONObject

// Only synthetic snapshots. Run with -e composer true on a disposable AVD
// configured to show its software keyboard. No calls to the message helper.
internal fun Instrumentation.runComposerProbe(activity: MainActivity, capture: (String) -> Unit) {
    val base = GroupFixture()
    val release = CompletableDeferred<Unit>()
    val deliveries = mutableListOf<Draft>()
    fun append(text: String, outgoing: Boolean = true) {
        val snapshot = JSONObject(base.data.toString())
        val messages = snapshot.getJSONArray("messages")
        messages.put(JSONObject().put("message_id", "extra-" + messages.length())
            .put("sender_conversation_id", if (outgoing) "you" else "peer")
            .put("sender", if (outgoing) "You" else "Alex")
            .put("outgoing", outgoing).put("text", text)
            .put("state", if (outgoing) "queued" else "received"))
        base.data = snapshot
    }
    val group = object : GroupSession by base {
        override suspend fun send(draft: Draft) {
            deliveries.add(draft)
            release.await() // Complete both sends before publishing either snapshot.
        }
    }
    val root = activity.window.decorView
    fun View.match(predicate: (View) -> Boolean): View? {
        if (predicate(this)) return this
        if (this is ViewGroup) for (i in 0 until childCount) getChildAt(i).match(predicate)?.let { return it }
        return null
    }
    fun button() = root.match { it.contentDescription == "Send to group" }
    fun imeVisible() = ViewCompat.getRootWindowInsets(root)?.isVisible(WindowInsetsCompat.Type.ime()) == true
    fun awaitMain(condition: String, checkView: () -> Boolean) {
        val until = SystemClock.elapsedRealtime() + 5000
        while (SystemClock.elapsedRealtime() < until) {
            var matched = false
            runOnMainSync { matched = checkView() }
            if (matched) return
            SystemClock.sleep(32)
        }
        error("Timed out waiting for $condition")
    }
    runOnMainSync {
        runBlocking { base.answer(true) }
        repeat(35) { append("Earlier message $it", it % 2 == 0) }
        base.draft.value = Draft()
        activity.setContent {
            TelegramTheme {
                Surface(Modifier.fillMaxSize()) {
                    Box(Modifier.safeDrawingPadding().imePadding()) {
                        GroupContent(base.id, group, group.data, base.draft, true) {}
                    }
                }
            }
        }
    }
    awaitMain("composer layout") { root.match { it is EditText && it.isShown && it.width > 0 } != null }
    lateinit var editor: EditText
    runOnMainSync {
        editor = root.match { it is EditText } as EditText
        check(editor.requestFocus())
        editor.context.getSystemService(InputMethodManager::class.java)?.showSoftInput(editor, 0)
    }
    awaitMain("software keyboard") { editor.hasFocus() && imeVisible() }
    SystemClock.sleep(330)
    fun checkFocus() {
        check(editor.isAttachedToWindow && editor.isEnabled && editor.hasFocus()) { "Editor lost focus" }
        check(imeVisible()) { "IME closed while sending" }
    }
    fun send(text: String, nextPrefix: String) {
        runOnMainSync {
            checkFocus()
            check(text.startsWith(editor.text.toString()))
            editor.append(text.substring(editor.length()))
        }
        awaitMain("enabled send") { button()?.isEnabled == true }
        runOnMainSync {
            val send = requireNotNull(button())
            val down = SystemClock.uptimeMillis()
            fun event(action: Int, x: Float = send.width / 2f) {
                val e = MotionEvent.obtain(down, SystemClock.uptimeMillis(), action, x, send.height / 2f, 0)
                try { check(send.dispatchTouchEvent(e)) } finally { e.recycle() }
            }
            event(MotionEvent.ACTION_DOWN)
            check(send.isPressed)
            event(MotionEvent.ACTION_CANCEL)
            check(!send.isPressed && editor.text.toString() == text)
            event(MotionEvent.ACTION_DOWN)
            event(MotionEvent.ACTION_MOVE, -2f * send.width)
            event(MotionEvent.ACTION_UP)
            check(!send.isPressed && editor.text.toString() == text)
            event(MotionEvent.ACTION_DOWN)
            event(MotionEvent.ACTION_UP)
            check(!send.isPressed && editor.text.isEmpty()) { "Send must finish before returning from ACTION_UP" }
            send.performClick() // A stale click before recomposition must do nothing.
            // Simulate IME input already queued before a posted click runs.
            editor.append(nextPrefix)
            checkFocus()
        }
        SystemClock.sleep(180)
        runOnMainSync {
            checkFocus()
            check(editor.text.toString() == nextPrefix)
        }
    }
    send("First submitted message", "S")
    send("Second submitted message", "N")
    runOnMainSync {
        check(deliveries.size == 1 && base.draft.value.pending.size == 2)
        editor.append("ext draft")
        release.complete(Unit)
    }
    awaitMain("both helper replies") { base.draft.value.pending.isEmpty() && deliveries.size == 2 }
    runOnMainSync {
        checkFocus()
        check(editor.text.toString() == "Next draft")
        check(deliveries.map { it.text } == listOf("First submitted message", "Second submitted message"))
        check(deliveries.first().token != deliveries.last().token)
    }
    fun visibleMessage(text: String) {
        fun find(node: AccessibilityNodeInfo?): Rect? {
            node ?: return null
            if (node.isVisibleToUser && node.text?.startsWith(text) == true) return Rect().also(node::getBoundsInScreen)
            for (i in 0 until node.childCount) find(node.getChild(i))?.let { return it }
            return null
        }
        val until = SystemClock.elapsedRealtime() + 4000
        while (SystemClock.elapsedRealtime() < until) {
            if (Build.VERSION.SDK_INT >= 33) uiAutomation.clearCache()
            val bounds = find(uiAutomation.rootInActiveWindow)
            if (bounds != null && !bounds.isEmpty) {
                val location = IntArray(2)
                runOnMainSync {
                    checkFocus()
                    editor.getLocationOnScreen(location)
                }
                if (bounds.bottom <= location[1]) return
            }
            SystemClock.sleep(40)
        }
        error("Latest message is not visible above the composer")
    }
    SystemClock.sleep(250)
    runOnMainSync { deliveries.forEach { append(it.text) } }
    SystemClock.sleep(300)
    visibleMessage("Second submitted message")
    runOnMainSync {
        editor.append("\nAnother line\nOne more line")
        append("Latest incoming message", false)
    }
    SystemClock.sleep(320)
    visibleMessage("Latest incoming message")
    capture("composer-keyboard")
}
