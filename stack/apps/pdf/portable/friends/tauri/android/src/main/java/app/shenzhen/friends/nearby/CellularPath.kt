// Mobile data beside Wi-Fi (owner's design 2026-12-05: every usable route carries together; Settings' "Use mobile
// data", on by default). While the core wants it (the switch on and Friends running), this holds a request for the
// phone's cellular network, so the system keeps it up next to Wi-Fi, and tells the core the network's handle and
// interface. The core binds only its own second iroh endpoint's UDP sockets to it (android_setsocknetwork, as
// Network.bindSocket does): the rest of the app keeps the system's default network. bindProcessToNetwork is never
// used here, as it would move every socket. Off: the request is released. The request ends with the app.

package app.shenzhen.friends.nearby

import android.content.Context
import android.net.ConnectivityManager
import android.net.LinkProperties
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import app.tauri.plugin.JSObject

object CellularPath {
    private var callback: ConnectivityManager.NetworkCallback? = null
    @Volatile private var network: Network? = null
    @Volatile private var iface: String? = null
    @Volatile private var refused: String? = null

    /**
     * Holds the request (`on`) or releases it, and says where mobile data is now: `{"network": "<handle>",
     * "interface": "rmnet_data0"}` while the system gave it, `{}` while it has not (or off), `{"refused": why}` when
     * the request could not be made.
     */
    @Synchronized
    fun want(context: Context, on: Boolean): JSObject {
        val manager = context.getSystemService(ConnectivityManager::class.java)
            ?: return JSObject().put("refused", "no ConnectivityManager")
        if (!on) {
            callback?.let { runCatching { manager.unregisterNetworkCallback(it) } }
            callback = null
            network = null
            iface = null
            refused = null
            return JSObject()
        }
        if (callback == null && refused == null) {
            val request = NetworkRequest.Builder()
                .addTransportType(NetworkCapabilities.TRANSPORT_CELLULAR)
                .addCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
                .build()
            val asked = object : ConnectivityManager.NetworkCallback() {
                override fun onAvailable(available: Network) {
                    network = available
                    iface = manager.getLinkProperties(available)?.interfaceName
                }

                override fun onLinkPropertiesChanged(changed: Network, properties: LinkProperties) {
                    if (changed == network) iface = properties.interfaceName
                }

                override fun onLost(lost: Network) {
                    if (lost == network) {
                        network = null
                        iface = null
                    }
                }
            }
            try {
                manager.requestNetwork(request, asked)
                callback = asked
            } catch (e: SecurityException) {
                refused = "CHANGE_NETWORK_STATE is missing"
            } catch (e: RuntimeException) {
                // Too many requests out, or a system that refuses: said once, not asked again while on.
                refused = e.javaClass.simpleName
            }
        }
        val out = JSObject()
        refused?.let { return out.put("refused", it) }
        network?.let { out.put("network", it.networkHandle.toString()) }
        iface?.let { out.put("interface", it) }
        return out
    }
}
