package org.telegram.friends

import android.Manifest
import android.app.Activity
import android.app.Application
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import android.util.Log
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import app.shenzhen.friends.embed.SZFriends
import app.shenzhen.friends.home.HomeService
import app.shenzhen.friends.plugin.FriendsHost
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

// Main thread only. The launcher, lock-screen UI and service share one account and
// one call_poll stream. Recreating an activity never reconstructs microphone consent.
internal object BackgroundCalls {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private lateinit var app: Application
    private val resumed = mutableSetOf<Activity>()
    private var monitor = false
    private var microphone = false
    private var starting = false
    private var reconnect: Job? = null
    private var service: CallService? = null
    private var key: CallKey? = null
    private var token by mutableStateOf<String?>(null)
    private var ringing = false
    var client by mutableStateOf<DirectCalls?>(null)
        private set

    fun attach(context: Context) {
        if (::app.isInitialized) return
        app = context.applicationContext as Application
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
        if (value) resumed.add(owner) else resumed.remove(owner)
        client?.setForeground(resumed.isNotEmpty())
        if (value && monitor && service == null) refresh()
    }

    fun start(context: Context) {
        attach(context)
        monitor = backgroundCallsEnabled(app) && IncomingNotifications.canNotify(app)
        // The user may press Home before the first account snapshot arrives.
        // Start while the launcher is visible, bounded by the same reconnect timer.
        if (monitor && client == null && reconnect == null && !FriendsHost.ready.value) awaitAccount()
        refresh()
    }

    fun stop(context: Context) {
        attach(context)
        monitor = false
        reconnect?.cancel()
        reconnect = null
        refresh() // A call that was explicitly answered keeps its microphone until hangup.
    }

    fun startMicrophone(context: Context) {
        if (resumed.isEmpty() || client?.busy != true ||
            context.checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) return
        microphone = true
        refresh()
    }

    fun matches(token: String): Boolean =
        token == this.token && key != null && client?.call?.key == key

    private val listening get() = monitor && (client != null || reconnect != null)

    // A transient helper restart must not strand a background listener. Stop
    // advertising reachability if it never returns a call-capable identity.
    private fun awaitAccount() {
        reconnect?.cancel()
        reconnect = scope.launch {
            delay(20_000)
            reconnect = null
            refresh()
        }
    }

    // DirectCalls reports changes directly. Notification cleanup must also run when
    // Compose is paused or Android restarted the service without a window.
    fun refresh() {
        if (!::app.isInitialized) return
        val calls = client
        val call = calls?.call
        val incoming = call?.phase == Phase.Incoming
        val active = call != null && !incoming
        if (!active && calls?.busy != true) microphone = false
        if (ringing && (call?.key != key || !incoming || calls?.busy == true)) {
            IncomingNotifications.cancel(app)
            ringing = false
        }
        if (key != call?.key) {
            key = call?.key
            token = key?.let { UUID.randomUUID().toString() }
        }
        if (call != null && incoming && calls?.busy == false && !ringing) {
            ringing = true
            IncomingNotifications.show(app, requireNotNull(token), call.key.conference)
        }
        val current = service
        if (!listening && !microphone) {
            current?.let { detach(it); it.finish() }
        } else if (current != null) {
            if (!current.promote(listening, microphone, token.takeIf { active }, call?.key?.conference == true)) {
                // A while-in-use grant can be lost between an answer tap and Android's
                // service callback. Preserve the listener without claiming microphone access.
                microphone = false
                if (!listening || !current.promote(true, false, null, false)) {
                    detach(current)
                    current.finish()
                    return
                }
            }
            calls?.let { current.applyAvailability(it, listening, microphone) }
        } else if (!starting && resumed.isNotEmpty()) {
            starting = true
            try {
                app.startForegroundService(Intent(app, CallService::class.java))
            } catch (e: Exception) {
                starting = false
                microphone = false
                Log.w("SZChat.Calls", "Call service unavailable", e)
            }
        }
    }

    fun command(sender: CallService, intent: Intent?): Boolean {
        val action = intent?.action.orEmpty()
        if (action == IncomingNotifications.DECLINE || action == IncomingNotifications.END) {
            val current = client
            val fresh = matches(intent?.getStringExtra(IncomingNotifications.TOKEN).orEmpty())
            if (current != null && canEndFromNotification(action, fresh, current.call?.phase, current.busy)) {
                current.end()
            }
            return service === sender
        }
        starting = false
        if (intent == null && !::app.isInitialized) {
            // START_STICKY restores signaling only, never a session or recording.
            if (!backgroundCallsEnabled(sender) || !IncomingNotifications.canNotify(sender)) return false
            monitor = true
            awaitAccount()
            attach(sender)
        }
        if (!::app.isInitialized || (!listening && !microphone)) return false
        service = sender
        refresh()
        if (service !== sender) return false
        HomeService.Presence.callService(true)
        if (intent == null && reconnect != null) FriendsHost.startForCallService()
        return true
    }

    fun detach(sender: CallService) {
        if (service !== sender) return
        service = null
        HomeService.Presence.callService(false)
        client?.setListening(false)
        client?.setMicrophoneService(false)
    }
}

class CallService : Service() {
    private data class Status(
        val listening: Boolean, val microphone: Boolean, val token: String?, val connecting: Boolean,
    )
    private var status: Status? = null
    private var owner: DirectCalls? = null
    private var listenerEnabled = false
    private var microphoneEnabled = false

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (!BackgroundCalls.command(this, intent)) {
            stopSelf(startId)
            return START_NOT_STICKY
        }
        return if (status?.listening == true) START_STICKY else START_NOT_STICKY
    }

    internal fun promote(listening: Boolean, microphone: Boolean, token: String?, group: Boolean): Boolean {
        val connecting = BackgroundCalls.client == null || (microphone && token == null)
        val next = Status(listening, microphone, token, connecting)
        if (status == next) return true
        val types = callServiceTypes(Build.VERSION.SDK_INT, listening, microphone)
        return try {
            val notification = if (token == null) IncomingNotifications.ongoing(this, connecting)
                else IncomingNotifications.active(this, token, group)
            startForeground(IncomingNotifications.SERVICE_ID, notification, types)
            status = next
            true
        } catch (e: Exception) {
            Log.w("SZChat.Calls", "Cannot promote call service", e)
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

    internal fun finish() {
        stopForeground(STOP_FOREGROUND_REMOVE)
        stopSelf()
    }

    override fun onDestroy() {
        BackgroundCalls.detach(this)
        super.onDestroy()
    }
}
