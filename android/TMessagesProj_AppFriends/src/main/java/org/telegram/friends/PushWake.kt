package org.telegram.friends

import android.annotation.SuppressLint
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.ServiceConnection
import android.content.SharedPreferences
import android.content.pm.PackageManager
import android.net.ConnectivityManager
import android.net.Network
import android.os.Bundle
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.Message
import android.os.Messenger as Line
import android.os.PowerManager
import android.os.RemoteException
import android.os.UserManager
import android.util.Base64
import android.util.Log
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.content.edit
import app.shenzhen.friends.plugin.FriendsException
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.flow.first
import org.json.JSONObject
import java.math.BigInteger
import java.nio.ByteBuffer
import java.security.*
import java.security.interfaces.ECPrivateKey
import java.security.interfaces.ECPublicKey
import java.security.spec.*
import java.util.UUID
import javax.crypto.Cipher
import javax.crypto.KeyAgreement
import javax.crypto.Mac
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec

/*
 * Wakes a phone whose app Android has stopped, the way Telegram does: Google Play services holds one connection for
 * every app and starts this one for a high-priority push. It is ordinary Web Push (RFC 8030, 8291, 8292) for the
 * Friends host's own key: no Firebase project, no Google library, no Google account. The way to register for it with
 * Play services follows UnifiedPush's embedded FCM distributor.
 *
 * A push says only that a friend calls, or that something waits. The call or message itself still comes over an
 * authenticated Friends session, so a forged or repeated push can at most start the app.
 */
private const val PLAY = "com.google.android.gms"
private const val CAPABILITY = "push.wake.v1"
private const val FRESH = 24 * 3600_000L
private const val MINUTE = 60_000L

private fun encode(bytes: ByteArray) =
    Base64.encodeToString(bytes, Base64.URL_SAFE or Base64.NO_PADDING or Base64.NO_WRAP)
private fun decode(text: String) = Base64.decode(text, Base64.URL_SAFE or Base64.NO_PADDING or Base64.NO_WRAP)

private fun hmac(key: ByteArray, vararg parts: ByteArray): ByteArray = Mac.getInstance("HmacSHA256").run {
    init(SecretKeySpec(key, "HmacSHA256"))
    parts.forEach(::update)
    doFinal()
}

private fun fixed(value: BigInteger): ByteArray = ByteArray(32).also { out ->
    val raw = value.toByteArray().dropWhile { it == 0.toByte() }.toByteArray()
    raw.copyInto(out, 32 - raw.size)
}

/** RFC 8291 and 8188: one record, encrypted to this installation's key. */
internal fun openPush(body: ByteArray, privateKey: ECPrivateKey, publicKey: ByteArray, auth: ByteArray): ByteArray {
    val input = ByteBuffer.wrap(body)
    val salt = ByteArray(16).also(input::get)
    require(input.int >= 18)
    val sender = ByteArray(input.get().toInt() and 0xff).also(input::get)
    require(sender.size == 65 && sender[0] == 4.toByte())
    val point = ECPoint(BigInteger(1, sender.copyOfRange(1, 33)), BigInteger(1, sender.copyOfRange(33, 65)))
    val shared = KeyAgreement.getInstance("ECDH").run {
        init(privateKey)
        doPhase(KeyFactory.getInstance("EC").generatePublic(ECPublicKeySpec(point, privateKey.params)), true)
        generateSecret()
    }
    val one = byteArrayOf(1)
    val material = hmac(hmac(auth, shared), "WebPush: info\u0000".toByteArray(), publicKey, sender, one)
    val prk = hmac(salt, material)
    val key = hmac(prk, "Content-Encoding: aes128gcm\u0000".toByteArray(), one).copyOf(16)
    val nonce = hmac(prk, "Content-Encoding: nonce\u0000".toByteArray(), one).copyOf(12)
    val plain = Cipher.getInstance("AES/GCM/NoPadding").run {
        init(Cipher.DECRYPT_MODE, SecretKeySpec(key, "AES"), GCMParameterSpec(128, nonce))
        doFinal(body, input.position(), input.remaining())
    }
    val end = plain.indexOfLast { it != 0.toByte() }
    require(end >= 0 && plain[end] == 2.toByte())
    return plain.copyOf(end)
}

