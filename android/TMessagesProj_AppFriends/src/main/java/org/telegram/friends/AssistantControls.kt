package org.telegram.friends

import android.content.Context
import androidx.core.content.edit
import org.json.JSONObject

internal data class DeviceOptions(val theme: DisplayMode, val size: Int, val corners: Int, val pattern: Boolean,
                                 val city: String = "auto", val textPriority: Boolean = true) {
    fun install(style: Appearance, context: Context) {
        val prefs = context.getSharedPreferences("call_settings", Context.MODE_PRIVATE)
        if (prefs.getBoolean("text_priority", true) != textPriority) {
            prefs.edit { putBoolean("text_priority", textPriority) }
            BackgroundCalls.client?.video?.prioritizeText(textPriority)
        }
        if ((style.selected?.name ?: "auto") != city) style.choose(Sky.cities.find { it.name == city })
        if (style.mode != theme) style.switch(theme)
        if (style.textSize != size) style.resize(size)
        if (style.radius != corners) style.corners(corners)
        if (style.pattern != pattern) style.wallpaper(pattern)
    }

    companion object {
        fun read(style: Appearance, context: Context) = DeviceOptions(style.mode, style.textSize, style.radius, style.pattern,
            style.selected?.name ?: "auto",
            context.getSharedPreferences("call_settings", Context.MODE_PRIVATE).getBoolean("text_priority", true))
    }
}

// Changes the Assistant made before version 55, which can still be undone. Newer ones have their own Undo in its
// conversation. Undo checks the original token, so typing or sending supersedes it.
internal data class AssistantEdit(val field: String, val key: String, val before: String, val after: String) {
    fun encode() = JSONObject().put("field", field).put("key", key).put("before", before).put("after", after)
    companion object {
        fun decode(row: JSONObject) = AssistantEdit(row.getString("field"), row.getString("key"),
            row.getString("before"), row.getString("after"))
    }
}

internal data class LocalControls(val chats: ChatIndex, val look: DeviceOptions) {
    private fun value(field: String, key: String) = when (field) {
        "pin" -> chats.pins.indexOf(key).toString()
        "archive" -> (key in chats.archived).toString()
        "unread" -> (key in chats.reminders).toString()
        "draft" -> chats.drafts[key]?.token.orEmpty()
        "city" -> look.city
        "background_calls" -> "" // Always on since version 39: an older change is not undone.
        "text_priority" -> look.textPriority.toString()
        "theme" -> look.theme.name
        "size" -> look.size.toString()
        "corners" -> look.corners.toString()
        "pattern" -> look.pattern.toString()
        else -> error("Unsupported control")
    }

    private fun change(field: String, key: String, target: String, draft: Draft? = null): LocalControls {
        return when (field) {
            "pin" -> {
                val pins = (chats.pins - key).toMutableList()
                val index = target.toInt()
                if (index >= 0) pins.add(index.coerceAtMost(pins.size), key)
                copy(chats = chats.copy(pins = pins))
            }
            "archive" -> copy(chats = chats.batch(setOf(key), archive = target.toBooleanStrict()))
            "unread" -> if ((key in chats.reminders) == target.toBooleanStrict()) this else copy(chats = chats.remind(key))
            "draft" -> copy(chats = chats.edit(key, draft ?: Draft()))
            "city" -> copy(look = look.copy(city = target))
            "text_priority" -> copy(look = look.copy(textPriority = target.toBooleanStrict()))
            "theme" -> copy(look = look.copy(theme = DisplayMode.valueOf(target)))
            "size" -> copy(look = look.copy(size = target.toInt()))
            "corners" -> copy(look = look.copy(corners = target.toInt()))
            "pattern" -> copy(look = look.copy(pattern = target.toBooleanStrict()))
            else -> error("Unsupported setting")
        }
    }

    fun undo(): LocalControls {
        var current = this
        for (edit in chats.assistantEdits.asReversed()) {
            val actual = current.value(edit.field, edit.key)
            val matches = if (edit.field == "pin") (actual == "-1") == (edit.after == "-1") else actual == edit.after
            if (matches) current = current.change(edit.field, edit.key, edit.before)
        }
        return current.copy(chats = current.chats.copy(assistantEdits = emptyList()))
    }
}
