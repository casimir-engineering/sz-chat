package org.telegram.friends

import android.annotation.SuppressLint
import android.app.AppOpsManager
import android.app.job.JobInfo
import android.app.job.JobParameters
import android.app.job.JobScheduler
import android.app.job.JobService
import android.content.ComponentName
import android.content.Context
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.os.Build
import android.os.PowerManager
import android.os.Process
import android.util.Log
import androidx.core.content.edit
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull
import org.json.JSONObject
import java.time.Instant
import java.util.UUID

private const val CAPABILITY = "push.rest.v1"
private const val MINUTE = 60_000L
private const val DAY = 24 * 60 * MINUTE
/** A push that gets through takes a second or two. */
private const val ARRIVES = 20_000L

/**
 * The app stops between pushes, like Telegram and Signal: no service, and no notification that it runs. A push starts
 * it for a message or a call. [ConnectionCheck] looks now and then for what a push may have missed.
 *
 * Where no push arrives, only those looks are left. Who doesn't want to wait can keep it connected. Main thread only.
 */
internal object Quiet {
    class State(val moving: Boolean, val rests: Boolean, val asked: Boolean)

    /** Asked for a push that did not come, the app asks again, rarer each time. */
    private val AGAIN = longArrayOf(2 * MINUTE, 15 * MINUTE, 60 * MINUTE, 6 * 60 * MINUTE, DAY)

    private fun prefs(context: Context) = context.getSharedPreferences("quiet", Context.MODE_PRIVATE)
    private fun now() = System.currentTimeMillis()
    // A clock that was set back must not keep a state for years.
    private fun since(at: Long) = (now() - at).let { if (it < 0) Long.MAX_VALUE else it }

    /** The person wants the app connected all the time. */
    fun always(context: Context) = prefs(context).getBoolean("always", false)
    fun setAlways(context: Context, value: Boolean) = prefs(context).edit { putBoolean("always", value) }

    /** This phone has an address for pushes, and the library can rest. */
    fun possible(context: Context) = PushWake.active(context) && helperCanRest(context)

    private fun helperCanRest(context: Context): Boolean {
        val known = FriendsHost.helperCapabilities()
        if (known.isNotEmpty()) (CAPABILITY in known).let {
            if (it != prefs(context).getBoolean("able", false)) prefs(context).edit { putBoolean("able", it) }
        }
        return prefs(context).getBoolean("able", false)
    }

    /** A push has reached this phone, now or with an earlier version. */
    fun proven(context: Context) = prefs(context).getLong("came", 0) > 0 || PushWake.reached(context)

    /** Pushes used to arrive, but don't get through at the moment. */
    fun lost(context: Context) = prefs(context).getLong("lost", 0) > 0

    /**
     * Off screen, the app stops between pushes, also where none arrives: people don't accept a notification that stays.
     * It stays connected with its service only for who asked for that.
     */
    fun rests(context: Context) = !always(context)

    /** Time to ask the host for a push, to learn whether one arrives here. */
    fun askDue(context: Context) = possible(context) && (!proven(context) || lost(context)) && prefs(context).run {
        since(getLong("asked", 0)) >= getInt("asks", 0).let { if (it == 0) 0 else AGAIN[minOf(it, AGAIN.size) - 1] }
            // They may be back soon.
            .let { if (lost(context)) minOf(it, 30 * MINUTE) else it }
    }

    /** Only the looks bring messages here: no push arrives, and the person didn't choose to stay connected. */
    fun silent(context: Context) = rests(context) && unreached(context)