internal class PushHint(val call: Boolean, val event: String, val from: String?)

/** The host's hint, or null when it is not for this installation, was changed on the way or is long past. */
internal fun readPushHint(wake: JSONObject, target: String, key: ByteArray, now: Long): PushHint? {
    val kind = wake.optString("kind")
    val issued = wake.optLong("issued")
    val expires = wake.optLong("expires")
    val event = wake.optString("event")
    val from = wake.optString("from")
    if (wake.optInt("v") != 1 || kind !in setOf("call", "message") || wake.optString("target") != target) return null
    val body = listOf("szchat-wake-v1", kind, target, event, issued, expires, wake.optString("call")) +
        listOfNotNull(from.takeIf { it.isNotEmpty() })
    val mac = hmac(key, body.joinToString("\n").toByteArray())
    if (!MessageDigest.isEqual(mac, runCatching { Base64.decode(wake.optString("mac"), Base64.DEFAULT) }
            .getOrDefault(ByteArray(0)))) return null
    // Google already drops a call's push after 30 seconds. This phone's clock may be minutes off.
    if (now < issued - 600 || now > expires + 600) return null
    return PushHint(kind == "call", event, from.takeIf { Regex("[0-9a-f]{64}").matches(it) })
}

/** One registration for this installation and account. */
private class Registration(private val prefs: SharedPreferences) {
    val account: String? get() = prefs.getString("account", null)
    val hostKey: String? get() = prefs.getString("host_key", null)
    val channel: String get() = prefs.getString("channel", null).orEmpty()
    val target: String get() = prefs.getString("target", null).orEmpty()
    val wakeKey: ByteArray get() = decode(prefs.getString("wake_key", null).orEmpty())
    val publicKey: ByteArray get() = decode(prefs.getString("public", null).orEmpty())
    val auth: ByteArray get() = decode(prefs.getString("auth", null).orEmpty())
    val privateKey: ECPrivateKey get() = KeyFactory.getInstance("EC")
        .generatePrivate(PKCS8EncodedKeySpec(decode(prefs.getString("private", null).orEmpty()))) as ECPrivateKey
    val token: String? get() = prefs.getString("token", null)
    var known: Boolean
        get() = prefs.getBoolean("known", false)
        set(value) = prefs.edit { putBoolean("known", value) }

    fun matches(account: String, hostKey: String) = account == this.account && hostKey == this.hostKey

    fun create(account: String, hostKey: String) {
        val random = SecureRandom()
        fun bytes(size: Int) = ByteArray(size).also(random::nextBytes)
        val pair = KeyPairGenerator.getInstance("EC").apply { initialize(ECGenParameterSpec("secp256r1")) }.generateKeyPair()
        val point = (pair.public as ECPublicKey).w
        prefs.edit(commit = true) {
            clear()
            putString("account", account)
            putString("host_key", hostKey)
            putString("channel", UUID.randomUUID().toString())
            putString("target", UUID.randomUUID().toString())
            putString("wake_key", encode(bytes(32)))
            putString("auth", encode(bytes(16)))
            putString("private", encode(pair.private.encoded))
            putString("public", encode(byteArrayOf(4) + fixed(point.affineX) + fixed(point.affineY)))
        }
    }

    fun setToken(token: String) = prefs.edit(commit = true) { putString("token", token) }

    /** Why the last attempt failed and on which network, how many did in a row, and when the first and the last were. */
    val why: String? get() = prefs.getString("why", null)
    val fails: Int get() = prefs.getInt("fails", 0)
    val failing: Long get() = prefs.getLong("why_from", 0)
    val failed: Long get() = prefs.getLong("why_at", 0)
    val failedOn: String? get() = prefs.getString("why_on", null)

