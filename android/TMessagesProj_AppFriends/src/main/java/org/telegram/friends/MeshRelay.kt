package org.telegram.friends

import android.Manifest
import android.app.Application
import android.bluetooth.BluetoothAdapter
import android.bluetooth.BluetoothManager
import android.content.*
import android.content.pm.PackageManager
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.os.Build
import android.os.PowerManager
import app.shenzhen.friends.embed.SZFriends
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.*
import kotlinx.coroutines.channels.awaitClose
import kotlinx.coroutines.flow.*
import org.json.JSONObject
import java.util.Base64

internal data class MeshOptions(val friends: Boolean, val bitChat: Boolean, val hops: Int,
                                val pictureKiB: Int, val budgetKiB: Int) {
    companion object {
        fun read(o: JSONObject?): MeshOptions? {
            if (o == null) return null
            return MeshOptions(o.opt("friends") as? Boolean ?: return null,
                o.opt("bitchat") as? Boolean ?: return null,
                o.optInt("hops", -1).takeIf { it in 1..7 } ?: return null,
                o.optInt("picture_kib", -1).takeIf { it in 0..256 } ?: return null,
                o.optInt("budget_kib_hour", -1).takeIf { it in 16..16384 } ?: return null)
        }
    }
}

internal interface MeshLink {
    // Radio addresses are local and never sent to the helper or other links.
    val address: String
    val capacity: Int
    fun offer(packet: ByteArray)
}

internal fun attCapacity(mtu: Int) = if (mtu in 23..517) minOf(mtu - 3, 512) else 0

/** The helper owns parsing, encrypted-type filtering, replay suppression, hop and byte limits.
 * Bind each destination to a specific subscription so reconnects can't inherit delayed sends. */
internal suspend fun relayPacket(source: MeshLink, packet: ByteArray, links: () -> List<MeshLink>,
                                 authorize: suspend (JSONObject) -> JSONObject) {
    if (packet.size !in 22..source.capacity || packet.size > 512) return
    val active = links()
    if (active.none { it === source }) return
    val peers = active.filter { it.address != source.address && it.capacity >= packet.size }
        .distinctBy { it.address }.take(16)
    if (peers.isEmpty()) return
    val result = authorize(JSONObject().put("packet", Base64.getEncoder().encodeToString(packet))
        .put("fanout", peers.size))
    val encoded = result.optString("packet").takeIf { it.isNotEmpty() && it.length <= 684 } ?: return
    val forwarded = runCatching { Base64.getDecoder().decode(encoded) }.getOrNull() ?: return
    if (forwarded.size != packet.size || packet[2].toInt() !in 1..7 ||
        forwarded[2].toInt() !in 0 until packet[2].toInt() ||
        packet.indices.any { it != 2 && forwarded[it] != packet[it] }) return
    val wait = result.optLong("delay_ms", -1).takeIf { it in 0..1000 } ?: return
    delay(wait)
    val current = links()
    if (current.none { it === source }) return
    peers.filter { it.capacity >= forwarded.size && current.any { link -> link === it } }
        .forEach { it.offer(forwarded) }
}

// Before Android 12 a background scan also requires background location.
internal fun meshAllowed(sdk: Int, foreground: Boolean, listening: Boolean, call: Boolean,
                         permission: Boolean) =
    permission && !call && (foreground || (listening && sdk >= 31))

/** Keep one radio session per enabled interval. Changes to the helper's limits
 * take effect there immediately without bouncing BLE connections. */
internal suspend fun radioSessions(options: Flow<MeshOptions?>, power: () -> Flow<Boolean>,
                                  connect: suspend () -> Unit) {
    options.map { it?.bitChat == true }.distinctUntilChanged().collectLatest { allowed ->
        if (allowed) power().distinctUntilChanged().collectLatest { enabled ->
            if (enabled) connect()
        }
    }
}

/** Pause opportunistic discovery in Battery Saver while preserving existing links and advertising. */
internal suspend fun batteryAwareScanning(powerSave: Flow<Boolean>, scan: suspend () -> Unit) {
    powerSave.distinctUntilChanged().collectLatest { saving ->
        if (!saving) scan()
    }
}