    /** No push arrives here: messages wait for the next look, and a call doesn't ring. */
    private fun unreached(context: Context): Boolean {
        if (lost(context) || !PushWake.supported(context)) return true
        val prefs = prefs(context)
        // The first request for an address can fail while the phone is only just online.
        val addressed = PushWake.hasAddress(context)
        if (addressed) { if (prefs.contains("none")) prefs.edit { remove("none") } }
        else {
            // Never had an address in all this time: known at the first look, also right after an update.
            val installed = runCatching { context.packageManager.getPackageInfo(context.packageName, 0).firstInstallTime }.getOrNull()
            if (!proven(context) && installed != null && since(installed) > 10 * MINUTE) return true
            if (PushWake.missing && !prefs.contains("none")) prefs.edit { putLong("none", now()) }
        }
        if (prefs.contains("none")) return since(prefs.getLong("none", 0)) > MINUTE
        return addressed && helperCanRest(context) && !proven(context) &&
            prefs.getInt("asks", 0) >= 3 && since(prefs.getLong("asked", 0)) > MINUTE
    }

    /** Messages waited here until the person opened the app, or no push arrives: the settings show what may help. */
    fun held(context: Context) = prefs(context).getBoolean("held", false) || unreached(context)

    /** What the person can count on while the app is closed. */
    enum class Standing { CONNECTED, PROMPT, TRYING, ABSENT, OFF, UNREACHED, HELD, LOST }

    fun standing(context: Context): Standing = when {
        always(context) -> Standing.CONNECTED
        PushWake.without(context) != null -> when (requireNotNull(PushWake.without(context))) {
            PushWake.Without.ABSENT -> Standing.ABSENT
            PushWake.Without.OFF -> Standing.OFF
            PushWake.Without.UNREACHED -> Standing.UNREACHED
        }
        lost(context) -> Standing.LOST
        prefs(context).getBoolean("held", false) -> Standing.HELD
        !possible(context) -> Standing.TRYING
        proven(context) -> Standing.PROMPT
        unreached(context) -> Standing.HELD
        else -> Standing.TRYING
    }

    /** Told once, when nothing suggests that it changes by itself. */
    fun wasTold(context: Context) = prefs(context).getBoolean("told", false)
    fun tell(context: Context) = !wasTold(context) &&
        standing(context) in setOf(Standing.ABSENT, Standing.OFF, Standing.UNREACHED, Standing.HELD)
    fun told(context: Context) = prefs(context).edit { putBoolean("told", true) }

    private var testing = false
    private val arrivals = MutableStateFlow(0L)
    private fun doubts(context: Context) = prefs(context).contains("doubt")

    /**
     * Do pushes still get through? Asked when the network changed, when a message was found that no push announced, and
     * otherwise a few times a day. False if nothing could be learned, as the host was out of reach too.
     */
    private suspend fun test(context: Context): Boolean {
        if (testing) return false
        if (!possible(context) || !proven(context) || always(context)) return true
        testing = true
        try {
            // Asked anew, as the network may be a better one.
            if (lost(context)) {
                PushWake.retry(context, again = true)
                return requested(context)
            }
            repeat(2) {
                val before = arrivals.value
                if (!requested(context)) return false
                // Capture before asking: a push may arrive before the helper's reply.
                if (withTimeoutOrNull(ARRIVES) { arrivals.first { it != before } } != null ||
                    arrivals.value != before) return true
            }
            // One check alone may have hit a bad moment.
            if (!doubts(context)) {
                prefs(context).edit { putLong("doubt", now()) }
                log("no push came")
            } else {
                prefs(context).edit { putLong("lost", now()); remove("doubt"); putInt("asks", 1) }
                log("pushes don't get through")
                // Google or the host may have dropped this phone's address.
                PushWake.retry(context, again = true)
            }
            return true
        } finally {
            testing = false
        }
    }

    /** Just woken or on another network, the library needs a moment to reach the host again. */
    private suspend fun requested(context: Context): Boolean {
        repeat(12) { attempt ->
            if (attempt > 0) delay(2_000)
            if (runCatching { ask(context, rest = false, push = true).asked }
                    .onFailure { if (it is CancellationException && it !is TimeoutCancellationException) throw it }
                    .getOrDefault(false)) return true
        }
        return false
    }

    /** No sign of a push for hours, though it may only be that nobody wrote. */
    private fun testDue(context: Context) = proven(context) && !lost(context) && prefs(context).run {
        since(maxOf(getLong("came", 0), getLong("asked", 0))) > 3 * 60 * MINUTE }

