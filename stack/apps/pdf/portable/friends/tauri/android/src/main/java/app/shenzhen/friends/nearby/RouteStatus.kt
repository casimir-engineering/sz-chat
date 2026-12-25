// What the route planner needs to know about this phone (ADR 0027 § 1; read in szfriends-helper's
// nearby/platform_status.rs through tauri/src/nearby.rs): its networks, a VPN and what that VPN does to the app and the
// LAN, power. Everything comes from ConnectivityManager and the power and battery services, without location and
// without traffic of ours; what the system does not say is left out, never guessed.

package app.shenzhen.friends.nearby

import android.app.ActivityManager
import android.content.Context
import android.net.ConnectivityManager
import android.net.LinkProperties
import android.net.Network
import android.net.NetworkCapabilities
import android.net.RouteInfo
import android.os.BatteryManager
import android.os.Build
import android.os.PowerManager
import app.tauri.plugin.JSObject
import java.net.DatagramSocket
import java.net.Inet4Address
import java.net.Inet6Address
import java.net.InetAddress

object RouteStatus {
    /** The `route` object of `directWifiConnectivity`. */
    fun read(context: Context): JSObject {
        val out = JSObject()
        val manager = context.getSystemService(ConnectivityManager::class.java) ?: return out
        val active = manager.activeNetwork
        val activeCaps = active?.let { manager.getNetworkCapabilities(it) }
        @Suppress("DEPRECATION")
        val networks = manager.allNetworks.mapNotNull { n -> manager.getNetworkCapabilities(n)?.let { n to it } }
        val local = networks.firstOrNull { (_, c) ->
            c.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) || c.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET)
        }
        out.put("wifi", networks.any { (_, c) -> c.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) })
        out.put("ethernet", networks.any { (_, c) -> c.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET) })
        if (activeCaps != null) {
            out.put("validated", activeCaps.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED))
            out.put("metered", !activeCaps.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED))
            // Roaming, or data saver on for this app: the person wants nothing fetched unasked.
            val metered = !activeCaps.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED)
            val saver = manager.restrictBackgroundStatus == ConnectivityManager.RESTRICT_BACKGROUND_STATUS_ENABLED
            val roaming = Build.VERSION.SDK_INT >= 28 &&
                !activeCaps.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_ROAMING)
            out.put("limited", roaming || (metered && saver))
            // The system's default network is mobile data (none other, or a Wi-Fi it does not use for the Internet).
            out.put("defaultCellular", activeCaps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR))
            out.put("cellular", networks.any { (_, c) ->
                c.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR) &&
                    c.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
            })
        }
        val localProperties = local?.let { manager.getLinkProperties(it.first) }
        val lanAddress = localProperties?.let { lan4(it, out) }
        localProperties?.linkAddresses?.map { it.address }?.firstOrNull { a ->
            a is Inet6Address && !a.isLinkLocalAddress && !a.isSiteLocalAddress && !a.isLoopbackAddress &&
                (a.address[0].toInt() and 0xfe) != 0xfc
        }?.let { out.put("lan6", it.hostAddress) }
        networks.firstOrNull { (_, c) -> c.hasTransport(NetworkCapabilities.TRANSPORT_VPN) }?.let { (network, caps) ->
            val underlying = networks.firstOrNull { (_, c) ->
                !c.hasTransport(NetworkCapabilities.TRANSPORT_VPN) &&
                    c.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
            }?.first
            out.put("vpn", vpn(manager, network, caps, activeCaps, lanAddress, underlying))
        }
        power(context, out)
        return out
    }

    /** The phone's IPv4 network on its Wi-Fi or cable: address, prefix and gateway; the address back. */
    private fun lan4(properties: LinkProperties, out: JSObject): InetAddress? {
        val link = properties.linkAddresses.firstOrNull { it.address is Inet4Address } ?: return null
        val gateway = properties.routes.firstOrNull { it.isDefaultRoute && it.gateway is Inet4Address }?.gateway
        val lan = JSObject().put("address", link.address.hostAddress).put("prefix", link.prefixLength)
        gateway?.let { lan.put("gateway", it.hostAddress) }
        out.put("lan4", lan)
        return link.address
    }

    /**
     * The VPN: full when it holds the default route, split otherwise; excluded when the app's default network is not
     * the VPN (the VPN leaves this app out); the LAN blocked when the VPN's most specific route to the LAN's address
     * sends it into the tunnel (Android 13 and later read route types: a "throw" route lets it out); bypassable when
     * the app may go around it (`bypassable`). While the Wi-Fi has no IPv4 address (between networks, or as Android
     * brings one up), the LAN counts as blocked when the VPN takes every private IPv4 range into the tunnel: left
     * out, the core read it as open and dialed the LAN through the tunnel.
     */
    private fun vpn(
        manager: ConnectivityManager,
        network: Network,
        caps: NetworkCapabilities,
        activeCaps: NetworkCapabilities?,
        lanAddress: InetAddress?,
        underlying: Network?,
    ): JSObject {
        val properties = manager.getLinkProperties(network)
        val routes = properties?.routes.orEmpty()
        val full = routes.any { it.isDefaultRoute && (Build.VERSION.SDK_INT < 33 || it.type == RouteInfo.RTN_UNICAST) }
        val excluded = activeCaps != null && !activeCaps.hasTransport(NetworkCapabilities.TRANSPORT_VPN)
        val vpn = JSObject().put("kind", if (full) "full" else "split").put("excluded", excluded)
        properties?.interfaceName?.let { vpn.put("interfaces", it) }
        if (!excluded) bypassable(caps, underlying)?.let { vpn.put("bypassable", it) }
        if (!excluded) {
            val into = { address: InetAddress ->
                val best = routes.filter { it.matches(address) }.maxByOrNull { it.destination.prefixLength }
                best != null && (Build.VERSION.SDK_INT < 33 || best.type == RouteInfo.RTN_UNICAST)
            }
            vpn.put("lanBlocked", if (lanAddress != null) into(lanAddress) else PRIVATE_IPV4.all(into))
        }
        return vpn
    }

    /** One address in each private IPv4 range (10/8, 172.16/12, 192.168/16): where a LAN's address would be. */
    private val PRIVATE_IPV4: List<InetAddress> = listOf(
        byteArrayOf(10, 0, 0, 1),
        byteArrayOf(172.toByte(), 16, 0, 1),
        byteArrayOf(192.toByte(), 168.toByte(), 0, 1),
    ).map { InetAddress.getByAddress(it) }

    /**
     * Whether this app may send around the VPN, on its own Wi-Fi or cellular network (ADR 0027 § 1, `vpn` bit 0).
     * VpnTransportInfo.isBypassable is a system API, but the VPN network's transport info, which apps get, says it in
     * its text from Android 14 ("bypassable=false"). Before that, or when the text does not say: a socket bound to
     * the network under the VPN, which the system refuses (EPERM) when the VPN keeps this app in. No packet is sent.
     * Null when neither can tell (no network under the VPN): left out, read as not bypassable as before.
     */
    private fun bypassable(caps: NetworkCapabilities, underlying: Network?): Boolean? {
        if (Build.VERSION.SDK_INT >= 29) {
            val said = Regex("""bypassable=(true|false)""").find(caps.transportInfo?.toString().orEmpty())
            if (said != null) return said.groupValues[1] == "true"
        }
        if (underlying == null) return null
        return try {
            DatagramSocket().use { socket ->
                underlying.bindSocket(socket)
                true
            }
        } catch (error: java.io.IOException) {
            if (error.message?.contains("EPERM") == true) false else null
        } catch (error: SecurityException) {
            null
        }
    }

    /** Power: saver on, charging, battery level, and whether the app is in the background. */
    private fun power(context: Context, out: JSObject) {
        context.getSystemService(PowerManager::class.java)?.let { out.put("lowPower", it.isPowerSaveMode) }
        context.getSystemService(BatteryManager::class.java)?.let { battery ->
            out.put("charging", battery.isCharging)
            val level = battery.getIntProperty(BatteryManager.BATTERY_PROPERTY_CAPACITY)
            if (level in 0..100) out.put("battery", level)
        }
        val state = ActivityManager.RunningAppProcessInfo()
        ActivityManager.getMyMemoryState(state)
        out.put("background", state.importance > ActivityManager.RunningAppProcessInfo.IMPORTANCE_FOREGROUND)
    }
}