internal fun powerSaveMode(context: Context) = callbackFlow {
    val power = context.getSystemService(PowerManager::class.java)
    if (power == null) {
        trySend(false)
        awaitClose {}
        return@callbackFlow
    }
    val receiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            if (intent.action == PowerManager.ACTION_POWER_SAVE_MODE_CHANGED) {
                trySend(runCatching { power.isPowerSaveMode }.getOrDefault(true))
            }
        }
    }
    val filter = IntentFilter(PowerManager.ACTION_POWER_SAVE_MODE_CHANGED)
    if (Build.VERSION.SDK_INT >= 33) context.registerReceiver(receiver, filter, Context.RECEIVER_NOT_EXPORTED)
    else context.registerReceiver(receiver, filter)
    trySend(runCatching { power.isPowerSaveMode }.getOrDefault(true))
    awaitClose { context.unregisterReceiver(receiver) }
}.distinctUntilChanged()

// Scan limits are shared with Friends under the same Android UID. A rapid
// app switch or incoming call must not consume another scan registration.
internal class MeshScanBudget {
    private var next = 0L
    fun claim(elapsedMs: Long): Boolean {
        if (elapsedMs < next) return false
        next = elapsedMs + 30_000
        return true
    }
}

/** No background service, wake lock, or permission prompts of its own. */
internal object MeshRelay {
    private val state = MutableStateFlow(false)
    /** Whether the app is on screen. Behind it, looking for others nearby costs more battery than it is worth. */
    val front = MutableStateFlow(false)
    private val scans = MeshScanBudget()
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO.limitedParallelism(1))
    private lateinit var app: Application

    fun availability(foreground: Boolean, listening: Boolean, call: Boolean) {
        front.value = foreground
        state.value = meshAllowed(Build.VERSION.SDK_INT, foreground, listening, call,
            ::app.isInitialized && granted(app))
    }

    /** Without internet, the phones nearby are the only way for a message. */
    fun offline(context: Context): Boolean {
        val manager = context.getSystemService(ConnectivityManager::class.java) ?: return false
        return manager.getNetworkCapabilities(manager.activeNetwork)
            ?.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED) != true
    }

    fun granted(context: Context): Boolean {
        val permissions = if (Build.VERSION.SDK_INT >= 31)
            listOf(Manifest.permission.BLUETOOTH_CONNECT, Manifest.permission.BLUETOOTH_SCAN,
                Manifest.permission.BLUETOOTH_ADVERTISE)
        else listOf(Manifest.permission.ACCESS_FINE_LOCATION)
        return permissions.all { context.checkSelfPermission(it) == PackageManager.PERMISSION_GRANTED }
    }

    fun install(application: Application) {
        app = application
        scope.launch {
            combine(state, FriendsHost.ready, FriendsHost.list) { allowed, ready, list ->
                if (allowed && ready && SZFriends.role() == "standalone" &&
                    "mesh.relay" in FriendsHost.helperCapabilities())
                    list?.optJSONObject("footer")?.string("friends_id")?.takeIf(String::isNotBlank)
                else null
            }.distinctUntilChanged().collectLatest { account ->
                if (account == null) return@collectLatest
                val manager = app.getSystemService(BluetoothManager::class.java) ?: return@collectLatest
                val adapter = manager.adapter ?: return@collectLatest
                val options = channelFlow {
                    watchNativeView("settings", account) { settings ->
                        trySend(MeshOptions.read(settings.optJSONObject("mesh")))
                    }
                }.conflate()
                radioSessions(options, { bluetooth(adapter) }) {
                    if (granted(app)) BitChatRadio(app, manager, adapter, scans).run()
                }
            }
        }
    }

    @android.annotation.SuppressLint("MissingPermission")
    private fun bluetooth(adapter: BluetoothAdapter) = callbackFlow {
        fun update() { trySend(runCatching { adapter.isEnabled }.getOrDefault(false)) }
        val observer = object : BroadcastReceiver() {
            override fun onReceive(context: Context, intent: Intent) = update()
        }
        val filter = IntentFilter(BluetoothAdapter.ACTION_STATE_CHANGED)
        // Some Bluetooth broadcasts are delivered by a separate privileged UID.
        // Always read actual adapter state. Never trust extras from a sender.
        if (Build.VERSION.SDK_INT >= 33) app.registerReceiver(observer, filter, Context.RECEIVER_EXPORTED)
        else app.registerReceiver(observer, filter)
        update()
        awaitClose { app.unregisterReceiver(observer) }
    }
}