    // Its number is a new one with every connection, so another Wi-Fi counts too.
    private data class Route(val vpn: Boolean?, val handle: Long?) {
        val key get() = "$vpn $handle"
    }

    private fun route(context: Context): Route {
        val manager = context.getSystemService(ConnectivityManager::class.java) ?: return Route(null, null)
        val network = manager.activeNetwork
        return Route(network?.let(manager::getNetworkCapabilities).vpnForInternet(), network?.networkHandle)
    }

    fun network(context: Context): String = route(context).key

    /** Time to try whether pushes get through: another way to the Internet, or none came for hours. */
    fun tries(context: Context): Boolean {
        if (testing || always(context)) return false
        val here = route(context)
        return here.vpn != null && triesOn(context, here.key)
    }

    private fun triesOn(context: Context, here: String) = !(prefs(context).run {
        // The host was out of reach a moment ago: not at every look, but soon again while the person has the app open.
        since(getLong("tried", 0)) < (if (BackgroundCalls.visible) 5 else 60) * MINUTE && getString("tried_on", null) == here
    }) && if (doubts(context)) since(prefs(context).getLong("doubt", 0)) > 2 * MINUTE
        else testDue(context) || here != prefs(context).getString("network", null)

    suspend fun attempt(context: Context) {
        if (testing) return
        val route = route(context)
        if (route.vpn == null) return
        val here = route.key
        if (doubts(context) && (always(context) || !triesOn(context, here))) return
        prefs(context).edit { putLong("tried", now()); putString("tried_on", here) }
        if (test(context)) prefs(context).edit { putString("network", here); remove("tried"); remove("tried_on") }
    }

    /** What still goes on in the library. [rest]: if nothing does, it lets go of its connections. */
    suspend fun ask(context: Context, rest: Boolean, push: Boolean = false): State {
        // Android uses the resulting rest decision, without a separate report of what is waiting.
        val request = JSONObject().put("rest", rest).put("ask", push).put("only_rest", true)
        val reply = FriendsHost.call("push_rest", request, 3_000)
        if (reply.optBoolean("asked")) {
            prefs(context).edit { putLong("asked", now()); putInt("asks", prefs(context).getInt("asks", 0) + 1) }
            log("asked for a push")
        }
        return State(reply.optBoolean("moving"), reply.optBoolean("rests"), reply.optBoolean("asked"))
    }

    fun came(context: Context) {
        prefs(context).edit {
            putLong("came", now()); putLong("ran", now()); remove("waited")
            remove("lost"); remove("doubt"); putInt("asks", 0)
            // It started the app by itself.
            if (!BackgroundCalls.visible) remove("held")
        }
        arrivals.value++
        log("push came")
    }

    private var checkedAt = 0L
    private var checkedOn: String? = null

    /** Only a completed read on this same route can cover a safety alarm. Never suppress a push. */
    fun checked(context: Context, route: String, reply: JSONObject) {
        if (reply.optBoolean("checked") && route == network(context)) {
            checkedAt = android.os.SystemClock.elapsedRealtime()
            checkedOn = route
        }
    }

    fun justChecked(context: Context) = android.os.SystemClock.elapsedRealtime() - checkedAt < 30_000 &&
        checkedOn == network(context)

