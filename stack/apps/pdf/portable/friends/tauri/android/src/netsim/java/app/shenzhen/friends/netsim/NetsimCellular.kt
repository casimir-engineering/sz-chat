// Test builds only (compiled in with SZFRIENDS_TEST_NETSIM=1, build.gradle.kts): the core's network-conditions tool's
// `cellular on|off` (tools/netsim, crates/szfriends-helper/src/netsim). On: asks the system for the phone's cellular
// network (CHANGE_NETWORK_STATE, in the plugin's manifest for Use mobile data) while Wi-Fi stays on, and binds this whole
// process to it, so every socket the core opens from then on (its own, libjuice's and quinn's included) goes out over
// cellular; sockets already open keep their network. Off: unbinds the process and releases the request. Nothing here
// changes a setting of the phone; the request ends with the app.

package app.shenzhen.friends.netsim

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.os.Build
import android.os.Handler
import android.os.Looper
import java.util.concurrent.atomic.AtomicBoolean

object NetsimCellular {
    /** How long the system may take to bring cellular up. */
    private const val TIMEOUT_MS = 15_000

    private var callback: ConnectivityManager.NetworkCallback? = null
    @Volatile private var network: Network? = null

    /** Called by NearbyPlugin.netsimCellular through reflection; `done(result, error)` answers exactly once. */
    @JvmStatic
    @Synchronized
    fun set(context: Context, on: Boolean, done: (String?, String?) -> Unit) {
        val manager = context.getSystemService(ConnectivityManager::class.java)
            ?: return done(null, "no ConnectivityManager")
        if (!on) {
            callback?.let { runCatching { manager.unregisterNetworkCallback(it) } }
            callback = null
            network = null
            manager.bindProcessToNetwork(null)
            return done("cellular off: the app follows the system's default network again", null)
        }
        network?.let { return done("cellular on (already): the app is bound to network $it", null) }
        // A request still out (it never came up): replaced by this one.
        callback?.let { runCatching { manager.unregisterNetworkCallback(it) } }
        callback = null
        val answered = AtomicBoolean(false)
        val answer = { result: String?, error: String? ->
            if (answered.compareAndSet(false, true)) done(result, error)
        }
        val request = NetworkRequest.Builder()
            .addTransportType(NetworkCapabilities.TRANSPORT_CELLULAR)
            .addCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
            .build()
        val asked = object : ConnectivityManager.NetworkCallback() {
            override fun onAvailable(available: Network) {
                network = available
                if (manager.bindProcessToNetwork(available)) {
                    answer("cellular on: the app is bound to network $available, Wi-Fi stays on", null)
                } else {
                    answer(null, "the system refused to bind the app to cellular")
                }
            }

            override fun onUnavailable() = answer(null, "no cellular network came up")

            override fun onLost(lost: Network) {
                if (lost == network) {
                    network = null
                    manager.bindProcessToNetwork(null)
                }
            }
        }
        try {
            if (Build.VERSION.SDK_INT >= 26) {
                manager.requestNetwork(request, asked, TIMEOUT_MS)
            } else {
                manager.requestNetwork(request, asked)
                Handler(Looper.getMainLooper()).postDelayed(
                    { answer(null, "no cellular network came up") }, TIMEOUT_MS.toLong()
                )
            }
            callback = asked
        } catch (e: SecurityException) {
            answer(null, "CHANGE_NETWORK_STATE is missing: ${e.message}")
        }
    }
}
