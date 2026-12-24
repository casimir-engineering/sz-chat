package org.telegram.friends

import android.app.KeyguardManager
import android.content.Intent
import android.os.Bundle
import android.os.PowerManager
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.runtime.*

// Only the call lives in this task. Never put the inbox over the keyguard.
class IncomingCallActivity : ComponentActivity() {
    private var token by mutableStateOf("")
    private var answer by mutableStateOf(false)
    private var locked by mutableStateOf(true)

    private fun receive(request: Intent): Boolean {
        val id = request.getStringExtra(IncomingNotifications.TOKEN) ?: return false
        val action = request.action
        if ((action != IncomingNotifications.VIEW && action != IncomingNotifications.ANSWER) ||
            !BackgroundCalls.matches(id)) return false
        if (token != id) answer = false
        token = id
        if (action == IncomingNotifications.ANSWER && BackgroundCalls.client?.call?.phase == Phase.Incoming) {
            answer = true
        }
        updateLockScreen()
        setTurnScreenOn(locked && BackgroundCalls.client?.call?.phase == Phase.Incoming)
        return true
    }

    private fun updateLockScreen() {
        locked = getSystemService(KeyguardManager::class.java)?.isKeyguardLocked != false ||
            getSystemService(PowerManager::class.java)?.isInteractive != true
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
            if (client?.call == null || !BackgroundCalls.matches(token)) {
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
        BackgroundCalls.setForeground(this, false)
        super.onPause()
    }
}
