package org.telegram.friends

import android.app.*
import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.net.Uri
import android.os.Build
import androidx.compose.runtime.*
import androidx.core.app.NotificationCompat
import androidx.core.content.edit
import app.shenzhen.friends.notify.Notifications
import app.shenzhen.friends.notify.Request
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.*
import org.json.JSONObject
import java.net.Inet4Address
import java.net.NetworkInterface
import java.util.Locale

/** One thing that must be right before the copying starts, in the library's order. */
internal data class Check(val name: String, val state: String, val free: Long, val needed: Long, val page: String)

/** How far a linked app is with the older messages that are still on the person's phone. The library says it. */
internal class OlderMessages(row: JSONObject) {
    val app = row.string("app_id")
    val name = row.string("app_name").trim().ifBlank { "the app" }
    val rev = row.optLong("rev")
    val state = row.string("state")
    val id = row.string("id")
    val way = row.string("way")
    val first = row.optBoolean("first")
    val chat = row.string("conversation_id")
    val received = row.optLong("received_bytes")
    val filled = row.optInt("chats_filled", -1)
    /** Chats for which even older messages are still on their way. */
    val stillComing = row.optJSONObject("older")?.optInt("chats_open") ?: 0
    val room = row.optLong("room_bytes", -1)
    val reason = row.string("reason")
    val answered = row.optBoolean("answered")
    val seen = row.optBoolean("seen")
    val canStart = row.optBoolean("can_start")
    val needsChat = row.optBoolean("needs_chat")
    val refused = row.optJSONObject("refused")
    val loading = row.string("contacts") == "loading"
    val loadingSince = row.optLong("contacts_since_ms")
    val place = if (row.string("place") == "server") "server" else "computer"
    val ways = row.lines("ways")
    /** The start of an address that opens the other app, or empty. */
    val open = NeedsYou.safe(row.string("open"))
    val steps = row.lines("steps")
    val help = row.lines("help")
    val page = row.string("page")
    val checks = row.optJSONArray("checks")?.let { row.entries("checks").map { check ->
        Check(check.string("check"), check.string("state"), check.optLong("free_bytes", -1), check.optLong("needed_bytes", -1), check.string("other_phone_page"))
    } }
    val ready = row.optBoolean("ready")

    val copying get() = state == "waiting" || state == "running" || state == "quiet"
    val going get() = copying || state == "checking" || state == "ended" || state == "reading"
    val over get() = state == "interrupted" || state == "expired" || state == "done"

    companion object {
        private fun JSONObject.lines(key: String): List<String> =
            optJSONArray(key)?.let { list -> List(list.length()) { list.optString(it).trim() }.filter(String::isNotEmpty) }.orEmpty()

        fun of(list: JSONObject?, app: String): OlderMessages? =
            list?.entries("history_import").orEmpty().firstOrNull { it.string("app_id") == app }?.let(::OlderMessages)
    }
}

/** Opens the page for the older messages of an app, or of one chat in it. */
internal val LocalBringOlder = compositionLocalOf<(app: String, chat: String?) -> Unit> { { _, _ -> } }

@Composable
internal fun rememberOlder(app: String?): OlderMessages? {
    val list by FriendsHost.list.collectAsState()
    return remember(list, app) { app?.let { OlderMessages.of(list, it) } }
}

/** "240 MB", "2.1 GB". */
internal fun amount(bytes: Long): String = when {
    bytes >= 1_000_000_000 -> String.format(Locale.US, "%.1f GB", bytes / 1e9)
    else -> "${maxOf(1, bytes / 1_000_000)} MB"
}

internal fun roomLeft(bytes: Long) = if (bytes >= 1_000_000_000) "${bytes / 1_000_000_000} GB" else "${bytes / 1_000_000} MB"

/** What only this phone knows about its way to the person's computer. */
internal object PhoneNetwork {
    @Suppress("DEPRECATION")
    private fun any(context: Context, test: (NetworkCapabilities) -> Boolean): Boolean {
        val manager = context.getSystemService(ConnectivityManager::class.java) ?: return false
        return manager.allNetworks.any { network -> manager.getNetworkCapabilities(network)?.let(test) == true }
    }

