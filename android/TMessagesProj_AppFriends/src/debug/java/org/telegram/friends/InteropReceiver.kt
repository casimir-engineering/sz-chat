package org.telegram.friends

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.net.nsd.NsdServiceInfo
import android.os.Build
import app.shenzhen.friends.embed.SZFriends
import app.shenzhen.friends.nearby.NearbyPlugin
import app.shenzhen.friends.nearby.NsdDiscovery
import app.shenzhen.friends.plugin.FriendsHost
import org.json.JSONArray
import java.net.InetAddress
import java.util.Base64

/**
 * Debug APK only. The iOS simulator's Bonjour records cannot reach an AVD.
 * Substitute the actual simulator TXT bytes and a test-only adb reverse port
 * at NSD's resolution callback. All discovery matching, handshakes and data
 * still run through the real helper. Never advertise fixtures on the LAN.
 */
class InteropReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (!BuildConfig.DEBUG || Build.HARDWARE !in setOf("ranchu", "goldfish")) return
        val encoded = intent.getStringExtra("records")?.takeIf { it.length in 1..16384 } ?: return
        resultCode = runCatching {
            val array = JSONArray(String(Base64.getUrlDecoder().decode(encoded), Charsets.UTF_8))
            require(array.length() <= 8)
            val records = List(array.length()) { index ->
                val row = array.getJSONObject(index)
                val name = row.getString("name")
                require(Regex("[0-9a-f]{16}").matches(name))
                val fields = row.getJSONArray("txt")
                require(fields.length() in 1..5)
                val service = NsdServiceInfo().apply {
                    serviceName = name
                    serviceType = "_szfriends._tcp"
                    port = row.getInt("port").also { require(it in 1024..65535) }
                    val local = InetAddress.getByAddress(byteArrayOf(127, 0, 0, 1))
                    if (Build.VERSION.SDK_INT >= 34) hostAddresses = listOf(local)
                    else @Suppress("DEPRECATION") setHost(local)
                    for (i in 0 until fields.length()) {
                        val pair = fields.getJSONArray(i)
                        val key = pair.getString(0)
                        if (key == "q") continue // Only TCP can cross the emulator bridge.
                        require(key in setOf("v", "p", "t", "c"))
                        val hex = pair.getString(1)
                        require(hex.length in 2..504 && hex.length % 2 == 0)
                        val text = hex.chunked(2).map { it.toInt(16).toChar() }.joinToString("")
                        require(Regex("[0-9a-f]+").matches(text))
                        setAttribute(key, text)
                    }
                }
                require(service.attributes["v"]?.contentEquals(byteArrayOf(49)) == true)
                service
            }
            if (!FriendsHost.ready.value) return@runCatching 2
            val plugin = SZFriends::class.java.getDeclaredField("plugin").apply { isAccessible = true }
                .get(SZFriends) ?: return@runCatching 2
            val nsd = NearbyPlugin::class.java.getDeclaredField("nsd").apply { isAccessible = true }
                .get(plugin) as NsdDiscovery
            val type = NsdDiscovery::class.java
            synchronized(nsd) {
                if (type.getDeclaredField("channel").apply { isAccessible = true }.get(nsd) == null)
                    return@runCatching 2
                val report = type.getDeclaredMethod("report", NsdServiceInfo::class.java).apply { isAccessible = true }
                val lost = type.getDeclaredMethod("lost", String::class.java).apply { isAccessible = true }
                val current = records.map { it.serviceName }.toSet()
                for (name in previous - current) lost.invoke(nsd, name)
                for (record in records) report.invoke(nsd, record)
                previous = current
                1
            }
        }.getOrDefault(0)
    }

    private companion object { var previous = emptySet<String>() }
}
