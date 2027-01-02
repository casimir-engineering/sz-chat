package app.shenzhen.friends.plugin

import android.app.Activity
import android.app.Application
import android.content.Context
import android.content.Intent
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.util.Log
import androidx.activity.ComponentActivity
import app.shenzhen.friends.embed.SZFriends
import app.shenzhen.friends.home.FriendsHome
import app.shenzhen.friends.notify.Notifications
import app.tauri.plugin.Channel
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.channels.BufferOverflow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout
import org.json.JSONArray
import org.json.JSONObject
import java.io.File

/** An intent Friends refused, with its error code and, when it gave one, the sentence to show. */
class FriendsException(val code: String, message: String? = null) : Exception(message)

/**
 * What the app is, for Friends: its name (in the background notification, "Show in <app>" on received files), the URL
 * scheme of its notification taps (`<linkScheme>://friends[/conversation/<id>]`), and what received files offer.
 */
data class FriendsConfig(
    val appName: String,
    val linkScheme: String,
    /** Received files offer Open in these formats (extensions); `*` for every file (Friends' openFile says when none opens). */
    val openFormats: List<String> = listOf("*"),
    /**
     * Whether the library opens Friends itself on a notification's tap (it sets [FriendsHost.pendingOpen]). False when
     * the app's own navigation routes `<linkScheme>://friends/…` links.
     */
    val handlesLinks: Boolean = true,
    /** The tag of the library's log lines. */
    val logTag: String = "SZFriends.Plugin",
    /** App-provided, local-only ID tools. Only expose them when installed by the host app. */
    val qrImage: ((String) -> String)? = null,
    val supportsIdScanner: Boolean = false,
    val releaseHints: Boolean = false,
)

/**
 * The one connection an app has to the embedded Friends core (`SZFriends`), shared by the panel's WebViews and the
 * app's own screens: it says hello, routes each reply to whoever sent the intent and each snapshot to whoever owns the
 * subscription, as the Tauri plugin's host and router do (tauri/src/host.rs, router.rs).
 *
 * Owners: [HOST] (the app's own Kotlin: the badge, the list for Send to a friend, views it keeps) or a WebView's label.
 */
object FriendsHost : SZFriends.Listener {
    const val HOST = "host"

    /** What the panel implements (PROTOCOL.md § Capabilities), as Shenzhen 3D's Android build says it, plus `files.share`. */
    private val CAPABILITIES = listOf(
        "send.files", "mentions", "list.menu", "nearby.found", "nearby.requests", "files.again", "transfers.boost",
        "transfers.progress", "notifications.focus", "background.reachable", "files.share",
    )

    private lateinit var app: Application
    lateinit var config: FriendsConfig
        private set
    private val tag get() = if (::config.isInitialized) config.logTag else "SZFriends.Plugin"

