package org.telegram.friends

import android.app.KeyguardManager
import android.content.Intent
import android.os.Bundle
import android.os.PowerManager
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.runtime.*
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.currentStateAsState

// Only the call lives in this task. Never put the inbox over the keyguard.
class IncomingCallActivity : ComponentActivity() {
    private var token by mutableStateOf("")
    private var answer by mutableStateOf(false)
    private var locked by mutableStateOf(true)
    private var openedClient: DirectCalls? = null
    private var openedCall: CallKey? = null
    private var failure by mutableStateOf<String?>(null)

    internal fun presentFailure(client: DirectCalls, call: CallKey, reason: String): Boolean {
        if (client !== openedClient || call != openedCall || isFinishing ||
            lifecycle.currentState != Lifecycle.State.RESUMED || !hasWindowFocus() ||
            locked || screenLocked() || AppLock.check()) return false
        failure = reason
        return true
    }

    private fun receive(request: Intent): Boolean {
        val id = request.getStringExtra(IncomingNotifications.TOKEN) ?: return false
        val action = request.action
        if ((action != IncomingNotifications.VIEW && action != IncomingNotifications.ANSWER) ||
            !BackgroundCalls.matches(id)) return false
        val client = BackgroundCalls.client ?: return false
        val call = client.call ?: return false
        if (token != id) answer = false
        token = id
        openedClient = client
        openedCall = call.key
        failure = null
        if (action == IncomingNotifications.ANSWER && call.phase == Phase.Incoming) {
            answer = true
        }
        updateLockScreen()
        setTurnScreenOn(locked && call.phase == Phase.Incoming)
        return true
    }

    private fun screenLocked() =
        getSystemService(KeyguardManager::class.java)?.isKeyguardLocked != false ||
            getSystemService(PowerManager::class.java)?.isInteractive != true

    private fun updateLockScreen() {
        locked = screenLocked()
        setShowWhenLocked(locked)
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        if (!receive(intent)) {
            finishAndRemoveTask()
            return
        }
        enableEdgeToEdge()
        setContent {
            val client = BackgroundCalls.client
            val state by lifecycle.currentStateAsState()
            val reason = failure
            if (reason != null && client === openedClient && client?.call == null &&
                state == Lifecycle.State.RESUMED && !locked && !AppLock.locked) {
                TelegramTheme { CallErrorDialog(reason, ::finishAndRemoveTask) }
            } else if (client?.call == null || !BackgroundCalls.matches(token)) {
                SideEffect { if (!isFinishing) finishAndRemoveTask() }
            } else key(token) {
                TelegramTheme {
                    IncomingCallContent(client, answer, locked)
                    // Nobody writes in this person's name while the phone is locked.
                    if (!locked) FeedbackEdge("Call")
                    FeedbackSheet()
                }
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        if (receive(intent)) setIntent(intent)
    }

    override fun onResume() {
        super.onResume()
        if (!isFinishing) {
            updateLockScreen()
            BackgroundCalls.setForeground(this, true)
        }
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus && !isFinishing) updateLockScreen()
    }

    override fun onPause() {
        failure = null
        BackgroundCalls.setForeground(this, false)
        super.onPause()
    }
}
