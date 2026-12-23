package org.telegram.friends

import android.Manifest
import android.app.Activity
import android.app.Application
import android.app.Service
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import android.os.UserManager
import android.util.Log
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import app.shenzhen.friends.embed.SZFriends
import app.shenzhen.friends.home.HomeService
import app.shenzhen.friends.plugin.FriendsHost
import app.shenzhen.friends.notify.Notifications
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import java.util.UUID

// An incoming invitation may already be in the middle of an answer handshake
// when System UI delivers a previously tapped Decline action.
internal fun canEndFromNotification(action: String, matches: Boolean, phase: Phase?, busy: Boolean): Boolean =
    matches && !busy && when (action) {
        IncomingNotifications.DECLINE -> phase == Phase.Incoming
        IncomingNotifications.END -> phase == Phase.Outgoing || phase == Phase.Active
        else -> false
    }

internal fun callServiceTypes(sdk: Int, listening: Boolean, microphone: Boolean): Int {
    var types = 0
    if (listening && sdk >= 34) types = ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE
    if (microphone && sdk >= 30) types = types or ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE
    return types
}

private const val RESTORE_LISTENER = "app.shenzhen.messenger.RESTORE_LISTENER"

internal fun backgroundMessagesEnabled(context: Context): Boolean =
    Notifications.preferences(context).getBoolean(Notifications.BACKGROUND_ON, false) && Notifications.allowed(context)

internal fun shouldRestoreListener(action: String?, enabled: Boolean, previous: Boolean, allowed: Boolean,
                                   messages: Boolean = false): Boolean =
    (action == Intent.ACTION_MY_PACKAGE_REPLACED || action == Intent.ACTION_BOOT_COMPLETED) &&
        ((enabled && previous && allowed) || messages)

// Like Telegram's AppStartReceiver, restore the user's listener from the
// system broadcast. Never open the launcher, start capture or request access.
class CallListenerReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (BuildConfig.UPDATE_TEST || context.getSystemService(UserManager::class.java)?.isUserUnlocked != true) return
        if (BackgroundCalls.visible) return // onPause will handle the next handoff.
        val messages = backgroundMessagesEnabled(context)
        if (!shouldRestoreListener(intent.action, backgroundCallsEnabled(context),
                IncomingNotifications.previouslyStarted(context), IncomingNotifications.canNotify(context), messages)) return
        try {
            context.startForegroundService(Intent(context, CallService::class.java).setAction(RESTORE_LISTENER))
        } catch (e: IllegalStateException) {
            IncomingNotifications.stopped(context, backgroundCallsEnabled(context))
            if (BuildConfig.DEBUG) Log.w("SZChat.Calls", "Android deferred the listener until the next launch")
        } catch (e: SecurityException) {
            IncomingNotifications.stopped(context, backgroundCallsEnabled(context))
            if (BuildConfig.DEBUG) Log.w("SZChat.Calls", "Android blocked the listener")
        }
    }
}

// Main thread only. The launcher, lock-screen UI and service share one account and
// one call_poll stream. Recreating an activity never reconstructs microphone consent.
internal object BackgroundCalls {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private lateinit var app: Application
    private val resumed = mutableSetOf<Activity>()
    val visible get() = resumed.isNotEmpty()
    private var receiveCalls = false
    private var receiveMessages = false
    private val monitor get() = receiveCalls || receiveMessages
    // Keep a strong reference. SharedPreferences stores listeners weakly.
    private val preferences = android.content.SharedPreferences.OnSharedPreferenceChangeListener { _, key ->
        if (key == Notifications.BACKGROUND_ON || key == null) {
            receiveMessages = backgroundMessagesEnabled(app)
            refresh()
        }
    }
    private var microphone = false
    private var starting = false
    private var reconnect: Job? = null
    private var service: CallService? = null
    private var key: CallKey? = null
    private var token by mutableStateOf<String?>(null)
    private var ringingToken: String? = null
    private var awake: android.os.PowerManager.WakeLock? = null
    var client by mutableStateOf<DirectCalls?>(null)
        private set

