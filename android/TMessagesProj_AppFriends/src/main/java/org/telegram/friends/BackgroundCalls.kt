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
import android.os.SystemClock
import android.os.UserManager
import android.util.Log
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import app.shenzhen.friends.embed.SZFriends
import app.shenzhen.friends.home.HomeService
import app.shenzhen.friends.nearby.BleEffort
import app.shenzhen.friends.plugin.FriendsHost
import app.shenzhen.friends.notify.Notifications
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.first
import org.json.JSONObject
import java.io.File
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
private const val MICROPHONE_STARTUP = "app.shenzhen.messenger.MICROPHONE_STARTUP"

/** After a restart of the phone or an update, for everybody who has used the app. */
internal fun shouldRestoreListener(action: String?, profile: Boolean): Boolean =
    profile && (action == Intent.ACTION_MY_PACKAGE_REPLACED || action == Intent.ACTION_BOOT_COMPLETED)

private fun hasProfile(context: Context) = File(context.noBackupFilesDir, "Friends/friends.sqlite").exists()

// Like Telegram's AppStartReceiver, restore the user's listener from the
// system broadcast. Never open the launcher, start capture or request access.
class CallListenerReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (BuildConfig.UPDATE_TEST || context.getSystemService(UserManager::class.java)?.isUserUnlocked != true) return
        if (BackgroundCalls.visible) return // onPause will handle the next handoff.
        if (!shouldRestoreListener(intent.action, hasProfile(context))) return
        if (Quiet.rests(context)) {
            BackgroundCalls.work(context) { Quiet.fetch(context) }
            return
        }
        try {
            context.startForegroundService(Intent(context, CallService::class.java).setAction(RESTORE_LISTENER))
        } catch (e: IllegalStateException) {
            IncomingNotifications.stopped(context)
            if (BuildConfig.DEBUG) Log.w("SZChat.Calls", "Android deferred the listener until the next launch")
        } catch (e: SecurityException) {
            IncomingNotifications.stopped(context)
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
    /** A call that could not ring is not taken. Messages always arrive, also with notifications off. */
    private var receiveCalls = false
    // Keep a strong reference. SharedPreferences stores listeners weakly.
    private val preferences = android.content.SharedPreferences.OnSharedPreferenceChangeListener { _, key ->
        if (key == Notifications.BACKGROUND_ON || key == null) stayReachable()
    }
    private var starting = false
    /** Off screen, the service is wanted: to stay connected, or while something is on its way. */
    private var serves = false
    private var settling: Job? = null
    private var foregroundChecks: Job? = null
    /** Not before: moving to another app and back lets go of nothing. */
    private var settleAt = 0L
    private var tasks = 0
    private lateinit var errand: Errand
    private var reconnect: Job? = null
    private var service: CallService? = null
    private data class MicrophoneStartup(val id: String, val calls: DirectCalls, val generation: Int)
    private data class MicrophoneAuthority(val service: CallService, val calls: DirectCalls, val generation: Int)
    private var microphoneStartup: MicrophoneStartup? = null
    private var microphoneAuthority: MicrophoneAuthority? = null
    private val startingService get() = starting || microphoneStartup != null
    private var key: CallKey? = null
    private var token by mutableStateOf<String?>(null)
    private var ringingToken: String? = null
    private var awake: android.os.PowerManager.WakeLock? = null
    var client by mutableStateOf<DirectCalls?>(null)
        private set

    fun attach(context: Context) {
        if (::app.isInitialized) return
        app = context.applicationContext as Application
        errand = Errand(app)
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
                if (old != null && service != null && (id != null || !FriendsHost.ready.value)) {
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
                    CallHistory.open(app, id)
                    val calls = DirectCalls(app, id, owner)
                    client = calls
                    calls.setForeground(resumed.isNotEmpty())
                    owner.launch { calls.poll() }
                    stayReachable()
                }
                refresh()
            }
        }
    }

    // Older versions had a switch for this, off by default. The library sleeps in the background while it is off.
    private fun stayReachable() {
        if (Notifications.preferences(app).getBoolean(Notifications.BACKGROUND_ON, false)) return
        scope.launch {
            try { FriendsHost.call("set_notifications", JSONObject().put("background", true)) }
            catch (e: CancellationException) { throw e }
            catch (e: Exception) { if (BuildConfig.DEBUG) Log.w("SZChat.Calls", "Reachability not saved") }
        }
    }

    fun setForeground(owner: Activity, value: Boolean) {
        val leaving = !value && resumed.remove(owner) && resumed.isEmpty()
        if (value) {
            resumed.add(owner)
            IncomingNotifications.cancelStopped(owner)
            settling?.cancel()
            // Ended while it is on screen, the app comes back only with its service.
            if (Quiet.always(app)) serves = true
            // A short interruption can end before the previous check wakes up.
            if (foregroundChecks?.isActive != true) foregroundChecks = Quiet.opened(app, scope)
        }
        // onPause is the last visible handoff. Keep a pending incoming
        // invitation alive until the service accepts responsibility.
        if (leaving) {
            foregroundChecks?.cancel()
            foregroundChecks = null
            // Decided now: a moment later Android would refuse the service.
            serves = !Quiet.rests(app)
            if (!serves) errand.start()
            settleAt = SystemClock.elapsedRealtime() + 10_000
            refresh(leaving = true)
        }
        client?.setForeground(resumed.isNotEmpty())
        if (!leaving) refresh() else settle()
    }

    fun reconcile(context: Context) {
        attach(context)
        receiveCalls = IncomingNotifications.canNotify(app)
        PushWake.retry(app)
        // The user may press Home before the first account snapshot arrives.
        // Keep the handoff possible until the reconnect timer expires.
        if (client == null && reconnect == null && !FriendsHost.ready.value) awaitAccount()
        refresh()
    }

    fun startMicrophone(context: Context, calls: DirectCalls, generation: Int) {
        if (resumed.isEmpty() || client !== calls ||
            context.checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) return
        if (!calls.requestMicrophoneService(generation)) return
        val current = service
        if (current != null) {
            microphoneAuthority = MicrophoneAuthority(current, calls, generation)
        } else {
            val startup = MicrophoneStartup(UUID.randomUUID().toString(), calls, generation)
            microphoneStartup = startup
            try {
                app.startForegroundService(Intent(app, CallService::class.java).putExtra(MICROPHONE_STARTUP, startup.id))
            } catch (e: Exception) {
                microphoneStartup = null
                calls.microphonePromotionFailed(generation)
                if (BuildConfig.DEBUG) Log.w("SZChat.Calls", "Call service unavailable")
            }
        }
        refresh()
    }

    fun matches(token: String): Boolean =
        token == this.token && key != null && client?.call?.key == key

    fun presentCallFailure(owner: DirectCalls, call: CallKey, reason: String): Boolean =
        client === owner && resumed.any { it is IncomingCallActivity && it.presentFailure(owner, call, reason) }

    fun missed(call: DirectCall) {
        CallHistory.missed(call)
        if (::app.isInitialized && key == call.key) {
            refresh()
            IncomingNotifications.missed(app, call)
        }
    }

    private val listening get() = client != null || reconnect != null

    // A transient helper restart must not strand a background listener. Stop
    // advertising reachability if it never returns a call-capable identity.
    private fun awaitAccount() {
        reconnect?.cancel()
        reconnect = scope.launch {
            // A phone that has just started can take a minute to open the account.
            delay(90_000)
            reconnect = null
            if (client == null && resumed.isEmpty() && !Quiet.rests(app)) IncomingNotifications.stopped(app)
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
        val micRequest = calls?.requestedMicrophone
        if (micRequest != null &&
            app.checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) {
            calls?.microphonePromotionFailed(micRequest)
        }
        val generation = calls?.requestedMicrophone
        microphoneStartup?.let { if (it.calls !== calls || it.generation != generation) microphoneStartup = null }
        val call = calls?.call
        BleEffort.hold("call", call != null || calls?.busy == true)
        // The phone may ring or carry a call with its screen off. Only its sound would otherwise keep it running.
        if (call != null || calls?.busy == true) {
            if (awake == null) awake = PushWake.awake(app)
        } else {
            awake?.release()
            awake = null
        }
        PushWake.update(app, calls?.account)
        ConnectionCheck.update(app, checks)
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
        val microphone = authorizedMicrophone(current, calls)
        // A resumed activity already keeps polling alive. Only promote for
        // direct reachability off screen or a real call.
        if (!needsService) {
            current?.let { detach(it); it.finish() }
            if (leaving || resumed.isEmpty() && settling?.isActive == true) calls?.setListening(receiveCalls)
        } else if (current != null) {
            if (!current.promote(listening, microphone != null, alertToken.takeIf { ongoing != null },
                    ongoing, calls?.startedAt, receiveCalls)) {
                // A while-in-use grant can be lost between an answer tap and Android's
                // service callback. Preserve the listener without claiming microphone access.
                val kept = listening && current.promote(true, false, null, null, null, receiveCalls)
                if (microphone != null) {
                    microphoneAuthority = null
                    calls?.microphonePromotionFailed(microphone)
                }
                if (service !== current) return
                if (!kept) {
                    detach(current)
                    current.finish()
                    return
                }
            }
            val promoted = microphone?.takeIf { it == calls?.requestedMicrophone }
            calls?.let { current.applyAvailability(it, listening && receiveCalls, promoted) }
        } else if (!startingService && (leaving || resumed.isNotEmpty())) {
            starting = true
            try {
                app.startForegroundService(Intent(app, CallService::class.java))
                if (leaving && receiveCalls) calls?.setListening(true)
            } catch (e: Exception) {
                starting = false
                if (BuildConfig.DEBUG) Log.w("SZChat.Calls", "Call service unavailable")
            }
        }
    }

    private fun authorizedMicrophone(current: CallService?, calls: DirectCalls?): Int? {
        val authority = microphoneAuthority ?: return null
        val generation = calls?.requestedMicrophone
        if (authority.service === current && authority.calls === calls && authority.generation == generation) return generation
        microphoneAuthority = null
        return null
    }

    /** A push arrived. Android lets the app start this service for a moment after it. */
    fun wake(context: Context) {
        if (visible || service != null || startingService) return
        if (Quiet.rests(context)) work(context) else startService(context)
    }

    private fun startService(context: Context): Boolean {
        starting = true
        serves = true
        return try {
            context.startForegroundService(Intent(context, CallService::class.java).setAction(RESTORE_LISTENER))
            true
        } catch (e: Exception) {
            starting = false
            serves = false
            if (BuildConfig.DEBUG) Log.w("SZChat.Calls", "Android refused the listener", e)
            false
        }
    }

    /** Off screen, the app has something to do: it runs until that is done and nothing else goes on. */
    fun work(context: Context, task: (suspend () -> Unit)? = null) {
        attach(context)
        if (visible) return
        if (service == null && !startingService) {
            serves = false
            errand.start()
            receiveCalls = IncomingNotifications.canNotify(app)
            if (client == null) FriendsHost.startForCallService()
        }
        if (task != null) {
            tasks++
            val lock = PushWake.awake(app, 30_000)
            scope.launch {
                try {
                    withTimeoutOrNull(28_000) {
                        FriendsHost.ready.first { it }
                        task()
                    }
                } catch (e: CancellationException) {
                    throw e
                } catch (e: Exception) {
                    if (BuildConfig.DEBUG) Log.w("SZChat.Calls", "Background work failed", e)
                } finally {
                    tasks--
                    if (lock.isHeld) lock.release()
                }
            }
        }
        settle()
        refresh()
    }

    /** A VPN went or came while the app was at rest, or the Internet is back. */
    fun networkTurned(context: Context, done: () -> Unit) {
        work(context) { Quiet.fetch(context) }
        if (Quiet.tries(context)) testing(context) { Quiet.attempt(context) }
        if (PushWake.due(context)) testing(context) { PushWake.attempt(context) }
        scope.launch {
            delay(5_000) // Until the errand has taken over.
            done()
            Quiet.watch(context)
        }
    }

    /** Whether pushes get through takes longer to tell than fetching. */
    fun testing(context: Context, task: suspend () -> Unit): Job {
        attach(context)
        tasks++
        val lock = PushWake.awake(app, 100_000)
        return scope.launch {
            try {
                withTimeoutOrNull(95_000) {
                    FriendsHost.ready.first { it }
                    task()
                }
            } finally {
                tasks--
                // It may have found that no push gets through any more.
                ConnectionCheck.update(app, checks)
                if (lock.isHeld) lock.release()
            }
        }
    }

    /** The person turned "Stay connected" on or off, on screen. */
    fun stay(context: Context, value: Boolean) {
        Quiet.setAlways(context, value)
        serves = value
        refresh()
    }

    /** A push is being handled: the app stays until it is. */
    fun hold() { tasks++ }
    fun release() { tasks-- }

    /**
     * Off screen: until everything that goes on is done and the app can rest. Then neither the service nor a job runs,
     * and Android may stop the app until the next push.
     */
    private fun settle() {
        if (settling?.isActive == true || resumed.isNotEmpty()) return
        val began = SystemClock.elapsedRealtime()
        val job = scope.launch(start = CoroutineStart.LAZY) {
            var tried = false
            var done = false
            while (resumed.isEmpty() && !done) {
                val age = SystemClock.elapsedRealtime() - began
                val calls = client
                if (!Quiet.rests(app)) {
                    // Refused when nothing but a check started the app: what it was started for still gets done.
                    if (service == null && !startingService && !startService(app) && tasks == 0 && calls?.call == null &&
                        (calls != null || age > 30_000)) break
                    refresh()
                    if (calls != null && Quiet.askDue(app)) ask(rest = false, push = true)
                    delay(if (age < 180_000) 5_000 else 60_000)
                    continue
                }
                // A failed cold start has no call client to report rest. Don't keep the job alive forever.
                if (calls == null && tasks == 0 && service == null && !startingService && age >= 90_000) break
                val free = tasks == 0 && calls != null && calls.call == null && !calls.busy &&
                    calls.requestedMicrophone == null
                // No need to keep a settled phone connected just in case the person switches back.
                val ready = SystemClock.elapsedRealtime() >= settleAt ||
                    age >= 3_000 && app.getSystemService(android.os.PowerManager::class.java)?.isInteractive == false
                val state = if (calls == null) null else ask(rest = free && ready)
                when {
                    state?.rests == true && tasks == 0 -> done = true
                    // What it ran for is done, or a push came at last.
                    service != null && state?.moving == false && tasks == 0 && calls?.call == null &&
                        calls?.requestedMicrophone == null -> {
                        errand.start()
                        serves = false
                        refresh()
                    }
                    // Android allows it only this soon after leaving, or after a push.
                    service == null && !startingService && !tried && state?.moving == true && calls?.call == null && age > 2_500 -> {
                        tried = true
                        startService(app)
                    }
                    // Nothing more can be done from here, as without the Internet. The next check tries again.
                    service == null && free && state?.moving != true && age > 60_000 -> break
                }
                if (!done) delay(when {
                    age < 30_000 -> 1_000
                    else -> 5_000
                })
            }
            if (Quiet.rests(app) && resumed.isEmpty()) {
                serves = false
                Quiet.watch(app)
                if (done) Quiet.rested(app)
            }
        }
        settling = job
        job.invokeOnCompletion { scope.launch { settled(job) } }
        job.start()
    }

    private suspend fun ask(rest: Boolean, push: Boolean = false): Quiet.State? = try {
        Quiet.ask(app, rest, push)
    } catch (e: CancellationException) {
        throw e
    } catch (e: Exception) {
        null
    }

    private fun settled(job: Job) {
        if (settling !== job) return
        settling = null
        errand.end()
        if (service == null && resumed.isEmpty() && client?.call == null) client?.setListening(false)
        refresh()
        // Left again while the last round was ending.
        if (resumed.isEmpty() && service != null) settle()
    }

    internal fun errandStarted(job: ErrandJob, params: android.app.job.JobParameters) =
        ::errand.isInitialized && errand.started(job, params)
    internal fun errandStopped() { if (::errand.isInitialized) errand.stopped() }

    /** A service that could not come to the foreground is gone. The next start must not wait for it. */
    fun refused(context: Context, intent: Intent?) {
        if (intent?.hasExtra(MICROPHONE_STARTUP) == true) {
            val startup = takeMicrophoneStartup(intent) ?: return
            startup.calls.microphonePromotionFailed(startup.generation)
        } else {
            starting = false
        }
        if (microphoneStartup == null && resumed.isEmpty() && !Quiet.rests(context)) IncomingNotifications.stopped(context)
    }

    private fun takeMicrophoneStartup(intent: Intent?): MicrophoneStartup? {
        val startup = microphoneStartup ?: return null
        if (intent?.getStringExtra(MICROPHONE_STARTUP) != startup.id) return null
        microphoneStartup = null
        return startup
    }

    // A call needs none while it rings: it has its own notification, and answering opens a window.
    private val needsService get() = client?.requestedMicrophone != null || (listening && (serves && (resumed.isEmpty() || Quiet.always(app)) ||
        client?.call?.let { it.phase != Phase.Incoming } == true ||
        client?.busy == true))

    /** Always: a push may be missed on any phone, and the alarm outlives the app if Android ends it, also in a transfer. */
    val checks get() = true
    val serving get() = service != null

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
        if (intent?.hasExtra(MICROPHONE_STARTUP) == true) {
            val startup = takeMicrophoneStartup(intent) ?: return service === sender
            if (startup.calls !== client || startup.calls.requestedMicrophone != startup.generation) return service === sender
            microphoneAuthority = MicrophoneAuthority(sender, startup.calls, startup.generation)
        } else {
            // A listener may start while a tagged microphone request is pending. It signals only.
            starting = false
        }
        val restore = intent == null || action == RESTORE_LISTENER
        if (restore) {
            if (!Quiet.rests(sender)) serves = true
            // Android can deliver the restart while the launcher is attaching.
            // Recheck the permission after the receiver returns.
            if (BuildConfig.UPDATE_TEST) return service === sender
            receiveCalls = IncomingNotifications.canNotify(sender)
            if (client == null) awaitAccount()
            attach(sender)
        }
        if (!::app.isInitialized || !needsService) {
            if (microphoneAuthority?.service === sender) microphoneAuthority = null
            stopListening()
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
        settle()
        return true
    }

    fun detach(sender: CallService) {
        if (service !== sender) return
        service = null
        if (microphoneAuthority?.service === sender) microphoneAuthority = null
        ConnectionCheck.update(app, checks)
        updateMesh()
        Notifications.hostService(sender, false)
        HomeService.Presence.callService(false)
        stopListening()
        client?.setMicrophoneService(null)
    }

    /** A call that rings goes on without the service, also when its screen is left. Then [settled] does this. */
    private fun stopListening() {
        if (client?.call?.phase != Phase.Incoming) client?.setListening(false)
    }
}

