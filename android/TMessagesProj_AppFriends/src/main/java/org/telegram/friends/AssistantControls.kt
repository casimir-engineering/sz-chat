package org.telegram.friends

import android.content.Context
import androidx.core.content.edit
import org.json.JSONObject

// These descriptions and argument checks are the entire native tool surface. A model
// never supplies an Intent, URL, method name, permission request or executable code.
internal enum class Tool(val description: String, val opens: Boolean = false) {
    SETTINGS("Open Settings", true),
    APPEARANCE("Open Appearance", true),
    PROFILE("Open Edit profile", true),
    NOTIFICATIONS("Open Notifications and sounds, including per-chat controls", true),
    CALLS("Open incoming call and background ringing settings", true),
    DEVICES("Open linked devices and requests", true),
    STORAGE("Open data and storage settings", true),
    RELAY("Open mesh relay settings", true),
    UPDATES("Open the app updater", true),
    FOLDERS("Open folder editor", true),
    ADD_FRIENDS("Open Add friends and QR scanner options", true),
    NEARBY("Open Add friends to find people nearby and answer friend requests", true),
    NEW_GROUP("Open new group picker", true),
    CHATS("Open inbox", true),
    ARCHIVED("Open archived chats", true),
    CITIES("Open city picker for sunset mode", true),
    SUNSET_CITY("Set city for sunset theme. Value is English city name or auto for time zone"),
    BACKGROUND_CALLS("Receive calls when the app is closed. Value is on or off. Does not grant permissions"),
    TEXT_PRIORITY("Prioritize text when sharing your screen. Value is on or off"),
    CHAT("Open one selected chat or group. Can mark it read", true),
    CALL("Open one selected chat to let the user start a call. Can mark it read", true),
    SEARCH("Search local messages. Value is the query, up to 200 characters", true),
    PIN("Pin selected chats"),
    UNPIN("Unpin selected chats"),
    ARCHIVE("Archive selected chats"),
    UNARCHIVE("Unarchive selected chats"),
    MARK_UNREAD("Mark selected chats unread locally"),
    DRAFT("Write an unsent draft in one selected chat. Value is the draft text. Never overwrite drafts"),
    THEME("Set theme. Value is system, day, night or sunset"),
    TEXT_SIZE("Set message text size. Value is an integer from 12 to 24"),
    CORNERS("Set message corner radius. Value is an integer from 4 to 22"),
    PATTERN("Set wallpaper pattern. Value is on or off");

    val id get() = name.lowercase()
    fun descriptor() = JSONObject().put("id", id).put("description", description)
}

internal fun assistantTools(updates: Boolean, relay: Boolean, groups: Boolean) = Tool.entries.filterNot {
    (it == Tool.UPDATES && !updates) || (it == Tool.RELAY && !relay) || (it == Tool.NEW_GROUP && !groups)
}

internal data class Control(val tool: Tool, val value: String, val chats: List<String>) {
    fun review(titles: Map<String, String>): String {
        val targets = chats.joinToString(", ") { "“${titles.getValue(it)}”" }
        return when (tool) {
            Tool.CHAT -> "Open $targets. This can mark messages read."
            Tool.CALL -> "Open $targets. Tap Call yourself. Opening may mark messages read."
            Tool.DRAFT -> "Save an unsent draft in $targets\n$value"
            Tool.SEARCH -> "Search messages for “$value”"
            Tool.SUNSET_CITY -> "Sunset city · ${if (value == "auto") "Time zone" else value}"
            Tool.BACKGROUND_CALLS -> "Background calls · $value"
            Tool.TEXT_PRIORITY -> "Screen sharing text priority · $value"
            Tool.THEME -> "Theme · ${value.replaceFirstChar { it.uppercase() }}"
            Tool.TEXT_SIZE -> "Message text size · $value"
            Tool.CORNERS -> "Message corners · $value"
            Tool.PATTERN -> "Wallpaper pattern · $value"
            Tool.PIN -> "Pin $targets"
            Tool.UNPIN -> "Unpin $targets"
            Tool.ARCHIVE -> "Archive $targets"
            Tool.UNARCHIVE -> "Unarchive $targets"
            Tool.MARK_UNREAD -> "Mark $targets unread"
            else -> tool.description
        }
    }

