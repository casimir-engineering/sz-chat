package org.telegram.friends

import android.content.Context
import androidx.core.content.edit
import app.shenzhen.friends.plugin.FriendsHost
import org.json.JSONObject

/** The settings the Assistant can change, by their names in tools.json. A value of null: not there on this phone. */
internal class AgentSettings(private val app: AgentApp) {
    private val style get() = app.style
    private val calls get() = app.context.getSharedPreferences("call_settings", Context.MODE_PRIVATE)
    private fun word(on: Boolean) = if (on) "on" else "off"

    suspend fun read(): Map<String, String?> {
        val view = snapshotOf("settings")
        val alerts = view?.optJSONObject("notifications")
        fun alert(field: String) = alerts?.optJSONObject(field)?.let { word(it.optBoolean("value")) }
        val relay = MeshOptions.read(view?.optJSONObject("mesh"))
        return mapOf(
            "theme" to style.mode.name.lowercase(),
            "sunset_city" to (style.selected?.name ?: "auto"),
            "text_size" to style.textSize.toString(),
            "corners" to style.radius.toString(),
            "pattern" to word(style.pattern),
            "notifications" to alert("enabled"),
            "notification_text" to alert("preview"),
            "mobile_data" to alert("mobile_data"),
            "keyboard_privacy" to word(KeyboardPrivacy.of(app.context).on),
            "screen_text_priority" to word(calls.getBoolean("text_priority", true)),
            "translation_language" to Translation.state?.takeIf { Translation.offered }?.let { it.string("to").ifEmpty { phoneLanguage(it.strings("languages")) } },
            "feedback_button" to if (Feedback.available) word(FeedbackButton.of(app.context).shown) else null,
            "relay_messages" to relay?.let { word(it.friends) },
            "relay_bitchat" to relay?.let { word(it.bitChat) },
            "relay_hops" to relay?.hops?.toString(),
            "relay_picture_limit" to relay?.pictureKiB?.toString(),
            "relay_hourly_limit" to relay?.budgetKiB?.toString(),
        )
    }

    /** The value as [set] takes it, or a failure that says which there are. */
    fun checked(setting: SettingSpec, raw: String): String {
        val text = when (val value = setting.field.read(raw)) { is Boolean -> word(value); else -> value.toString() }
        return when (setting.name) {
            "sunset_city" -> if (text.equals("auto", true)) "auto" else Sky.cities.firstOrNull { it.name.equals(text, true) }?.name
                ?: throw ToolFailure("There is no city $text here. Try the nearest large city, by its English name.")
            "translation_language" -> {
                val known = Translation.state?.strings("languages").orEmpty()
                val code = when (text.lowercase()) { "zh", "zh-cn" -> "zh-Hans"; "zh-tw", "zh-hk" -> "zh-Hant"; else -> text }
                known.firstOrNull { it.equals(code, true) } ?: throw ToolFailure("There are only: ${known.joinToString()}.")
            }
            else -> text
        }
    }

    suspend fun set(name: String, value: String) {
        val on = value == "on"
        when (name) {
            "theme" -> style.switch(DisplayMode.valueOf(value.uppercase()))
            "sunset_city" -> style.choose(Sky.cities.find { it.name == value })
            "text_size" -> style.resize(value.toInt())
            "corners" -> style.corners(value.toInt())
            "pattern" -> style.wallpaper(on)
            "notifications" -> FriendsHost.call("set_notifications", JSONObject().put("enabled", on))
            "notification_text" -> FriendsHost.call("set_notifications", JSONObject().put("preview", on))
            "mobile_data" -> FriendsHost.call("set_notifications", JSONObject().put("mobile_data", on))
            "keyboard_privacy" -> KeyboardPrivacy.of(app.context).set(on)
            "screen_text_priority" -> {
                calls.edit { putBoolean("text_priority", on) }
                BackgroundCalls.client?.video?.prioritizeText(on)
            }
            "translation_language" -> Translation.set(JSONObject().put("to", value))
            "feedback_button" -> FeedbackButton.of(app.context).show(on)
            "relay_messages" -> FriendsHost.call("set_mesh", JSONObject().put("friends", on))
            "relay_bitchat" -> FriendsHost.call("set_mesh", JSONObject().put("bitchat", on))
            "relay_hops" -> FriendsHost.call("set_mesh", JSONObject().put("hops", value.toInt()))
            "relay_picture_limit" -> FriendsHost.call("set_mesh", JSONObject().put("picture_kib", value.toInt()))
            "relay_hourly_limit" -> FriendsHost.call("set_mesh", JSONObject().put("budget_kib_hour", value.toInt()))
            else -> throw ToolFailure("There is no setting $name.")
        }
    }
}
