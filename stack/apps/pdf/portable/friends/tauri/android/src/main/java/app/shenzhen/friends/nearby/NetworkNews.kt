// Says when this phone's networks changed or the app came to the front, so that the core need not read RouteStatus every
// second while the app is in the background (tauri/src/nearby.rs). A Wi-Fi's signal and speed change all the time and
// are no news: only what RouteStatus reads is compared.

package app.shenzhen.friends.nearby

import android.app.Activity
import android.app.Application
import android.net.ConnectivityManager
import android.net.LinkProperties
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.os.Bundle
import java.util.concurrent.ConcurrentHashMap

object NetworkNews {
    @Volatile private var tell: () -> Unit = {}
    private var started = false

    @Synchronized
    fun start(app: Application, news: () -> Unit) {
        tell = news
        if (started) return
        val manager = app.getSystemService(ConnectivityManager::class.java) ?: error("no ConnectivityManager")
        // Every network, a VPN too.
        val every = NetworkRequest.Builder().removeCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN).build()
        manager.registerNetworkCallback(every, Networks())
        manager.registerDefaultNetworkCallback(Networks())
        app.registerActivityLifecycleCallbacks(Front)
        started = true
    }

    private class Networks : ConnectivityManager.NetworkCallback() {
        private val known = ConcurrentHashMap<Network, List<Boolean>>()
        private val links = ConcurrentHashMap<Network, LinkProperties>()

        override fun onAvailable(network: Network) = tell()

        override fun onLost(network: Network) {
            known.remove(network)
            links.remove(network)
            tell()
        }

        override fun onCapabilitiesChanged(network: Network, capabilities: NetworkCapabilities) {
            val now = TRANSPORTS.map(capabilities::hasTransport) + READ.map(capabilities::hasCapability)
            if (known.put(network, now) != now) tell()
        }

        override fun onLinkPropertiesChanged(network: Network, properties: LinkProperties) {
            if (links.put(network, properties) != properties) tell()
        }
    }

    private val TRANSPORTS = listOf(
        NetworkCapabilities.TRANSPORT_WIFI, NetworkCapabilities.TRANSPORT_CELLULAR,
        NetworkCapabilities.TRANSPORT_ETHERNET, NetworkCapabilities.TRANSPORT_VPN,
    )
    private val READ = listOf(
        NetworkCapabilities.NET_CAPABILITY_INTERNET, NetworkCapabilities.NET_CAPABILITY_VALIDATED,
        NetworkCapabilities.NET_CAPABILITY_NOT_METERED,
    )

    private object Front : Application.ActivityLifecycleCallbacks {
        override fun onActivityStarted(activity: Activity) = tell()
        override fun onActivityResumed(activity: Activity) = tell()
        override fun onActivityCreated(activity: Activity, savedInstanceState: Bundle?) {}
        override fun onActivityPaused(activity: Activity) {}
        override fun onActivityStopped(activity: Activity) {}
        override fun onActivitySaveInstanceState(activity: Activity, outState: Bundle) {}
        override fun onActivityDestroyed(activity: Activity) {}
    }
}