    /** The library's own scope: work that outlives a screen (sending, unsubscribing). */
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)

    /** The application's context, once [install] ran. */
    val context: Context get() = app

    /**
     * This connection's capabilities: Locate on received files when SZ Files is here to show them (`files.locate`),
     * and in a guest (another app holds Friends here) `friends.guest` without Stay reachable, which is that app's.
     */
    private fun nativeBitchat() = app.packageName == "app.shenzhen.messenger" && FriendsHome.isolated(app)
    private fun nativeChatTags() = app.packageName == "app.shenzhen.messenger" && FriendsHome.isolated(app)

    private fun capabilities(): List<String> {
        val guest = runCatching { SZFriends.role() == "guest" }.getOrDefault(false)
        if (FriendsHome.isolated(app)) {
            val isolated = (CAPABILITIES - "files.share") + listOf("files.private", "calls.direct", "calls.group", "calls.group.media", "groups", "chats.linked", "push.wake.v1", "feedback.v1", "translate.v1", "translate.v2", "translate.relay", "translate.arrive", "needs_you", "link_state", "chats.presence", "chats.seen", "groups.files", "groups.members", "groups.mention", "stickers", "files.auto", "storage.chats", "calls.history", "voice.text.v1", "chats.channels", "compare", "contacts.add", "chats.ai", "history_import", "edit.confirm")
            val tags = if (nativeChatTags()) isolated + "chat.tags" else isolated
            return if (nativeBitchat()) tags + "bitchat.public.v1" else tags
        }
        val locate = runCatching { com.shenzhen.friends.FriendsPlugin.showsFiles(app) }.getOrDefault(false)
        return CAPABILITIES.filter { !(guest && it == "background.reachable") } +
            listOfNotNull("files.locate".takeIf { locate }, "friends.guest".takeIf { guest })
    }

    private val main = Handler(Looper.getMainLooper())
    private val lock = Any()

    private var attached = false
    private var started = false
    private var unavailable = false
    private var linkState = "idle"
    private var nextId = 2L
    private val pending = HashMap<String, Pending>()
    private val owners = HashMap<String, String>()
    private val held = ArrayDeque<Pair<String, JSONObject>>()
    private val windows = HashMap<String, (JSONObject) -> Unit>()
    private var welcome: JSONObject? = null
    private var badgeData: JSONObject? = null
    private var listSubscription: String? = null
    /** The app's own subscriptions besides the badge and the list: their snapshots. */
    private val watchers = HashMap<String, (JSONObject) -> Unit>()
    /** Views the app keeps subscribed on every connection ([keep]). */
    private val kept = ArrayList<Kept>()
    /** Received files the core offered to open: Open and Share… take only these. */
    private val offered = LinkedHashSet<String>()

    private class Kept(val view: String, val requires: String?, val onData: (JSONObject?) -> Unit)

    private val _ready = MutableStateFlow(false)
    private val _connectionGeneration = MutableStateFlow(0L)
    val connectionGeneration: StateFlow<Long> = _connectionGeneration.asStateFlow()
    /** The core answered hello and the app may send intents. */
    val ready: StateFlow<Boolean> = _ready.asStateFlow()

    /** A call may have appeared or ended, or the connection is new: ask once. */
    val callChanges = MutableSharedFlow<Unit>(extraBufferCapacity = 1, onBufferOverflow = BufferOverflow.DROP_OLDEST)

    private val _badge = MutableStateFlow<JSONObject?>(null)
    /** The `badge` view's data: `count` is how many conversations wait for the person. */
    val badge: StateFlow<JSONObject?> = _badge.asStateFlow()

    private val _list = MutableStateFlow<JSONObject?>(null)
    /** The `list` view's data (PROTOCOL.md § Views, list), for Send to a friend. */
    val list: StateFlow<JSONObject?> = _list.asStateFlow()

    /** A profile verified by the list subscription on this connection. Cached [list] is independent. */
    data class ListProfile(val account: String, val generation: Long)
    private val _listProfile = MutableStateFlow<ListProfile?>(null)
    val listProfile: StateFlow<ListProfile?> = _listProfile.asStateFlow()
    private var profileList: JSONObject? = null

    /** Whether a collected inbox belongs to the current helper connection. */
    fun isCurrentList(profile: ListProfile, snapshot: JSONObject?): Boolean = synchronized(lock) {
        snapshot != null && snapshot === profileList && profile == _listProfile.value
    }

    // Called under lock while routing the current host list subscription.
    private fun updateListProfile(frame: JSONObject) {
        profileList = frame.optJSONObject("data")
        val account = profileList?.optJSONObject("footer")?.opt("friends_id") as? String
        _listProfile.value = account?.takeIf { it.isNotBlank() }?.let { ListProfile(it, _connectionGeneration.value) }
    }

    /** The person's own devices and their friends, for the app's own screens (FriendsSendSheet, FriendsPeopleSheet). */
    val people: StateFlow<List<FriendsPerson>> by lazy {
        list.map { friendsPeople(it) }.stateIn(scope, SharingStarted.Eagerly, emptyList())
    }

    /** Where a notification's tap or a share from another app asks to go: show Friends, then clear this. */
    val pendingOpen = MutableStateFlow<OpenRequest?>(null)

    /** [conversationId] null: the list. [shared]: files another app shared with "Send to a friend" wait. */
    class OpenRequest(val conversationId: String?, val shared: Boolean = false)

    private class Pending(val owner: String, val kind: String, val fields: JSONObject, val done: CompletableDeferred<Routed>)
    class Routed(val reply: JSONObject, val snapshot: JSONObject?)

    // --- Start -------------------------------------------------------------------------------------------------

    /**
     * Once, from `Application.onCreate` (or before the first activity is created): the launcher activity reaches
     * Friends from its onCreate (SZFriends.attach), and its intents (notification taps, shared files) reach [pendingOpen].
     */
    fun install(application: Application, config: FriendsConfig) {
        if (::app.isInitialized) return
        app = application
        this.config = config
        application.registerActivityLifecycleCallbacks(object : Application.ActivityLifecycleCallbacks {
            override fun onActivityCreated(activity: Activity, savedInstanceState: Bundle?) {
                if (activity !is ComponentActivity || !isLauncher(activity)) return
                holdReachableService(activity)
                runCatching { SZFriends.attach(activity) }.onFailure { Log.e(tag, "attach", it) }
                attached = true
                takeIntent(activity.intent)
                activity.addOnNewIntentListener { takeIntent(it) }
            }
            override fun onActivityStarted(activity: Activity) {}
            override fun onActivityResumed(activity: Activity) {}
            override fun onActivityPaused(activity: Activity) {}
            override fun onActivityStopped(activity: Activity) {}
            override fun onActivitySaveInstanceState(activity: Activity, outState: Bundle) {}
            // A Friends page belongs to its activity: it goes with it.
            override fun onActivityDestroyed(activity: Activity) = PanelPage.destroy(activity)
        })
    }

    /**
     * With "Stay reachable in the background" on, the Kotlin half starts its foreground service when the activity
     * resumes, but the service stops at once without going to the foreground while the core has not started yet
     * (it takes that for a restart without the app), and Android then ends the app. Until the core's own channel
     * arrives (notifySetup), a stand-in that refuses every event lets the service start; refused events stay where
     * they are (a notification tap's key is reported again when the core is set up).
     */
    private fun holdReachableService(activity: Activity) {
        if (Notifications.responses != null) return
        if (!Notifications.preferences(activity).getBoolean(Notifications.BACKGROUND_ON, false)) return
        Notifications.responses = Channel(-1) { throw IllegalStateException("Friends is starting") }
    }

    private fun isLauncher(activity: Activity): Boolean {
        val launch = activity.packageManager.getLaunchIntentForPackage(activity.packageName)?.component?.className
        // Never attach a lock-screen call activity when the isolated launcher cannot be resolved.
        return launch == activity.javaClass.name || (launch == null && !FriendsHome.isolated(activity))
    }

    /** A notification's tap (`<scheme>://friends[/conversation/<id>]`) or files shared with "Send to a friend". */
    private fun takeIntent(intent: Intent?) {
        intent ?: return
        val data = intent.data
        if (intent.action == Intent.ACTION_VIEW) {
            if (!config.handlesLinks || data?.scheme != config.linkScheme || data.host != "friends") return
            val path = data.path.orEmpty()
            val id = path.removePrefix("/conversation/").takeIf { path.startsWith("/conversation/") && it.isNotEmpty() }
            pendingOpen.value = OpenRequest(id)
        } else if (intent.action?.endsWith(".SHARED") == true || intent.action?.contains("szfriends", true) == true) {
            pendingOpen.value = OpenRequest(null, shared = true)
        }
    }

    /** After the app's first frame: loads the library and starts the core; hello follows in onConnected. */
    fun start() {
        if (started) return
        if (!attached) {
            Log.w(tag, "no activity attached: Friends waits")
            return
        }
        startCore()
    }

    /** Android recreated a running call listener without its launcher. Use the same headless
     * bridge as a home serving a guest. Never initiate account sharing or permission prompts. */
    fun startForCallService() {
        if (started) return
        check(FriendsHome.isolated(app))
        if (!attached) {
            FriendsHome.appContext = app
            SZFriends.bridge(app)
        }
        startCore()
    }

    private fun startCore() {
        started = true
        val ok = runCatching {
            SZFriends.start(SZFriends.Config(appName = config.appName, linkScheme = config.linkScheme), this)
        }.onFailure { Log.e(tag, "start", it) }.getOrDefault(false)
        if (!ok) onUnavailable()
        synchronized(lock) { if (linkState == "idle") linkState = "connecting" }
        announce()
    }

    // --- The connection ----------------------------------------------------------------------------------------

    override fun onConnected() {
        // Where Friends keeps its pictures and animals: the home app's folder when Friends lives in another app.
        runCatching { friendsDir = SZFriends.homeDir() }
        synchronized(lock) {
            connectionLost()
            linkState = "handshaking"
        }
        announce()
        val client = JSONObject()
            .put("app_id", app.packageName)
            .put("app_name", config.appName)
            .put("app_version", appVersion())
            .put("toolkit", "android")
            .put("reveal_in", config.appName)
            .put("pid", android.os.Process.myPid())
            .put("url_scheme", config.linkScheme)
        val hello = JSONObject()
            .put("type", "hello").put("id", "1")
            .put("protocol", JSONObject().put("major", 1).put("minor", 0).put("min_major", 1))
            .put("client", client)
            .put("embedded_helper", JSONObject.NULL)
            .put("capabilities", JSONArray(capabilities()).apply {
                if (config.releaseHints) put("szchat.updates")
                if (Notifications.presenter != null) put("szchat.notifications")
            })
            .put("open_formats", JSONArray(config.openFormats))
            .put("locale", app.resources.configuration.locales[0].toLanguageTag())
        SZFriends.send(hello.toString())
    }

    override fun onUnavailable() {
        synchronized(lock) {
            unavailable = true
            linkState = "unavailable"
            profileList = null
            _listProfile.value = null
            _connectionGeneration.value++
        }
        announce()
    }

    override fun onFrame(frame: String) {
        val json = runCatching { JSONObject(frame) }.getOrNull() ?: return
        when (json.optString("type")) {
            "welcome" -> {
                synchronized(lock) {
                    welcome = json
                    linkState = "ready"
                }
                _ready.value = true
                callChanges.tryEmit(Unit)
                FriendsHome.welcomed()
                announce()
                hostSubscribe()
            }
            "reply" -> reply(json)
            "call_changed" -> callChanges.tryEmit(Unit)
            "snapshot" -> {
                snapshot(json)
                FriendsHome.reconnected()
            }
            "goodbye" -> {
                synchronized(lock) { connectionLost(); linkState = "connecting" }
                announce()
            }
        }
    }

    /** The connection closed or a new one opened: subscriptions are void and waiting intents answer as lost. */
    private fun connectionLost() {
        profileList = null
        _listProfile.value = null
        _connectionGeneration.value++
        _ready.value = false
        owners.clear()
        held.clear()
        welcome = null
        listSubscription = null
        watchers.clear()
        val lost = pending.toMap()
        pending.clear()
        for ((id, p) in lost) p.done.complete(Routed(error(id, "connection_lost", true), null))
        if (badgeData != null) {
            badgeData = null
            _badge.value = null
            deliverAll(JSONObject().put("kind", "badge").put("data", JSONObject.NULL))
        }
    }

    private fun hostSubscribe() {
        scope.launch(Dispatchers.IO) {
            runCatching { request(HOST, "subscribe", JSONObject().put("view", "badge")) }
            runCatching {
                // reply() records the subscription and delivers its first snapshot.
                request(HOST, "subscribe", JSONObject().put("view", "list"))
            }
            for (k in synchronized(lock) { kept.toList() }) {
                if (k.requires != null && k.requires !in helperCapabilities()) continue
                runCatching {
                    val routed = request(HOST, "subscribe", JSONObject().put("view", k.view))
                    val sub = routed.reply.optJSONObject("result")?.optString("subscription")?.ifEmpty { null }
                    routed.snapshot?.let { k.onData(it.optJSONObject("data")) }
                    sub?.let { watch(it) { frame -> k.onData(frame.optJSONObject("data")) } }
                }
            }
        }
    }

    /** Asks for more of the [list]'s older rows, which then arrive in it (PROTOCOL.md § Views, `more_linked`). */
    suspend fun loadEarlierList() {
        val subscription = synchronized(lock) { listSubscription } ?: return
        call("load_earlier", JSONObject().put("subscription", subscription))
    }

    /**
     * Keeps [view] subscribed for the app on every connection (when the core has [requires], if given): its data
     * arrives in [onData], on a thread of the library's.
     */
    fun keep(view: String, requires: String? = null, onData: (JSONObject?) -> Unit) {
        synchronized(lock) { kept += Kept(view, requires, onData) }
    }

    // --- Intents -----------------------------------------------------------------------------------------------

    /** Sends one intent for [owner]; resolves with its reply (and, for a subscription, its first snapshot). */
    suspend fun request(owner: String, kind: String, fields: JSONObject = JSONObject()): Routed =
        sendRequest(owner, kind, fields, native = false)

    private suspend fun sendRequest(owner: String, kind: String, fields: JSONObject, native: Boolean,
                                    expectedConnection: Long? = null): Routed {
        if (kind.startsWith("bitchat_") && (!native || owner != HOST || expectedConnection == null || !nativeBitchat())) {
            return Routed(error(null, "not_allowed", false), null)
        }
        if ((kind == "chat_tags" || kind == "chat_tags_apply") &&
            (!native || owner != HOST || expectedConnection == null || !nativeChatTags())) {
            return Routed(error(null, "not_allowed", false), null)
        }
        if (kind.startsWith("call_") && (owner != HOST || !FriendsHome.isolated(app))) {
            return Routed(error(null, "not_allowed", false), null)
        }
        val done = CompletableDeferred<Routed>()
        val id: String
        // Files go to Friends as paths it can read: when Friends lives in another app, they are handed to it first.
        val sending = if (kind == "send_files") prepared(fields) ?: return Routed(error(null, "file_unreadable", false), null)
        else fields
        synchronized(lock) {
            if (expectedConnection != null && expectedConnection != _connectionGeneration.value) {
                return Routed(error(null, "connection_lost", true), null)
            }
            if (linkState != "ready") return Routed(error(null, "not_ready", true), null)
            id = (nextId++).toString()
            val frame = JSONObject(sending.toString()).put("type", kind).put("id", id)
            pending[id] = Pending(owner, kind, fields, done)
            if (!SZFriends.send(frame.toString())) {
                pending.remove(id)
                return Routed(error(null, "not_ready", true), null)
            }
        }
        return done.await()
    }

    /** `fields` with each file's path one Friends can read (SZFriends.prepareFiles); null when one cannot be handed over. */
    private suspend fun prepared(fields: JSONObject): JSONObject? = withContext(Dispatchers.IO) {
        val copy = JSONObject(fields.toString())
        val files = copy.optJSONArray("files") ?: return@withContext copy
        val paths = (0 until files.length()).map { files.optJSONObject(it)?.optString("path").orEmpty() }
        val ready = runCatching { SZFriends.prepareFiles(paths) }.onFailure { Log.w(tag, "files not handed to Friends", it) }
            .getOrNull() ?: return@withContext null
        ready.forEachIndexed { i, path -> files.optJSONObject(i)?.put("path", path) }
        copy
    }

    /** An intent from the app's own Kotlin: its `result`, or [FriendsException] with the error's code. */
    suspend fun call(kind: String, fields: JSONObject = JSONObject(), timeoutMs: Long = 30_000): JSONObject =
        callOnConnection(null, kind, fields, timeoutMs)

    suspend fun callOnConnection(connection: Long?, kind: String, fields: JSONObject, timeoutMs: Long): JSONObject {
        val routed = withTimeout(timeoutMs) {
            sendRequest(HOST, kind, fields, native = true, expectedConnection = connection)
        }
        val reply = routed.reply
        if (!reply.optBoolean("ok")) {
            val error = reply.optJSONObject("error")
            throw FriendsException(error?.optString("code") ?: "failed", error?.optString("message")?.takeIf { it.isNotEmpty() && it != "null" })
        }
        val result = reply.optJSONObject("result") ?: JSONObject()
        // A chat's photos and files, asked for once instead of followed.
        if (kind == "conversation_media") offer(JSONObject().put("data", result))
        return result
    }

    /**
     * Sends files to a conversation (a friend, or the person's own devices): each a path this app can read, staged
     * where it stays until sent ([newOutgoingFolder]). Returns the transfer ids.
     */
    suspend fun sendFiles(conversationId: String, files: List<File>): List<String> = withContext(Dispatchers.IO) {
        val objects = JSONArray()
        for (f in files) objects.put(JSONObject().put("path", f.absolutePath).put("display_name", f.name))
        val result = call(
            "send_files",
            JSONObject().put("conversation_id", conversationId).put("files", objects)
                .put("client_token", java.util.UUID.randomUUID().toString()),
        )
        val ids = result.optJSONArray("transfer_ids") ?: JSONArray()
        (0 until ids.length()).map { ids.optString(it) }
    }

    private fun reply(frame: JSONObject) {
        val id = frame.optString("re").ifEmpty { return }
        val deliveries = ArrayList<() -> Unit>()
        val entry: Pending
        var snapshot: JSONObject? = null
        synchronized(lock) {
            entry = pending.remove(id) ?: return
            val subscription = frame.optJSONObject("result")?.optString("subscription")?.ifEmpty { null }
            if (frame.optBoolean("ok") && subscription != null && createsSubscription(entry.kind)) {
                owners[subscription] = entry.owner
                snapshot = takeHeld(subscription)
                if (entry.owner == HOST && snapshot?.optString("view") == "badge") {
                    val s = snapshot!!
                    deliveries += { badgeSnapshot(s) }
                    snapshot = null
                } else if (entry.owner == HOST && listSubscription == null && entry.fields.optString("view") == "list") {
                    // Known before the next frame arrives, so an update is neither missed nor overwritten by this one.
                    listSubscription = subscription
                    snapshot?.let { s ->
                        updateListProfile(s)
                        deliveries += { _list.value = s.optJSONObject("data") }
                    }
                    snapshot = null
                }
            }
            if (entry.kind == "unsubscribe") {
                val sub = entry.fields.optString("subscription")
                if (owners[sub] == entry.owner) owners.remove(sub)
                takeHeld(sub)
            }
        }
        deliveries.forEach { it() }
        entry.done.complete(Routed(frame, snapshot))
    }

    private fun snapshot(frame: JSONObject) {
        offer(frame)
        val subscription = frame.optString("subscription").ifEmpty { return }
        val owner: String?
        var isList = false
        var watcher: ((JSONObject) -> Unit)? = null
        synchronized(lock) {
            owner = owners[subscription]
            if (owner == HOST) {
                isList = subscription == listSubscription
                if (isList) updateListProfile(frame)
                watcher = watchers[subscription]
            }
            // No owner yet, or the app has not called watch() yet: keep the latest.
            if (owner == null || (owner == HOST && !isList && watcher == null && frame.optString("view") != "badge")) {
                hold(subscription, frame)
                return
            }
        }
        when {
            owner == HOST && frame.optString("view") == "badge" -> badgeSnapshot(frame)
            owner == HOST -> if (isList) _list.value = frame.optJSONObject("data") else watcher?.invoke(frame)
            else -> deliverTo(owner!!, JSONObject().put("kind", "snapshot").put("frame", frame))
        }
    }

    /**
     * The snapshots of a subscription the app made itself ([request] with [HOST]) go to [onSnapshot]. An update that
     * came since the reply is delivered first, under the lock so that a later one cannot overtake it: handle the
     * reply's own snapshot before calling this.
     */
    fun watch(subscription: String, onSnapshot: (JSONObject) -> Unit) = synchronized(lock) {
        watchers[subscription] = onSnapshot
        takeHeld(subscription)?.let(onSnapshot)
        Unit
    }
    fun unwatch(subscription: String) = synchronized(lock) { watchers.remove(subscription) }

    private fun hold(subscription: String, frame: JSONObject) {
        held.removeAll { it.first == subscription }
        if (held.size >= 64) held.removeFirst()
        held.addLast(subscription to frame)
    }

    private fun takeHeld(subscription: String): JSONObject? {
        val i = held.indexOfFirst { it.first == subscription }
        return if (i < 0) null else held.removeAt(i).second
    }

    private fun badgeSnapshot(frame: JSONObject) {
        val data = frame.optJSONObject("data")
        synchronized(lock) { badgeData = data }
        _badge.value = data
        deliverAll(JSONObject().put("kind", "badge").put("data", data ?: JSONObject.NULL))
    }

    private fun createsSubscription(kind: String) = kind == "subscribe" || kind == "open_conversation"

    /** Paths of received files a snapshot offers (`open`, `show`), so Open and Share… act only on those. */
    private fun offer(frame: JSONObject) {
        fun walk(value: Any?, depth: Int) {
            if (depth > 12) return
            when (value) {
                is JSONObject -> {
                    val path = value.opt("path")
                    if (path is String && (path.startsWith("/") || path.startsWith("content://"))) {
                        synchronized(lock) {
                            offered.remove(path); offered.add(path)
                            if (offered.size > 4096) offered.remove(offered.first())
                        }
                    }
                    for (key in value.keys()) walk(value.opt(key), depth + 1)
                }
                is JSONArray -> for (i in 0 until value.length()) walk(value.opt(i), depth + 1)
            }
        }
        walk(frame.opt("data"), 0)
    }

    fun wasOffered(path: String) = synchronized(lock) { path in offered }

    // --- Windows (the panel's WebViews) -------------------------------------------------------------------------

    internal fun join(label: String, deliver: (JSONObject) -> Unit): JSONObject {
        synchronized(lock) { windows[label] = deliver }
        return status()
    }

    /** A WebView went away or reloaded: its subscriptions end and its waiting intents answer as lost. */
    internal fun forget(label: String) {
        val subscriptions: List<String>
        synchronized(lock) {
            if (windows.remove(label) == null) return
            subscriptions = owners.filterValues { it == label }.keys.toList()
            subscriptions.forEach { owners.remove(it) }
            val lost = pending.filterValues { it.owner == label }
            for ((id, p) in lost) {
                pending.remove(id)
                p.done.complete(Routed(error(id, "connection_lost", true), null))
            }
        }
        scope.launch(Dispatchers.IO) {
            for (s in subscriptions) runCatching { request(HOST, "unsubscribe", JSONObject().put("subscription", s)) }
        }
    }

    internal fun status(): JSONObject = synchronized(lock) {
        val w = welcome
        JSONObject()
            .put("available", !unavailable)
            .put("enabled", true)
            .put("attached", started)
            .put("state", linkState)
            .put("text", when (linkState) {
                "connecting", "handshaking" -> "Starting Friends…"
                "unavailable" -> "Friends can't run on this device."
                else -> ""
            })
            .put("strings", w?.opt("strings") ?: JSONObject.NULL)
            .put("capabilities", w?.optJSONArray("capabilities") ?: JSONArray())
            .put("limits", w?.opt("limits") ?: JSONObject.NULL)
            .put("badge", badgeData ?: JSONObject.NULL)
    }

    /** What the core here can do (its welcome's capabilities, e.g. `folders.share`, `conversation.preview`). */
    fun helperCapabilities(): Set<String> = synchronized(lock) {
        val a = welcome?.optJSONArray("capabilities") ?: return emptySet()
        (0 until a.length()).map { a.optString(it) }.toSet()
    }

    /** Whether this app said it has the feature and the core here has it too: for what goes out by itself, without a switch being looked at. */
    fun agreed(capability: String) = capability in helperCapabilities() && capability in capabilities()

    private fun announce() = deliverAll(JSONObject().put("kind", "status").put("status", status()))

    private fun deliverAll(event: JSONObject) {
        val targets = synchronized(lock) { windows.values.toList() }
        main.post { targets.forEach { it(event) } }
    }

    private fun deliverTo(label: String, event: JSONObject) {
        val target = synchronized(lock) { windows[label] } ?: return
        main.post { target(event) }
    }

    private fun error(id: String?, code: String, retryable: Boolean) = JSONObject()
        .put("type", "reply").put("re", id ?: JSONObject.NULL).put("ok", false)
        .put("error", JSONObject().put("code", code).put("message", JSONObject.NULL)
            .put("retryable", retryable).put("details", JSONObject()))

    private fun appVersion(): String = runCatching {
        app.packageManager.getPackageInfo(app.packageName, 0).versionName ?: "0"
    }.getOrDefault("0")

    // --- Places ------------------------------------------------------------------------------------------------

    @Volatile private var friendsDir: String? = null

    /**
     * Friends' folder (the store, thumbnails, pictures, the animal set): this app's noBackupFilesDir, or the home
     * app's when Friends lives in another app on this phone (read through SZFriends.read then).
     */
    val home: File get() = File(friendsDir ?: app.noBackupFilesDir.absolutePath)

    /** Where files picked or staged for sending go, each in a new private folder of this app (as the plugin stages them). */
    fun newOutgoingFolder(): File {
        val bytes = ByteArray(16).also { java.security.SecureRandom().nextBytes(it) }
        val dir = File(app.noBackupFilesDir, "Friends/Outgoing/" + bytes.joinToString("") { "%02x".format(it) })
        dir.mkdirs()
        return dir
    }
}