    /** Fetch what waits, as after a push. */
    suspend fun fetch(context: Context, poll: Boolean = false) {
        val route = network(context)
        val request = JSONObject().put("event", UUID.randomUUID().toString()).put("from", JSONObject.NULL)
        if (poll) {
            // Only a scheduled check with a working Internet connection can skip the wider local search.
            val manager = context.getSystemService(ConnectivityManager::class.java)
            if (manager?.getNetworkCapabilities(manager.activeNetwork)?.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED) == true)
                request.put("poll", true)
        }
        val reply = FriendsHost.call("push_refresh", request, 10_000)
        checked(context, route, reply)
    }

    fun ran(context: Context) = prefs(context).edit { putLong("ran", now()) }

    fun rested(context: Context) {
        prefs(context).edit { putLong("rested", now()); putLong("ran", now()) }
        log("at rest")
    }

    /** The person opened the app. What waited is there within a minute; anything later came by itself. */
    fun opened(context: Context, scope: CoroutineScope) = scope.launch {
        judge(context)
        // Once more each time the person comes back, as pushes may arrive again on the same network.
        if (lost(context) && since(prefs(context).getLong("asked", 0)) > MINUTE) prefs(context).edit { putInt("asks", 0) }
        if (tries(context)) BackgroundCalls.testing(context) { attempt(context) }
        launch {
            delay(MINUTE)
            if (BackgroundCalls.visible) prefs(context).edit { remove("rested") }
        }
        while (BackgroundCalls.visible) {
            if (doubts(context) && !testing && tries(context)) BackgroundCalls.testing(context) { attempt(context) }
            // Push delivery already works. No need to query system services every two seconds.
            if (proven(context) && !lost(context) && !doubts(context)) {
                delay(MINUTE)
                continue
            }
            if (!testing && askDue(context)) try { ask(context, rest = false, push = true) }
                catch (e: CancellationException) { throw e }
                catch (_: Exception) { }
            delay(2_000)
        }
    }

    /** A new message is announced. Did it wait until the person opened the app, without a push? */
    fun found(context: Context, time: String?, scope: CoroutineScope) {
        val at = runCatching { Instant.parse(time).toEpochMilli() }.getOrNull() ?: return
        val prefs = prefs(context)
        // Announced by no push, though the host sent one: tried now, not at the next change of network.
        if (rests(context) && proven(context) && !lost(context) && now() - at > MINUTE && prefs.getLong("came", 0) < at)
            BackgroundCalls.testing(context) { attempt(context) }
        val rested = prefs.getLong("rested", 0)
        // The app ran since then, but without the Internet: that was not this phone's doing.
        if (!BackgroundCalls.visible || rested == 0L || at < rested || now() - at < 3 * MINUTE ||
            maxOf(prefs.getLong("came", 0), prefs.getLong("ran", 0)) > at || prefs.getLong("waited", 0) > 0) return
        prefs.edit { putLong("waited", now()) }
        log("waited until the app was opened")
        // Back on the Internet just now, its push is only seconds behind.
        scope.launch {
            delay(MINUTE)
            judge(context)
        }
    }

    private fun judge(context: Context) {
        val waited = prefs(context).getLong("waited", 0)
        if (waited == 0L || since(waited) < MINUTE) return
        prefs(context).edit { remove("waited"); putBoolean("held", true) }
    }

    fun exempt(context: Context) =
        context.getSystemService(PowerManager::class.java)?.isIgnoringBatteryOptimizations(context.packageName) == true

    /** The phone's maker, where a setting of its own decides whether a push may start an app. Null on other phones. */
    val maker = listOf("Xiaomi", "Oppo", "realme", "OnePlus", "vivo", "Honor", "Huawei", "Meizu", "Tecno", "Infinix",
        "itel", "Asus").firstOrNull { Build.MANUFACTURER.startsWith(it, ignoreCase = true) }

    /**
     * That setting, or null where the phone does not say. Only Xiaomi does. HyperOS 3 no longer answers the older
     * question, so its number among Android's app operations comes first.
     */
    @SuppressLint("PrivateApi", "DiscouragedPrivateApi")
    fun autostart(context: Context): Boolean? {
        if (maker != "Xiaomi") return null
        return allowed {
            AppOpsManager::class.java.getMethod("checkOpNoThrow", Int::class.java, Int::class.java, String::class.java)
                .invoke(context.getSystemService(AppOpsManager::class.java), 10008, Process.myUid(), context.packageName)
        } ?: allowed {
            Class.forName("android.miui.AppOpsUtils").getMethod("getApplicationAutoStart", Context::class.java, String::class.java)
                .invoke(null, context, context.packageName)
        }
    }

    private fun allowed(ask: () -> Any?): Boolean? = try {
        when (ask() as? Int) { AppOpsManager.MODE_ALLOWED -> true; AppOpsManager.MODE_IGNORED -> false; else -> null }
    } catch (_: ReflectiveOperationException) {
        null
    }

    fun online(context: Context) = vpn(context) != null

    /** With a VPN or without, or null without the Internet. */
    private fun NetworkCapabilities?.vpnForInternet(): Boolean? =
        this?.takeIf { it.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET) }
            ?.hasTransport(NetworkCapabilities.TRANSPORT_VPN)

    private fun vpn(context: Context): Boolean? {
        val manager = context.getSystemService(ConnectivityManager::class.java) ?: return null
        return manager.activeNetwork?.let(manager::getNetworkCapabilities).vpnForInternet()
    }

    /** At rest: look again once a VPN goes or comes, or the Internet is back. */
    fun watch(context: Context) {
        val manager = context.getSystemService(ConnectivityManager::class.java) ?: return
        val route = manager.activeNetwork
        val vpn = route?.let(manager::getNetworkCapabilities).vpnForInternet()
        Errand.whenNetworkTurns(context, vpn, "$vpn ${route?.networkHandle}")
    }

    /** A job can run on an underlying network without the app's own route having changed. */
    fun changed(context: Context, params: JobParameters): Boolean =
        params.extras.getString("watched") != network(context)

    private fun log(text: String) { if (BuildConfig.DEBUG) Log.i("SZChat.Quiet", text) }
}

