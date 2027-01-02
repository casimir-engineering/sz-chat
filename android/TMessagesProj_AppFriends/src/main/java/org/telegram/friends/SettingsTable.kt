package org.telegram.friends

import android.content.Context
import android.os.Build
import androidx.compose.runtime.*
import androidx.compose.ui.platform.LocalContext
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import org.json.JSONObject

/** The pages with settings, by the names they have in the app, each with the page it opens from and the sign of its row. */
internal enum class SettingsPlace(val title: String, val above: SettingsPlace?, val icon: Int, val tile: Tile) {
    MAIN("Settings", null, R.drawable.tab_settings_filled, Tile.GRAY),
    PROFILE("Profile", null, R.drawable.settings_account, Tile.BLUE),
    CALLS("Calls", null, R.drawable.settings_calls, Tile.GREEN),
    APPEARANCE("Appearance", null, R.drawable.settings_chat, Tile.ORANGE),
    BACKGROUND("Chat background", APPEARANCE, R.drawable.settings_chat, Tile.ORANGE),
    PRIVACY("Privacy", null, R.drawable.settings_privacy, Tile.GREEN),
    FRIENDS_SEE("What friends can see", PRIVACY, R.drawable.settings_privacy, Tile.GREEN),
    LOCK("App lock", null, R.drawable.msg_secret, Tile.GRAY),
    NOTIFICATIONS("Notifications and sounds", null, R.drawable.settings_sounds, Tile.RED),
    STORAGE("Data and storage", null, R.drawable.settings_data, Tile.DEEP_BLUE),
    FOLDERS("Chat folders", null, R.drawable.settings_folders, Tile.BLUE),
    MARKETPLACE("Plugins", null, R.drawable.settings_apps, Tile.PURPLE),
    APPS("Linked apps", MARKETPLACE, R.drawable.settings_apps, Tile.PURPLE),
    DEVICES("Devices", null, R.drawable.settings_devices, Tile.CYAN),
    TRANSLATION("Translation", null, R.drawable.settings_language, Tile.PURPLE),
    MESH("Help people nearby", null, R.drawable.msg_link, Tile.GRAY),
    ASSISTANT("Assistant", null, R.drawable.msg_bot, Tile.GRAY),
    ASSISTANT_SETTINGS("Assistant settings", ASSISTANT, R.drawable.msg_bot, Tile.GRAY),
    PHONE_ASSISTANT("Phone assistant", null, R.drawable.msg_bot, Tile.GRAY),
    UPDATES("App updates", null, R.drawable.msg_download, Tile.GRAY),
    LICENSES("Open-source licenses", null, R.drawable.msg_info, Tile.GRAY),
}

/** What the search of the settings can find. [row] is the title of the row on the page [place], or null for the page itself. */
internal class SettingsEntry(val place: SettingsPlace, val row: String?, val title: String, val path: List<String>, words: String) {
    val inTitle = searchWords(title)
    val others = searchWords(words)
}

/** What the phone itself allows now. It can change while the person is in the settings of the phone. */
private class PhoneNow(context: Context) {
    val notify = IncomingNotifications.canNotify(context)
    val fullScreen = IncomingNotifications.canFullScreen(context)
    val sleeps = !Quiet.exempt(context)
    val starts = Quiet.autostart(context)
    val held = Quiet.held(context)
    val connected = Quiet.always(context)
    val lock = AppLock.hasScreenLock(context)
}

@Composable
private fun phoneNow(): PhoneNow {
    val context = LocalContext.current
    var now by remember { mutableStateOf(PhoneNow(context)) }
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) { now = PhoneNow(context) }
    return now
}

/**
 * Every setting that is on this phone now, in the order of the pages. A new setting gets one line here: the title its row has on
 * the page, other words people may look for, the likeliest first, and when it is there. SettingsRow, SettingsSwitch and SettingsHeading then mark
 * themselves when they are found; any other row needs Modifier.findable with the same title.
 */