    fun failed(why: String, network: String) = prefs.edit {
        val now = System.currentTimeMillis()
        if (fails == 0) putLong("why_from", now)
        putString("why", why).putString("why_on", network).putLong("why_at", now).putInt("fails", fails + 1)
    }

    fun worked() { if (fails > 0) prefs.edit { remove("why").remove("why_on").remove("why_at").remove("why_from").remove("fails") } }

    val reached: Boolean get() = !prefs.getString("seen", null).isNullOrEmpty()

    /** False for an event this phone acted on before, also in an earlier process. */
    fun first(event: String): Boolean {
        val seen = prefs.getString("seen", null).orEmpty().split(',').filter { it.isNotEmpty() }
        if (event in seen) return false
        prefs.edit(commit = true) { putString("seen", (seen + event).takeLast(64).joinToString(",")) }
        return true
    }

}

// Main thread only, like BackgroundCalls.
internal object PushWake {
    private data class Wanted(val account: String, val calls: Boolean)

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private var wanted: Wanted? = null
    private var job: Job? = null
    private var lateRegistration: Job? = null
    private var answer: CompletableDeferred<String?>? = null

    private fun registration(context: Context) =
        Registration(context.getSharedPreferences("push_wake", Context.MODE_PRIVATE))

    /** Asked each time: the person can switch Google's services on or off while the app runs. */
    fun supported(context: Context) = play(context) == true

    /** False: switched off. Null: not on this phone. */
    private fun play(context: Context): Boolean? = try {
        context.packageManager.getApplicationInfo(PLAY, 0).enabled
    } catch (_: PackageManager.NameNotFoundException) {
        null
    }

    enum class Without { ABSENT, OFF, UNREACHED }

    /** Why no push can come to this phone. Null where one can, or where that is still being found out. */
    fun without(context: Context): Without? = when (play(context)) {
        null -> Without.ABSENT
        false -> Without.OFF
        else -> registration(context).run {
            Without.UNREACHED.takeIf { !known && fails >= 3 && failed - failing > 10 * MINUTE && why?.startsWith("google") == true }
        }
    }

    /** A call reaches this phone even when Android has stopped the app. */
    fun active(context: Context) = supported(context) && hasAddress(context)

    /** Whether an address is recorded, after the caller has checked Play services. */
    fun hasAddress(context: Context) = registration(context).run { known && token != null }

    /** One arrived here, also with an earlier version. */
    fun reached(context: Context) = registration(context).reached

    /** Known not to work here: no Google Play services, or they gave this phone no address. */
    var missing by mutableStateOf(false)
        private set

    /** [account] null: nothing is known yet, so nothing changes. */
    fun update(context: Context, account: String?) {
        if (account == null) return
        if (!supported(context)) {
            missing = true
            job?.cancel()
            job = null
            return
        }
        val next = Wanted(account, IncomingNotifications.canNotify(context))
        if ((next == wanted && job != null) || CAPABILITY !in FriendsHost.helperCapabilities()) return
        wanted = next
        job?.cancel()
        val app = context.applicationContext
        val local = registration(app)
        if (!local.known) follow(app)
        job = scope.launch {
            // The host may be out of reach for hours. Try sooner after a change, then rarely.
            var wait = 2_000L
            while (true) {
                asking = coroutineContext.job
                // It may change meanwhile, and the new one deserves an attempt of its own.
                val network = Quiet.network(app)
                val why = try {
                    synchronize(app, next)
                } catch (e: TimeoutCancellationException) {
                    "host: no answer"
                } catch (e: CancellationException) {
                    throw e
                } catch (e: Exception) {
                    "host: " + ((e as? FriendsException)?.code ?: e.javaClass.simpleName)
                } finally {
                    if (asking === coroutineContext.job) asking = null
                }
                if (why == null) local.worked() else local.failed(why, network)
                if (BuildConfig.DEBUG) Log.i("SZChat.Push", why ?: "registered")
                rounds.value++
                val done = why == null
                delay(if (done) FRESH else wait)
                wait = if (done) 2_000L else minOf(wait * 2, 15 * 60_000L)
            }
        }
    }