    // A cable leads into the same home network.
    fun wifi(context: Context) = any(context) {
        it.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN) &&
            (it.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) || it.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET))
    }

    fun vpn(context: Context) = any(context) { it.hasTransport(NetworkCapabilities.TRANSPORT_VPN) }

    /** This phone's addresses in the networks right around it, its own hotspot too. Neither a VPN nor the mobile network. */
    fun near(): Set<String> = runCatching {
        NetworkInterface.getNetworkInterfaces().asSequence()
            .filter { it.isUp && !it.isLoopback && !it.isPointToPoint && far.none(it.name::contains) }
            .flatMap { it.inetAddresses.asSequence() }
            .filter { it is Inet4Address && it.isSiteLocalAddress }.mapNotNullTo(hashSetOf()) { it.hostAddress }
    }.getOrDefault(emptySet())

    private val far = listOf("rmnet", "ccmni", "tun", "ppp", "wwan")
}

/** The copying that was started on this phone: opens the other app, watches the network and shows the notifications. */
internal object OlderMessagesHere {
    private val tasks = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private lateinit var app: Context
    private val prefs by lazy { app.getSharedPreferences("older_messages", Context.MODE_PRIVATE) }
    /** By app the copying that was started here. */
    private val mine by lazy { mutableStateMapOf<String, String>().apply { prefs.all.forEach { (key, id) -> if (!key.startsWith(TOLD)) put(key, id.toString()) } } }
    /** By app how it stood in the last list. */
    private val before = mutableMapOf<String, OlderMessages>()
    /** This phone left the network in the copying with this id, and nothing more has arrived since. */
    var left by mutableStateOf<String?>(null)
        private set
    /** The apps for which a start is on its way. */
    val starting = mutableStateMapOf<String, Boolean>()
    private var goesOn: Deferred<Boolean?>? = null

    fun install(context: Context) {
        app = context.applicationContext
        tasks.launch { FriendsHost.list.collect { list -> list?.entries("history_import").orEmpty().forEach { changed(OlderMessages(it)) } } }
    }

    private fun changed(row: OlderMessages) {
        val was = before.put(row.app, row)
        if (left == row.id && !row.copying) left = null
        // The phone came back in time: nobody has to start it again.
        if (was?.id == row.id && !was.copying && (row.state == "running" || row.state == "quiet")) taken(row)
        watch(row)
    }

    private fun watch(row: OlderMessages) {
        if (row.copying && isMine(row) && left != row.id) OlderMessagesService.start(app, row)
    }

    fun isMine(row: OlderMessages) = row.id.isNotEmpty() && row.way != "other_phone" && mine[row.app] == row.id

    /** One tap of the person is one call. Nothing starts it again, and closing the page doesn't stop it. */
    suspend fun start(app: String, way: String, first: Boolean, chat: String?) {
        if (starting.put(app, true) != null) return
        tasks.async {
            try {
                val id = FriendsHost.call("import_start", JSONObject().put("app_id", app).put("way", way).put("first", first)
                    .putOpt("conversation_id", chat)).string("id")
                if (way != "other_phone") {
                    mine[app] = id
                    prefs.edit { putString(app, id) }
                    OlderMessages.of(FriendsHost.list.value, app)?.let(::watch)
                }
            } finally { starting.remove(app) }
        }.await()
    }

    /** The person closed the page of this [id]. Without one: not now. */
    fun seen(app: String, id: String?) = tell("import_seen", JSONObject().put("app_id", app).putOpt("import_id", id))

    /** Says at once that this phone left the network. True if a notification says it, and not a page in front of the person. */
    fun gone(row: OlderMessages): Boolean {
        left = row.id
        tell("import_left", JSONObject().put("app_id", row.app).put("import_id", row.id))
        goesOn?.cancel()
        goesOn = tasks.async { comesBack(row) }
        if (MessageNotifications.launcherVisible || !Notifications.allowed(app)) return false
        prefs.edit { putString(TOLD + row.app, row.id) }
        OlderMessagesService.stopped(app, row)
        return true
    }

    /** For a few minutes: whether it goes on after all. Null if it has come to another end meanwhile. */
    suspend fun goesOn() = goesOn?.await()