@Composable
internal fun settingsTable(search: SettingsSearch, profile: JSONObject?, settings: JSONObject?, session: AssistantSession): List<SettingsEntry> {
    val context = LocalContext.current
    val list by FriendsHost.list.collectAsState()
    val can = FriendsHost.helperCapabilities()
    val phone = phoneNow()
    val style = LocalAppearance.current
    val storage = rememberStorageUse()
    val join = nativeView("join")
    val update by Updates.state.collectAsState()
    val asked by produceState<Boolean?>(null) { value = PhoneAssistant.available(context.applicationContext) }
    val phoneAssistant = asked == true
    var waited by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) { delay(1_000); waited = true }
    LaunchedEffect(Unit) {
        if (Translation.offered && Translation.state == null) try { Translation.load() }
            catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { /* Its rows are then found on the next try. */ }
    }
    val whole = waited || profile != null && settings != null && join != null && asked != null && (storage == null || storage.data != null)
    if (!whole) search.table?.let { return it }
    return buildList {
        fun page(place: SettingsPlace, words: String, here: Boolean = true, title: String = place.title) {
            if (here) add(SettingsEntry(place, null, title, generateSequence(place.above) { it.above }.map { it.title }.toList().reversed(), words))
        }
        fun row(place: SettingsPlace, title: String?, words: String, here: Boolean = true, section: String? = null) {
            if (here && !title.isNullOrBlank()) add(SettingsEntry(place, title, title,
                generateSequence(place) { it.above }.filter { it != SettingsPlace.MAIN }.map { it.title }.toList().reversed() + listOfNotNull(section), words))
        }

        val footer = list?.optJSONObject("footer")
        val own = footer?.string("friends_id").orEmpty()
        val given = own.isNotEmpty() && idReady(footer)
        val links = profile?.optJSONObject("links")
        val friend = links?.optJSONObject("friend")
        val invite = friend?.string("url").orEmpty().isNotBlank()
        page(SettingsPlace.PROFILE, "account me name picture photo avatar", title = "Edit profile")
        row(SettingsPlace.PROFILE, "Change picture", "photo avatar image animal camera", profile != null)
        row(SettingsPlace.PROFILE, if (profile?.optJSONObject("name")?.string("value").isNullOrBlank()) "Set name" else "Edit name", "rename nickname display", profile != null)
        row(SettingsPlace.PROFILE, "Show QR code", "scan id share add friend", profile != null)
        row(SettingsPlace.PROFILE, "Copy invite link", "share add friend url", invite)
        row(SettingsPlace.PROFILE, "Reset link", "invite new url revoke stop", invite && friend?.optJSONObject("reset")?.string("action") == "reset_friend_link")
        row(SettingsPlace.PROFILE, "Download links", "share file url revoke", links?.entries("downloads").orEmpty().isNotEmpty())
        row(SettingsPlace.MAIN, "My QR code", "scan id share add friend", given)
        page(SettingsPlace.CALLS, "phone ring missed history video voice recent", "calls.direct" in can)

        page(SettingsPlace.APPEARANCE, "theme look design style colors dark light font")
        row(SettingsPlace.APPEARANCE, "Color theme", "dark light mode night day colours look")
        row(SettingsPlace.APPEARANCE, DisplayMode.SYSTEM.title, "automatic theme dark light phone default", section = "Color theme")
        row(SettingsPlace.APPEARANCE, DisplayMode.DAY.title, "light white bright theme mode", section = "Color theme")
        row(SettingsPlace.APPEARANCE, DisplayMode.NIGHT.title, "dark black theme mode", section = "Color theme")
        row(SettingsPlace.APPEARANCE, DisplayMode.SUNSET.title, "sunrise sun evening automatic theme dark", section = "Color theme")
        row(SettingsPlace.APPEARANCE, "Follow the sun in", "city sunset sunrise place location", style.mode == DisplayMode.SUNSET)
        row(SettingsPlace.APPEARANCE, "Message text size", "font letters bigger larger smaller zoom")
        row(SettingsPlace.APPEARANCE, "Message corners", "round bubbles shape radius")
        page(SettingsPlace.BACKGROUND, "wallpaper picture photo image colors")
        val back = style.own
        row(SettingsPlace.BACKGROUND, if (back.isPhoto) "Choose another photo" else "Choose a photo", "wallpaper picture image gallery")
        row(SettingsPlace.BACKGROUND, "Blur the photo", "wallpaper picture unsharp soft", back.isPhoto)
        row(SettingsPlace.BACKGROUND, "Colors", "colours wallpaper tone")
        row(SettingsPlace.BACKGROUND, "Wallpaper pattern", "background drawings doodles", !back.isPhoto)

        val seen = settings?.optJSONObject("privacy")
        page(SettingsPlace.PRIVACY, "private security hide online")
        page(SettingsPlace.FRIENDS_SEE, "privacy hide online status visible", seen != null)
        for ((choice, words) in listOf("read" to "receipts seen ticks blue", "typing" to "writing recording status", "last_seen" to "online status active time"))
            row(SettingsPlace.FRIENDS_SEE, seen?.optJSONObject(choice)?.string("label")?.asLabel(), "$words hide privacy")
        row(SettingsPlace.PRIVACY, "Keyboard doesn’t learn from what I type", "incognito suggestions dictionary private typing")
        page(SettingsPlace.LOCK, "password passcode pin code fingerprint face security biometric")
        row(SettingsPlace.LOCK, "Set up a screen lock", "password passcode pin fingerprint face pattern", !phone.lock)
        row(SettingsPlace.LOCK, "Lock SZ Chat", "password passcode pin fingerprint face biometric security", phone.lock)
        row(SettingsPlace.LOCK, "When you leave SZ Chat, lock it", "timeout automatic minutes hour after time", phone.lock && AppLock.on)

        val alerts = settings?.optJSONObject("notifications")
        page(SettingsPlace.NOTIFICATIONS, "alerts ring ringtone tone vibrate mute silent push message")
        for ((field, words) in listOf("enabled" to "alerts on off push mute silent", "preview" to "content hide private lock screen", "mobile_data" to "cellular network internet lte 4g 5g roaming"))
            row(SettingsPlace.NOTIFICATIONS, alerts?.optJSONObject(field)?.string("label")?.asLabel(), words)
        row(SettingsPlace.NOTIFICATIONS, "While SZ Chat is closed", "late delayed messages arrive background push", phone.notify)
        row(SettingsPlace.NOTIFICATIONS, "Let SZ Chat run in the background", "battery sleep late delayed", phone.held && phone.sleeps)
        row(SettingsPlace.NOTIFICATIONS, "Allow SZ Chat to start by itself", "autostart background late delayed", phone.held && Quiet.maker != null && phone.starts != true)
        row(SettingsPlace.NOTIFICATIONS, "Allow call notifications", "ring incoming permission alerts", !phone.notify)
        row(SettingsPlace.NOTIFICATIONS, "Show calls on lock screen", "ring incoming full permission", phone.notify && Build.VERSION.SDK_INT >= 34 && !phone.fullScreen)
        row(SettingsPlace.NOTIFICATIONS, "Stay connected in the background", "battery late delayed always running")
        row(SettingsPlace.NOTIFICATIONS, "Connection status", "running hide permanent icon", phone.connected)
        row(SettingsPlace.NOTIFICATIONS, "Android notification settings", "sounds ring ringtone tone vibrate vibration volume channel mute")

        val chats = storage?.chats.orEmpty()
        val sizes = settings?.optJSONObject("auto_files")
        val media = sizes?.string("label")?.asLabel()
        page(SettingsPlace.STORAGE, "space memory disk full files photos network usage wifi mobile cellular")
        row(SettingsPlace.STORAGE, "On this phone", "storage space memory used size full", storage?.data != null)
        row(SettingsPlace.STORAGE, "Delete photos and files…", "clear free space cache storage clean remove", chats.size > 1)
        row(SettingsPlace.STORAGE, "Photos and files by chat", "storage space clear delete size media", chats.isNotEmpty())
        row(SettingsPlace.STORAGE, media, "automatic download media videos auto", sizes != null)
        row(SettingsPlace.STORAGE, sizes?.optJSONObject("mobile")?.string("label")?.asLabel(), "cellular automatic download photos videos roaming lte 4g 5g", section = media)
        row(SettingsPlace.STORAGE, sizes?.optJSONObject("wifi")?.string("label")?.asLabel(), "wlan automatic download photos videos", section = media)
        row(SettingsPlace.STORAGE, settings?.optJSONObject("auto_accept")?.string("label")?.asLabel(), "download receive friends save")
        row(SettingsPlace.STORAGE, "Delete history", "clear erase remove chats messages conversations", settings?.optJSONObject("history")?.optJSONObject("confirm") != null)
        row(SettingsPlace.STORAGE, "Reset account", "delete erase remove start over sign log out", settings?.optJSONObject("reset")?.optJSONObject("confirm") != null)

        page(SettingsPlace.FOLDERS, "tabs groups sort order organize", "chat.folders" in can)
        row(SettingsPlace.FOLDERS, "New folder", "create add make tab", "chat.folders" in can)
        page(SettingsPlace.MARKETPLACE, "bitchat nearby bluetooth install extensions")
        page(SettingsPlace.APPS, "connect unlink accounts older messages history import bots", "chat.folders" in can)

        val devices = profile?.optJSONObject("devices")
        page(SettingsPlace.DEVICES, "computer tablet phone desktop sync backup transfer move new sessions")
        row(SettingsPlace.DEVICES, "Link requests", "approve allow new device", list?.entries("join_requests").orEmpty().isNotEmpty())
        row(SettingsPlace.DEVICES, devices?.let { it.string("title").asLabel().ifBlank { "Your devices" } }, "rename remove unlink computer tablet name")
        row(SettingsPlace.DEVICES, devices?.optJSONObject("files")?.string("label")?.asLabel(), "copy photos sync transfer")
        row(SettingsPlace.DEVICES, "Link another device", "add new computer tablet phone sync backup transfer move", devices?.optJSONObject("add") != null && own.isNotBlank())
        val offer = settings?.optJSONObject("join") ?: list?.optJSONObject("join")
        if (join?.string("state") in JOINING) row(SettingsPlace.DEVICES, "Continue linking", "code device add join")
        else row(SettingsPlace.DEVICES, offer?.optJSONObject("action")?.let { it.string("label").asLabel().ifBlank { "Use my existing profile" } }, "account restore backup move join device sign log in")

        val translation = Translation.state
        val known = translation?.strings("languages").orEmpty()
        val to = translation?.string("to").orEmpty().ifEmpty { phoneLanguage(known) }
        val on = translation?.optBoolean("on") == true
        val some = Translation.offered && translation != null
        page(SettingsPlace.TRANSLATION, "language translate foreign english chinese", Translation.offered)
        row(SettingsPlace.TRANSLATION, if (Translation.single) "Translate chats" else "Translate messages", "language foreign automatic", some)
        row(SettingsPlace.TRANSLATION, "Translate all chats", "language automatic every", some && on && Translation.single)
        row(SettingsPlace.TRANSLATION, "My language", "translate into english chinese", some)
        row(SettingsPlace.TRANSLATION, "Never translate", "language skip exceptions", some)
        row(SettingsPlace.TRANSLATION, "Only translate messages with Chinese characters", "language", some && Translation.writing && !to.startsWith("zh"))
        row(SettingsPlace.TRANSLATION, "Translate button when writing", "language send reply", some && Translation.writing)
        row(SettingsPlace.TRANSLATION, "Translated by", "service provider server engine openrouter free", some)
        val paid = some && translation.string("engine") == "openrouter"
        row(SettingsPlace.TRANSLATION, "Model", "ai translate engine", paid)
        row(SettingsPlace.TRANSLATION, "OpenRouter key", "api password credit", paid)

        val mesh = MeshOptions.read(settings?.optJSONObject("mesh"))
        page(SettingsPlace.MESH, "relay mesh bluetooth pass on share", "mesh.relay" in can)
        if ("mesh.relay" in can && mesh != null) {
            row(SettingsPlace.MESH, "SZ Chat", "relay mesh pass on friends")
            row(SettingsPlace.MESH, "Other apps nearby", "relay mesh bluetooth pass on")
            row(SettingsPlace.MESH, meshAccess(), "permission bluetooth relay", mesh.bitChat && !MeshRelay.granted(context))
            row(SettingsPlace.MESH, "Maximum hops", "relay mesh distance")
            row(SettingsPlace.MESH, "SZ Chat picture limit", "relay mesh photo size")
            row(SettingsPlace.MESH, "Hourly relay limit", "mesh data size hour")
        }

        val agent = session.active
        val folders = "chat.folders" in can
        page(SettingsPlace.ASSISTANT, "ai agent bot chat ask help", folders)
        if (folders && agent != null && !session.thinking) {
            val rights = Allowed(context.applicationContext, session.account, agent.id)
            page(SettingsPlace.ASSISTANT_SETTINGS, "ai agent bot options")
            row(SettingsPlace.ASSISTANT_SETTINGS, "Manage agents and models", "ai choose change bot")
            row(SettingsPlace.ASSISTANT_SETTINGS, "What it can do", "ai permissions abilities allow rights")
            row(SettingsPlace.ASSISTANT_SETTINGS, "What it can read", "ai permissions chats access privacy allow", Ability.READ !in rights.off)
            row(SettingsPlace.ASSISTANT_SETTINGS, "Allowed without asking you", "ai permissions confirm ask again", rights.words(ToolBox.of(context)).isNotEmpty())
            row(SettingsPlace.ASSISTANT_SETTINGS, "OpenRouter key", "ai api password credit")
            row(SettingsPlace.ASSISTANT_SETTINGS, "Clear assistant chat", "ai delete history erase new", session.turns.isNotEmpty())
        }
        page(SettingsPlace.PHONE_ASSISTANT, "ai gemini voice permissions", phoneAssistant)
        row(SettingsPlace.PHONE_ASSISTANT, "Find chats, message and call", "ai voice allow permissions send", phoneAssistant)
        row(SettingsPlace.PHONE_ASSISTANT, "Read messages", "ai voice allow permissions privacy", phoneAssistant && PhoneAssistant.access(context, session.account).use)

        row(SettingsPlace.MAIN, "Send feedback", "help support contact problem bug report idea question", Feedback.available)
        row(SettingsPlace.MAIN, "Feedback button", "tab edge hide", Feedback.available)
        page(SettingsPlace.UPDATES, "version build new upgrade install about", BuildConfig.UPDATE_ENABLED)
        row(SettingsPlace.UPDATES, "Check for updates", "version new upgrade", BuildConfig.UPDATE_ENABLED && !update.busy)
        row(SettingsPlace.UPDATES, "Auto-download", "automatic updates", BuildConfig.UPDATE_ENABLED)
        page(SettingsPlace.LICENSES, "legal copyright about source code")
    }.also { if (whole) search.table = it }
}