    private var asking: Job? = null
    private val rounds = MutableStateFlow(0)

    /**
     * The network changed or the person opened the app: no reason to wait out a retry. [again]: also with an address
     * that worked once, as Google or the host may have dropped it.
     */
    fun retry(context: Context, again: Boolean = false) {
        val now = wanted ?: return
        if (asking != null || !again && registration(context).known) return
        wanted = null
        update(context, now.account)
    }

    /**
     * Without an address, and time to wake the phone for the next attempt: on another network at once, on the same one
     * rarer the longer it has been in vain.
     */
    fun due(context: Context) = supported(context) && Quiet.online(context) && registration(context).run {
        !known && account != null && (Quiet.network(context) != failedOn || (System.currentTimeMillis() - failed).let {
            it < 0 || it >= ((failed - failing) / 2).coerceIn(2 * MINUTE, 6 * 60 * MINUTE) })
    }

    /** Ends with the next attempt, or with the one that goes on. */
    suspend fun attempt(context: Context) {
        val before = rounds.value
        retry(context)
        // While the caller waited for the account, registration may already have finished.
        // In that case there is no attempt to wait for until tomorrow.
        if (asking == null && registration(context).known) return
        rounds.first { it != before }
    }

    private var following: ConnectivityManager.NetworkCallback? = null

    /** Until there is an address, every new network is a new chance. */
    private fun follow(context: Context) {
        if (following != null) return
        val manager = context.getSystemService(ConnectivityManager::class.java) ?: return
        val callback = object : ConnectivityManager.NetworkCallback() {
            // Called for the present one at once: that attempt goes on already.
            private var first = manager.activeNetwork != null
            override fun onAvailable(network: Network) {
                scope.launch {
                    if (registration(context).known) {
                        if (following != null) manager.unregisterNetworkCallback(requireNotNull(following))
                        following = null
                    } else if (!first) {
                        delay(3_000) // A VPN needs a moment, too.
                        retry(context)
                    }
                    first = false
                }
            }
        }
        following = callback
        manager.registerDefaultNetworkCallback(callback)
    }

    private suspend fun registrationProfile(account: String): FriendsHost.ListProfile? =
        FriendsHost.listProfile.filterNotNull().first().takeIf { it.account == account }

    private fun checkRegistrationProfile(profile: FriendsHost.ListProfile) {
        if (FriendsHost.listProfile.value != profile) throw FriendsException("connection_lost")
    }

    /** Null once the host has confirmed the present address, otherwise what stood in the way. */
    private suspend fun synchronize(context: Context, wanted: Wanted): String? {
        FriendsHost.ready.first { it }
        val profile = FriendsHost.listProfile.value ?: return "host: profile not ready"
        if (profile.account != wanted.account) return "host: profile changed"
        val local = registration(context)
        val hostKey = FriendsHost.callOnConnection(profile.generation, "push_key", JSONObject(), 5_000).optString("key")
        checkRegistrationProfile(profile)
        if (hostKey.length !in 80..100) return "host: not connected"
        if (!local.matches(profile.account, hostKey)) local.create(profile.account, hostKey)
        // Google can retire an address at any time and tells only the sender. Use the known one right away, then ask
        // for the current one each time the app starts and daily.
        val known = local.token
        if (known != null) register(local, wanted, profile)
        refusal = null
        val token = requestToken(context, local)
        checkRegistrationProfile(profile)
        missing = token == null && known == null
        if (token == null) return "google: " + (refusal ?: "no answer")
        if (token != known) {
            local.setToken(token)
            register(local, wanted, profile)
        }
        return null
    }