    fun attach(context: Context) {
        if (::app.isInitialized) return
        app = context.applicationContext as Application
        Notifications.preferences(app).registerOnSharedPreferenceChangeListener(preferences)
        IncomingNotifications.cancel(app) // Retire any notification left by a killed process.
        scope.launch {
            var session: Job? = null
            combine(FriendsHost.ready, FriendsHost.list) { ready, list ->
                if (ready && SZFriends.role() == "standalone" && "calls.direct" in FriendsHost.helperCapabilities())
                    list?.optJSONObject("footer")?.string("friends_id")?.takeIf { it.isNotBlank() }
                else null
            }.distinctUntilChanged().collect { id ->
                val old = client
                if (old != null && monitor && service != null && (id != null || !FriendsHost.ready.value)) {
                    awaitAccount()
                }
                client = null
                old?.shutdown()
                session?.cancelAndJoin()
                if (id != null) {
                    reconnect?.cancel()
                    reconnect = null
                    val job = SupervisorJob(coroutineContext.job)
                    session = job
                    val owner = CoroutineScope(job + Dispatchers.Main.immediate)
                    val calls = DirectCalls(app, id, owner)
                    client = calls
                    calls.setForeground(resumed.isNotEmpty())
                    owner.launch { calls.poll() }
                }
                refresh()
            }
        }
    }

    fun setForeground(owner: Activity, value: Boolean) {
        val leaving = !value && resumed.remove(owner) && resumed.isEmpty()
        if (value) {
            resumed.add(owner)
            IncomingNotifications.cancelStopped(owner)
        }
        // onPause is the last visible handoff. Keep a pending incoming
        // invitation alive until the service accepts responsibility.
        if (leaving) refresh(leaving = true)
        client?.setForeground(resumed.isNotEmpty())
        if (!leaving) refresh()
    }

    fun reconcile(context: Context) {
        attach(context)
        receiveCalls = backgroundCallsEnabled(app) && IncomingNotifications.canNotify(app)
        receiveMessages = backgroundMessagesEnabled(app)
        if (!monitor) {
            reconnect?.cancel()
            reconnect = null
        }
        PushWake.retry(app)
        // The user may press Home before the first account snapshot arrives.
        // Keep the handoff possible until the reconnect timer expires.
        if (monitor && client == null && reconnect == null && !FriendsHost.ready.value) awaitAccount()
        refresh()
    }

    fun startMicrophone(context: Context) {
        if (resumed.isEmpty() || client?.busy != true ||
            context.checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) return
        microphone = true
        refresh()
    }

    fun matches(token: String): Boolean =
        token == this.token && key != null && client?.call?.key == key

    fun missed(call: DirectCall) {
        if (::app.isInitialized && key == call.key) {
            refresh()
            IncomingNotifications.missed(app, call)
        }
    }

    private val listening get() = monitor && (client != null || reconnect != null)

    // A transient helper restart must not strand a background listener. Stop
    // advertising reachability if it never returns a call-capable identity.
    private fun awaitAccount() {
        reconnect?.cancel()
        reconnect = scope.launch {
            // A phone that has just started can take a minute to open the account.
            delay(90_000)
            reconnect = null
            if (client == null && resumed.isEmpty()) IncomingNotifications.stopped(app, receiveCalls)
            refresh()
        }
    }

    // DirectCalls reports changes directly. Notification cleanup must also run when
    // Compose is paused or Android restarted the service without a window.
    private fun updateMesh() {
        MeshRelay.availability(resumed.isNotEmpty(), service != null && listening,
            client?.call != null || client?.busy == true)
    }