class CallService : Service() {
    private data class Status(
        val listening: Boolean, val microphone: Boolean, val token: String?, val phase: Phase?,
        val name: String?, val hostName: String?, val group: Boolean, val startedAt: Long?, val connecting: Boolean,
        val calls: Boolean, val transfer: Boolean,
    )
    private var status: Status? = null
    /** The person wiped the notification away. */
    private var wiped = false
    private var owner: DirectCalls? = null
    private var listenerEnabled = false
    private var microphoneGeneration: Int? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        // A package replacement or onPause may race onResume. Android
        // still requires promotion even when the activity has already
        // taken over by the time this start request reaches us. Deferred
        // display keeps the short handoff out of the notification shade.
        // Decline/End are ordinary service intents and need no promotion.
        if (status == null && (intent?.action == null || intent.action == RESTORE_LISTENER)) {
            if (!promote(true, false, null, null, null, IncomingNotifications.canNotify(this))) {
                BackgroundCalls.refused(this, intent)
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
        startedAt: Long?, calls: Boolean,
    ): Boolean {
        val connecting = microphone && token == null
        val next = Status(listening, microphone, token, call?.phase, call?.name, call?.hostName,
            call?.key?.conference == true, startedAt, connecting, calls, Quiet.rests(this))
        val previous = status
        if (previous == next) return true
        val types = callServiceTypes(Build.VERSION.SDK_INT, listening, microphone)
        return try {
            val notification = if (token == null || call == null) IncomingNotifications.ongoing(this, connecting, calls, transfer = next.transfer)
                else IncomingNotifications.active(this, token, call, startedAt)
            if (previous == null || previous.listening != listening || previous.microphone != microphone) {
                startForeground(IncomingNotifications.SERVICE_ID, notification, types)
            } else {
                if (previous.token == null && !next.transfer && !IncomingNotifications.showsStatus(this)) wiped = true
                // The background listener must remain foreground. Restarting it from a
                // background callback can be refused by Android, leaving calls unreachable.
                if (token != null || previous.token != null || !wiped) IncomingNotifications.updateStatus(this, notification)
            }
            status = next
            true
        } catch (e: Exception) {
            if (BuildConfig.DEBUG) Log.w("SZChat.Calls", "Cannot promote call service")
            false
        }
    }

    internal fun applyAvailability(calls: DirectCalls, listening: Boolean, generation: Int?) {
        if (owner === calls && listenerEnabled == listening && microphoneGeneration == generation) return
        owner = calls
        listenerEnabled = listening
        microphoneGeneration = generation
        calls.setMicrophoneService(generation)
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