    private suspend fun register(local: Registration, wanted: Wanted, profile: FriendsHost.ListProfile) {
        checkRegistrationProfile(profile)
        FriendsHost.callOnConnection(profile.generation, "push_register", JSONObject()
            .put("target", local.target)
            .put("environment", "webpush")
            .put("wake_key", Base64.encodeToString(local.wakeKey, Base64.NO_WRAP))
            .put("p256dh", encode(local.publicKey))
            .put("auth", encode(local.auth))
            .apply {
                if (wanted.calls) put("voip_token", local.token)
                put("message_token", local.token)
            }, 10_000)
        checkRegistrationProfile(profile)
        local.known = true
    }

    private fun request(context: Context, local: Registration) = Bundle().apply {
        putParcelable("app", PendingIntent.getBroadcast(context, 0, Intent().setPackage(context.packageName), PendingIntent.FLAG_IMMUTABLE))
        putString("scope", "GCM")
        putString("sender", local.hostKey)
        putString("subscription", local.hostKey)
        putString("X-subscription", local.hostKey)
        putString("subtype", "wp:" + local.channel)
        putString("X-subtype", "wp:" + local.channel)
        putString("kid", "0:" + local.channel)
    }

    /**
     * Some phones put Play services to sleep, and then no broadcast reaches them. Like Google's own library, this binds
     * to them, which starts them. Without an answer to the broadcast, it asks over that line as well.
     */
    private suspend fun requestToken(context: Context, local: Registration): String? {
        var reply = CompletableDeferred<String?>()
        answer = reply
        val line = CompletableDeferred<Line?>()
        val connection = object : ServiceConnection {
            override fun onServiceConnected(name: ComponentName, service: IBinder) { line.complete(Line(service)) }
            override fun onNullBinding(name: ComponentName) { line.complete(null) }
            override fun onServiceDisconnected(name: ComponentName) = Unit
        }
        val bound = try {
            context.bindService(Intent("com.google.android.c2dm.intent.REGISTER").setPackage(PLAY), connection, Context.BIND_AUTO_CREATE)
        } catch (_: SecurityException) {
            false
        }
        try {
            if (!bound) line.complete(null)
            val direct = withTimeoutOrNull(5_000) { line.await() }
            val request = request(context, local)
            context.sendBroadcast(Intent("com.google.iid.TOKEN_REQUEST").setPackage(PLAY)
                .addFlags(Intent.FLAG_INCLUDE_STOPPED_PACKAGES).putExtras(request))
            withTimeoutOrNull(12_000) { reply.await() }?.let { return it }
            if (direct == null) refusal = refusal ?: "not reached"
            else {
                reply = CompletableDeferred()
                answer = reply
                val channel = local.channel
                val back = Line(Handler(Looper.getMainLooper()) { message ->
                    registered(context, Intent().putExtras(message.data.getBundle("data") ?: Bundle()), channel)
                    true
                })
                direct.send(Message.obtain().apply {
                    what = 1
                    arg1 = 1
                    replyTo = back
                    data = Bundle().apply {
                        putBoolean("oneWay", false)
                        putString("pkg", context.packageName)
                        putBundle("data", request)
                    }
                })
                return withTimeoutOrNull(40_000) { reply.await() }
            }
            return null
        } catch (_: RemoteException) {
            refusal = refusal ?: "line lost"
            return null
        } finally {
            if (answer === reply) answer = null
            // Android may keep one that it refused, too.
            try { context.unbindService(connection) } catch (_: IllegalArgumentException) { }
        }
    }

    /** Google's word for why there is no address. */
    private var refusal: String? = null