    fun refresh(leaving: Boolean = false) {
        if (!::app.isInitialized) return
        updateMesh()
        val calls = client
        val call = calls?.call
        if ((call == null || call.phase == Phase.Incoming) && calls?.busy != true) microphone = false
        // The phone may ring or carry a call with its screen off. Only its sound would otherwise keep it running.
        if (call != null || calls?.busy == true) {
            if (awake == null) awake = PushWake.awake(app)
        } else {
            awake?.release()
            awake = null
        }
        PushWake.update(app, calls?.account)
        if (key != call?.key) {
            key = call?.key
            token = key?.let { UUID.randomUUID().toString() }
        }
        val alert = call?.takeUnless { it.phase == Phase.Incoming &&
            (calls?.busy == true || calls?.permission != null || (!receiveCalls && resumed.isEmpty()) || !IncomingNotifications.canNotify(app)) }
        val alertToken = token.takeIf { alert != null }
        val ringToken = alertToken.takeIf { alert?.phase == Phase.Incoming }
        if (ringingToken != ringToken) {
            if (ringingToken != null) IncomingNotifications.cancel(app)
            ringingToken = ringToken?.takeIf {
                IncomingNotifications.show(app, it, requireNotNull(alert), fullScreen = resumed.isEmpty())
            }
        }
        val ongoing = alert?.takeUnless { it.phase == Phase.Incoming }
        val current = service
        // A resumed activity already keeps polling alive. Only promote for
        // direct reachability off screen or a real call.
        if (!needsService) {
            current?.let { detach(it); it.finish() }
        } else if (current != null) {
            if (!current.promote(listening, microphone, alertToken.takeIf { ongoing != null },
                    ongoing, calls?.startedAt, receiveCalls, receiveMessages)) {
                // A while-in-use grant can be lost between an answer tap and Android's
                // service callback. Preserve the listener without claiming microphone access.
                microphone = false
                if (!listening || !current.promote(true, false, null, null, null, receiveCalls, receiveMessages)) {
                    detach(current)
                    current.finish()
                    return
                }
            }
            calls?.let { current.applyAvailability(it, listening && receiveCalls, microphone) }
        } else if (!starting && (leaving || resumed.isNotEmpty())) {
            starting = true
            try {
                app.startForegroundService(Intent(app, CallService::class.java))
                if (leaving && receiveCalls) calls?.setListening(true)
            } catch (e: Exception) {
                starting = false
                microphone = false
                if (BuildConfig.DEBUG) Log.w("SZChat.Calls", "Call service unavailable")
            }
        }
    }

    /** A push arrived. Android lets the app start this service for a moment after it. */
    fun wake(context: Context) {
        if (visible || service != null || starting) return
        starting = true
        try {
            context.startForegroundService(Intent(context, CallService::class.java).setAction(RESTORE_LISTENER))
        } catch (e: Exception) {
            starting = false
            if (BuildConfig.DEBUG) Log.w("SZChat.Calls", "Android refused the listener after a push", e)
        }
    }

    /** A service that could not come to the foreground is gone. The next start must not wait for it. */
    fun refused(context: Context) {
        starting = false
        if (resumed.isEmpty()) IncomingNotifications.stopped(context, backgroundCallsEnabled(context))
    }

    private val needsService get() = microphone ||
        (listening && (resumed.isEmpty() || client?.call != null || client?.busy == true))

    fun command(sender: CallService, intent: Intent?): Boolean {
        val action = intent?.action.orEmpty()
        if (action == IncomingNotifications.DECLINE || action == IncomingNotifications.END) {
            val current = client
            val fresh = matches(intent?.getStringExtra(IncomingNotifications.TOKEN).orEmpty())
            if (current != null && canEndFromNotification(action, fresh, current.call?.phase,
                    current.busy || current.permission != null)) {
                current.end()
            }
            return service === sender
        }
        starting = false
        val restore = intent == null || action == RESTORE_LISTENER
        if (restore) {
            // Android can deliver the restart while the launcher is attaching.
            // Recheck permission and preferences after the receiver returns.
            if (BuildConfig.UPDATE_TEST) return service === sender
            receiveCalls = backgroundCallsEnabled(sender) && IncomingNotifications.canNotify(sender) &&
                IncomingNotifications.previouslyStarted(sender)
            receiveMessages = backgroundMessagesEnabled(sender)
            if (!monitor) return service === sender
            if (client == null) awaitAccount()
            attach(sender)
        }
        if (!::app.isInitialized || !needsService) {
            client?.setListening(false)
            return false
        }
        service = sender
        refresh()
        if (service !== sender) return false
        Notifications.cancelRestarted(sender)
        IncomingNotifications.cancelStopped(sender)
        Notifications.hostService(sender, true)
        HomeService.Presence.callService(true)
        if (restore && reconnect != null) FriendsHost.startForCallService()
        return true
    }