    private suspend fun comesBack(row: OlderMessages): Boolean? {
        // What was under way when the phone left still arrives.
        delay(5_000)
        var arrived = -1L
        repeat(60) {
            val now = numbers(row.app)
            if (now != null && (now.id != row.id || now.state in setOf("none", "ended", "reading", "done", "expired"))) return null
            if (now != null && (now.state == "running" || now.state == "quiet")) {
                // Nothing is left if the computer had said meanwhile that it stopped: then this is new.
                if (left != row.id || arrived in 0..<now.received) {
                    left = null
                    taken(now)
                    watch(now)
                    return true
                }
                if (arrived < 0) arrived = now.received
            }
            delay(3_000)
        }
        return false
    }

    suspend fun numbers(app: String): OlderMessages? = try {
        OlderMessages(FriendsHost.call("import_state", JSONObject().put("app_id", app), 5_000).let { it.optJSONObject("row") ?: it })
    } catch (cancel: CancellationException) { if (cancel !is TimeoutCancellationException) throw cancel; null }
    catch (_: Exception) { null }

    /** "The copying has stopped" isn't true any more. */
    private fun taken(row: OlderMessages) {
        prefs.edit { remove(TOLD + row.app) }
        OlderMessagesService.goesOn(app, row)
        MessageNotifications.withdraw(app, thread(row.app))
    }

    /** This phone has said it already, and sooner. The row may still be the one from before. */
    fun told(request: Request): Boolean {
        val id = prefs.getString(TOLD + request.thread.removePrefix("import:"), null) ?: return false
        return request.key.endsWith("$id:interrupted")
    }

    /** False if the other app is not on this phone. */
    fun open(from: Context, row: OlderMessages): Boolean = row.open.isNotEmpty() && try {
        from.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(row.open)).addCategory(Intent.CATEGORY_BROWSABLE).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        true
    } catch (_: ActivityNotFoundException) { false }
    catch (_: SecurityException) { false }

    private fun tell(kind: String, args: JSONObject) {
        tasks.launch {
            try { FriendsHost.call(kind, args) }
            catch (cancel: CancellationException) { if (cancel !is TimeoutCancellationException) throw cancel }
            catch (_: Exception) { /* The next change says it anew. */ }
        }
    }

    const val KIND = "history_import"
    private const val TOLD = "told:"
    fun thread(app: String) = "import:$app"
}

/**
 * Keeps SZ Chat awake beside the other app while that one copies, and notices at once when this phone leaves the network.
 * Its notification says how far it is, then that it stopped.
 */
class OlderMessagesService : Service() {
    private val tasks = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private var watched: OlderMessages? = null
    private var said: Pair<String, Boolean>? = null
    /** Its notification says that the copying has stopped. */
    private var stopped = false