    companion object {
        fun parse(item: JSONObject, tools: List<Tool>, allowed: Set<String>): Control {
            val tool = tools.single { it.id == item.getString("id") }
            val chats = item.strings("chat_ids")
            require(chats.distinct().size == chats.size && chats.all { it in allowed })
            val text = item.getString("value")
            require('\u0000' !in text && text.codePointCount(0, text.length) <= 4000)
            when (tool) {
                Tool.CHAT, Tool.CALL, Tool.DRAFT -> require(chats.size == 1)
                Tool.ARCHIVE, Tool.UNARCHIVE, Tool.PIN, Tool.UNPIN, Tool.MARK_UNREAD -> require(chats.isNotEmpty())
                else -> require(chats.isEmpty())
            }
            when (tool) {
                Tool.THEME -> require(DisplayMode.entries.any { it.name.lowercase() == text })
                Tool.TEXT_SIZE -> require(text.toIntOrNull() in 12..24)
                Tool.CORNERS -> require(text.toIntOrNull() in 4..22)
                Tool.PATTERN, Tool.BACKGROUND_CALLS, Tool.TEXT_PRIORITY -> require(text == "on" || text == "off")
                Tool.SUNSET_CITY -> require(text == "auto" || Sky.cities.any { it.name == text })
                Tool.SEARCH -> require(text.isNotBlank() && text.length <= 200)
                Tool.DRAFT -> require(text.isNotBlank() && text.toByteArray().size <= GROUP_BYTES && splitReply(text) == null)
                else -> require(text.isEmpty())
            }
            return Control(tool, text, chats)
        }
    }
}

internal data class DeviceOptions(val theme: DisplayMode, val size: Int, val corners: Int, val pattern: Boolean,
                                 val city: String = "auto", val backgroundCalls: Boolean = true, val textPriority: Boolean = true) {
    fun install(style: Appearance, context: Context) {
        val prefs = context.getSharedPreferences("call_settings", Context.MODE_PRIVATE)
        if (backgroundCallsEnabled(context) != backgroundCalls) {
            prefs.edit { putBoolean("background", backgroundCalls) }
            BackgroundCalls.reconcile(context)
        }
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
            style.selected?.name ?: "auto", backgroundCallsEnabled(context),
            context.getSharedPreferences("call_settings", Context.MODE_PRIVATE).getBoolean("text_priority", true))
    }
}

// Stored in the existing per-account Keystore vault. Draft text stays only in the
// regular draft. Undo checks the original token, so typing or sending supersedes it.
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
        "background_calls" -> look.backgroundCalls.toString()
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
            "background_calls" -> copy(look = look.copy(backgroundCalls = target.toBooleanStrict()))
            "text_priority" -> copy(look = look.copy(textPriority = target.toBooleanStrict()))
            "theme" -> copy(look = look.copy(theme = DisplayMode.valueOf(target)))
            "size" -> copy(look = look.copy(size = target.toInt()))
            "corners" -> copy(look = look.copy(corners = target.toInt()))
            "pattern" -> copy(look = look.copy(pattern = target.toBooleanStrict()))
            else -> error("Unsupported setting")
        }
    }

    fun apply(controls: List<Control>): LocalControls {
        var current = this
        val changes = mutableListOf<AssistantEdit>()
        fun record(field: String, target: String, key: String = "", draft: Draft? = null) {
            val before = current.value(field, key)
            if (before == target || field == "pin" && target == "0" && before != "-1") return
            current = current.change(field, key, target, draft)
            changes += AssistantEdit(field, key, before, target)
        }
        for (control in controls) {
            val keys = control.chats.map(::localChatId)
            when (control.tool) {
                Tool.PIN, Tool.UNPIN -> keys.asReversed().forEach { record("pin", if (control.tool == Tool.PIN) "0" else "-1", it) }
                Tool.ARCHIVE, Tool.UNARCHIVE -> keys.forEach { record("archive", (control.tool == Tool.ARCHIVE).toString(), it) }
                Tool.MARK_UNREAD -> keys.forEach { record("unread", "true", it) }
                Tool.DRAFT -> {
                    val key = keys.single()
                    check(key !in current.chats.drafts)
                    val draft = Draft(control.value)
                    record("draft", draft.token, key, draft)
                }
                Tool.SUNSET_CITY -> record("city", control.value)
                Tool.BACKGROUND_CALLS -> record("background_calls", (control.value == "on").toString())
                Tool.TEXT_PRIORITY -> record("text_priority", (control.value == "on").toString())
                Tool.THEME -> record("theme", control.value.uppercase())
                Tool.TEXT_SIZE -> record("size", control.value.toInt().toString())
                Tool.CORNERS -> record("corners", control.value.toInt().toString())
                Tool.PATTERN -> record("pattern", (control.value == "on").toString())
                else -> check(control.tool.opens)
            }
        }
        return current.copy(chats = current.chats.copy(assistantEdits = chats.assistantEdits + changes))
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