    fun detach(sender: CallService) {
        if (service !== sender) return
        service = null
        updateMesh()
        Notifications.hostService(sender, false)
        HomeService.Presence.callService(false)
        client?.setListening(false)
        client?.setMicrophoneService(false)
    }
}

class CallService : Service() {
    private data class Status(
        val listening: Boolean, val microphone: Boolean, val token: String?, val phase: Phase?,
        val name: String?, val hostName: String?, val group: Boolean, val startedAt: Long?, val connecting: Boolean,
        val calls: Boolean, val messages: Boolean,
    )
    private var status: Status? = null
    private var owner: DirectCalls? = null
    private var listenerEnabled = false
    private var microphoneEnabled = false

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        // A package replacement or onPause may race onResume. Android
        // still requires promotion even when the activity has already
        // taken over by the time this start request reaches us. Deferred
        // display keeps the short handoff out of the notification shade.
        // Decline/End are ordinary service intents and need no promotion.
        if (status == null && (intent?.action == null || intent.action == RESTORE_LISTENER)) {
            if (!promote(true, false, null, null, null,
                    backgroundCallsEnabled(this), backgroundMessagesEnabled(this))) {
                BackgroundCalls.refused(this)
                stopSelf(startId)
                return START_NOT_STICKY
            }
        }
        if (!BackgroundCalls.command(this, intent)) {
            if (stopSelfResult(startId)) removeStatus()
            return START_NOT_STICKY
        }
        return if (status?.listening == true) START_STICKY else START_NOT_STICKY
    }

    internal fun promote(
        listening: Boolean, microphone: Boolean, token: String?, call: DirectCall?,
        startedAt: Long?, calls: Boolean, messages: Boolean,
    ): Boolean {
        val connecting = BackgroundCalls.client == null || (microphone && token == null)
        val next = Status(listening, microphone, token, call?.phase, call?.name, call?.hostName,
            call?.key?.conference == true, startedAt, connecting, calls, messages)
        val previous = status
        if (previous == next) return true
        val types = callServiceTypes(Build.VERSION.SDK_INT, listening, microphone)
        return try {
            val notification = if (token == null || call == null) IncomingNotifications.ongoing(this, connecting, calls, messages)
                else IncomingNotifications.active(this, token, call, startedAt)
            if (previous == null || previous.listening != listening || previous.microphone != microphone) {
                startForeground(IncomingNotifications.SERVICE_ID, notification, types)
            } else {
                // The background listener must remain foreground. Restarting it from a
                // background callback can be refused by Android, leaving calls unreachable.
                IncomingNotifications.updateStatus(this, notification)
            }
            status = next
            true
        } catch (e: Exception) {
            if (BuildConfig.DEBUG) Log.w("SZChat.Calls", "Cannot promote call service")
            false
        }
    }

    internal fun applyAvailability(calls: DirectCalls, listening: Boolean, microphone: Boolean) {
        if (owner === calls && listenerEnabled == listening && microphoneEnabled == microphone) return
        owner = calls
        listenerEnabled = listening
        microphoneEnabled = microphone
        calls.setMicrophoneService(microphone)
        calls.setListening(listening)
    }

    private fun removeStatus() {
        if (status != null) stopForeground(STOP_FOREGROUND_REMOVE)
        status = null
        owner = null
    }

    internal fun finish() {
        removeStatus()
        stopSelf()
    }

    override fun onDestroy() {
        BackgroundCalls.detach(this)
        super.onDestroy()
    }
}