    override fun onBind(intent: Intent?) = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val row = intent?.getStringExtra(APP)?.let { OlderMessages.of(FriendsHost.list.value, it) }
        try {
            getSystemService(NotificationManager::class.java).createNotificationChannel(
                NotificationChannel(CHANNEL, "Copying older messages", NotificationManager.IMPORTANCE_LOW).apply { setShowBadge(false) })
            startForeground(ID, card(this, row), if (Build.VERSION.SDK_INT >= 34) ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE else 0)
        } catch (_: Exception) {
            stopSelf()
            return START_NOT_STICKY
        }
        if (row == null) stopSelf()
        else if (here !== this || watched?.id != row.id) {
            here = this
            watched = row
            said = null
            stopped = false
            tasks.coroutineContext.cancelChildren()
            tasks.launch { watch(row) }
        }
        return START_NOT_STICKY
    }

    private suspend fun watch(begun: OlderMessages) {
        var near = PhoneNetwork.near()
        var away = 0
        var turn = 0
        var stays = false
        while (true) {
            val row = OlderMessages.of(FriendsHost.list.value, begun.app)
            if (row == null || row.id != begun.id || !row.copying) break
            val now = withContext(Dispatchers.IO) { PhoneNetwork.near() }
            // Until the other app copies, the person may still change the network.
            if (row.state == "waiting" || near.isEmpty()) near = now
            else if (now.any(near::contains)) away = 0
            // A short gap is not the end: it can be the same address again a moment later.
            else if (++away == 2) {
                stopped = OlderMessagesHere.gone(row)
                if (!stopped) break
                val goesOn = OlderMessagesHere.goesOn()
                stays = goesOn == false
                if (goesOn != true) break
                near = PhoneNetwork.near()
                away = 0
                goOn(row)
            }
            if (turn++ % 2 == 0) OlderMessagesHere.numbers(row.app)?.let { watched = it }
            show()
            delay(1_000)
        }
        end(stays)
    }

    private fun goOn(row: OlderMessages) {
        if (!stopped) return
        stopped = false
        watched = row
        said = null
        show()
    }

    /** Draws it again if it says something else now, or if the app has just locked. */
    private fun show() {
        val row = watched ?: return
        val now = words(row) to AppLock.check()
        if (now == said || stopped) return
        said = now
        getSystemService(NotificationManager::class.java).notify(ID, card(this, row))
    }

    private fun end(stays: Boolean) {
        if (here === this) here = null
        stopForeground(if (stays) STOP_FOREGROUND_DETACH else STOP_FOREGROUND_REMOVE)
        stopSelf()
    }

    override fun onDestroy() {
        if (here === this) here = null
        tasks.cancel()
        super.onDestroy()
    }

    companion object {
        private const val CHANNEL = "szchat.older"
        private const val ID = 5813
        private const val APP = "app"

        private var here: OlderMessagesService? = null

        internal fun start(context: Context, row: OlderMessages) {
            if (here?.watched?.id == row.id) return
            // From the background Android allows it only for some phones. The copying goes on without it.
            runCatching { context.startForegroundService(Intent(context, OlderMessagesService::class.java).putExtra(APP, row.app)) }
        }

        /** The app has just locked. */
        fun hide() { here?.show() }

        /** The page is open: what the notification says about its end is not needed. */
        internal fun forget(context: Context) {
            val now = here
            if (now == null) context.getSystemService(NotificationManager::class.java).cancel(ID)
            else if (now.stopped || now.watched?.copying != true) now.end(false)
        }

        /** The copying goes on: the notification says so again. */
        internal fun goesOn(context: Context, row: OlderMessages) {
            here?.goOn(row) ?: context.getSystemService(NotificationManager::class.java).cancel(ID)
        }

        /** Takes the place of the one that says how far it is. It names nobody, so the lock changes nothing. */
        internal fun stopped(context: Context, row: OlderMessages) {
            val words = (if (row.way == "hotspot") "The hotspot went off, or your ${row.place} left it." else "This phone left the Wi-Fi.") + " Tap to start again."
            context.getSystemService(NotificationManager::class.java).notify(ID, base(context, MESSAGES, row).setContentTitle("The copying has stopped")
                .setContentText(words).setStyle(NotificationCompat.BigTextStyle().bigText(words)).setAutoCancel(true)
                .setVisibility(NotificationCompat.VISIBILITY_PUBLIC).build())
        }

        private fun words(row: OlderMessages) = when {
            row.state == "waiting" -> "Waiting for you in ${row.name}."
            row.received <= 0 -> "Leave ${row.name} open."
            else -> "About ${amount(row.received)} so far. Leave ${row.name} open."
        }

        private fun base(context: Context, channel: String, row: OlderMessages?): NotificationCompat.Builder {
            val account = FriendsHost.list.value?.optJSONObject("footer")?.string("friends_id").orEmpty()
            return NotificationCompat.Builder(context, channel).setSmallIcon(R.drawable.chat_notification).setColor(0xff11acfa.toInt()).setLocalOnly(true)
                .setContentIntent(MessageNotifications.openChat(context, noticeTag(account, OlderMessagesHere.thread(row?.app.orEmpty()))))
        }

        private fun card(context: Context, row: OlderMessages?): Notification {
            fun lasting() = base(context, CHANNEL, row).setOngoing(true).setOnlyAlertOnce(true).setSilent(true).setCategory(NotificationCompat.CATEGORY_PROGRESS)
                .setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE)
            val hidden = lasting().setContentTitle("SZ Chat").setContentText("Copying older messages").build()
            return if (AppLock.check() || row == null) hidden else lasting().setContentTitle("Copying your ${row.name} chats".legible())
                .setContentText(words(row)).setVisibility(NotificationCompat.VISIBILITY_PRIVATE).setPublicVersion(hidden)
                .setProgress(0, 0, true).build()
        }
    }
}