/** Keeps the app running for a moment without a notification: a job, from Android 12 on an expedited one. */
internal class Errand(private val app: Context) {
    private var running: Pair<ErrandJob, JobParameters>? = null
    private var asked = false

    fun start() {
        if (asked) return
        asked = schedule(app, JOB, any())
    }

    fun started(service: ErrandJob, params: JobParameters): Boolean {
        if (!asked) return false
        running = service to params
        return true
    }

    fun stopped() {
        running = null
        asked = false
    }

    fun end() {
        if (!asked) return
        val job = running
        stopped()
        if (job != null) job.first.jobFinished(job.second, false)
        else app.getSystemService(JobScheduler::class.java)?.cancel(JOB)
    }

    companion object {
        private const val JOB = 5390
        const val NETWORK = 5391

        private fun any() = NetworkRequest.Builder().addCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
            .removeCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN)

        private fun schedule(context: Context, id: Int, network: NetworkRequest.Builder, watched: String? = null) = try {
            context.getSystemService(JobScheduler::class.java)?.schedule(
                JobInfo.Builder(id, ComponentName(context, ErrandJob::class.java)).setRequiredNetwork(network.build())
                    .apply {
                        if (watched != null) setExtras(android.os.PersistableBundle().apply {
                            putString("watched", watched)
                        })
                        if (Build.VERSION.SDK_INT >= 31) setExpedited(true)
                    }.build()) == JobScheduler.RESULT_SUCCESS
        } catch (_: IllegalStateException) {
            false // Too many at once. The next check looks too.
        }

        /** Android starts the app again, even asleep and stopped, once a VPN goes or comes, or the Internet is back. */
        fun whenNetworkTurns(context: Context, vpn: Boolean?, watched: String) {
            schedule(context, NETWORK, when (vpn) {
                null -> any()
                false -> any().addTransportType(NetworkCapabilities.TRANSPORT_VPN)
                // A request stands for "not a VPN" unless told otherwise.
                true -> NetworkRequest.Builder().addCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
            }, watched)
        }
    }
}

class ErrandJob : JobService() {
    override fun onStartJob(params: JobParameters): Boolean {
        if (params.jobId != Errand.NETWORK) return BackgroundCalls.errandStarted(this, params)
        // Don't start another five-second job on the very same route. The safety alarm
        // or the next rest will arm the watcher again.
        if (!Quiet.changed(applicationContext, params)) return false
        BackgroundCalls.networkTurned(applicationContext) { jobFinished(params, false) }
        return true
    }

    override fun onStopJob(params: JobParameters): Boolean {
        if (params.jobId != Errand.NETWORK) BackgroundCalls.errandStopped()
        return false
    }
}