    /** [direct]: the channel asked for over the line of that very request, where the answer may come without our kid. */
    internal fun registered(context: Context, intent: Intent, direct: String? = null) {
        // Our own kid from the request, a colon, then the address. An answer to an older request is not ours.
        val local = registration(context)
        if (direct != null && direct != local.channel) return
        val channel = local.channel
        val prefix = "0:$channel:"
        val address = intent.getStringExtra("registration_id")
        if (direct == null && address != null && !address.startsWith(prefix)) return
        val token = address?.removePrefix(prefix)?.takeIf { Regex("[A-Za-z0-9_:-]{32,1024}").matches(it) }
        if (token == null) refusal = intent.getStringExtra("error")?.takeLast(60) ?: "unknown answer"
        val waiting = answer
        if (waiting != null) waiting.complete(token)
        else if (token != null && !local.known && channel.isNotBlank()) {
            val account = local.account ?: return
            val owner = FriendsHost.listProfile.value
            if (owner != null && owner.account != account) return
            // Keep the token across a process restart. Its host registration needs the headless helper too.
            local.setToken(token)
            if (lateRegistration?.isActive == true) return
            lateRegistration = BackgroundCalls.testing(context) {
                val profile = registrationProfile(account)
                if (profile != null && registration(context).channel == channel) attempt(context)
            }
            if (wanted == null && !FriendsHost.ready.value) BackgroundCalls.work(context)
        }
    }

    internal fun received(context: Context, intent: Intent) {
        val body = intent.getByteArrayExtra("rawData") ?: return
        val local = registration(context)
        if (local.account == null) return
        val hint = try {
            val plain = openPush(body, local.privateKey, local.publicKey, local.auth)
            readPushHint(JSONObject(plain.decodeToString()), local.target, local.wakeKey, System.currentTimeMillis() / 1000)
        } catch (e: Exception) {
            if (BuildConfig.DEBUG) Log.w("SZChat.Push", "Unreadable push", e)
            null
        } ?: return
        // Also one that this phone knows already shows that they arrive.
        Quiet.came(context)
        if (!local.first(hint.event)) return
        if (hint.call && !IncomingNotifications.canNotify(context)) return
        // Longer than the caller waits. Released early once the app has what it was woken for.
        val lock = awake(context, if (hint.call) 40_000 else 32_000)
        BackgroundCalls.hold()
        BackgroundCalls.wake(context)
        scope.launch {
            try {
                withTimeoutOrNull(if (hint.call) 38_000 else 30_000) {
                    FriendsHost.ready.first { it }
                    val request = JSONObject().put("event", hint.event).put("from", hint.from ?: JSONObject.NULL)
                    val route = Quiet.network(context)
                    val found = FriendsHost.call("push_refresh", request, 16_000)
                    Quiet.checked(context, route, found)
                    // Unless it knows that nothing is left to fetch: a connection that stalled is replaced by now.
                    if (!found.optBoolean("changed") && !found.optBoolean("checked") && !hint.call)
                        FriendsHost.call("push_refresh", request, 16_000)
                    // The caller may still be connecting. A call that rings holds its own lock.
                    if (hint.call) while (BackgroundCalls.client?.call == null) delay(500)
                }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                if (hint.call) delay(20_000)
            } finally {
                BackgroundCalls.release()
                if (lock.isHeld) lock.release()
            }
        }
    }

    @SuppressLint("WakelockTimeout")
    internal fun awake(context: Context, millis: Long = 0): PowerManager.WakeLock =
        requireNotNull(context.getSystemService(PowerManager::class.java))
            .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "szchat:call").apply {
                setReferenceCounted(false)
                if (millis > 0) acquire(millis) else acquire()
            }
}

// Only Google Play services holds the permission this receiver asks of a sender.
class PushWakeReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (BuildConfig.UPDATE_TEST || context.getSystemService(UserManager::class.java)?.isUserUnlocked != true) return
        when (intent.action) {
            "com.google.android.c2dm.intent.REGISTRATION" -> PushWake.registered(context, intent)
            "com.google.android.c2dm.intent.RECEIVE" -> PushWake.received(context.applicationContext, intent)
        }
    }
}
