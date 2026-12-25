package org.telegram.friends

import android.content.Context
import android.view.inputmethod.EditorInfo
import android.widget.EditText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import androidx.core.content.edit
import org.json.JSONObject

/** Whether keyboards are asked to forget what is written in a message. Some then offer no voice typing, so it is off at first. */
internal class KeyboardPrivacy(context: Context) {
    private val prefs = context.getSharedPreferences("keyboard", Context.MODE_PRIVATE)
    var on by mutableStateOf(prefs.getBoolean("forget", false))
        private set

    fun set(value: Boolean) {
        on = value
        prefs.edit { putBoolean("forget", value) }
    }

    companion object {
        private var shared: KeyboardPrivacy? = null
        fun of(context: Context) = shared ?: KeyboardPrivacy(context.applicationContext).also { shared = it }
    }
}

internal fun EditText.forgetful(value: Boolean) {
    val flag = EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING
    val wanted = if (value) imeOptions or flag else imeOptions and flag.inv()
    if (imeOptions != wanted) imeOptions = wanted
}

@Composable
internal fun PrivacySettings(settings: JSONObject?, friends: () -> Unit, back: () -> Unit) {
    val keyboard = KeyboardPrivacy.of(LocalContext.current)
    val shared = settings?.optJSONObject("privacy")
    SettingsPage("Privacy", back) {
        if (shared != null) SettingsCard { SettingsRow(shared.string("label"), open = friends) }
        SettingsCard {
            SettingsSwitch("Keyboard doesn’t learn from what I type", keyboard.on,
                note = "Asks your keyboard not to remember your messages. Voice typing may be missing while this is on.", set = keyboard::set)
        }
    }
}
