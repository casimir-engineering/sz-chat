// The Bluetooth links the L2CAP channels run on (BleRadio): the connection interval each one gets (fast while it
// carries a copy, low-power beside another link's copy, balanced otherwise), the LE 2M PHY, and a log line for what the
// stack granted (`adb logcat -s SZFriendsBle`).

package app.shenzhen.friends.nearby

import android.annotation.SuppressLint
import android.bluetooth.BluetoothDevice
import android.bluetooth.BluetoothGatt
import android.bluetooth.BluetoothGattCallback
import android.bluetooth.BluetoothProfile
import android.bluetooth.BluetoothSocket
import android.content.Context
import android.content.pm.ApplicationInfo
import android.os.Build
import android.os.Handler
import android.util.Log
import java.security.MessageDigest
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicBoolean

private const val TAG = "SZFriendsBle"

/** About half a second of a fast link (BleLinkSpeed.shrinkSendBuffer). */
private const val SEND_BUFFER_BYTES = 64 * 1024

/** A link this long after it opens without a copy's bytes goes to the balanced interval. */
private const val IDLE_MILLIS = 3_000L

/**
 * And this long after a copy's last bytes: a copy pauses for seconds (the sender waits for acknowledgements after a
 * stall, a pull asks for the next blocks), and a pause taken for the end dropped the link to 120 ms in mid-copy, where
 * the sender's pace learned 10 KB/s and stayed there (2026-12-04).
 */
private const val COPY_IDLE_MILLIS = 15_000L

/**
 * A link is fast only while it carries a copy: one read or write of [COPY_BYTES] or more, or [BURST_BYTES] within
 * [BURST_MILLIS]. A message, a HAVE or a keepalive is a few hundred bytes and goes fine at the balanced interval. A
 * single large write or read counts at once: a copy's pace follows what the radio carried, so on a slow link it may
 * never reach [BURST_BYTES] a second (it stayed at 120 ms so, 2026-12-04).
 */
private const val COPY_BYTES = 1024
private const val BURST_BYTES = 12 * 1024
private const val BURST_MILLIS = 1_000L

/**
 * The shortest interval CONNECTION_PRIORITY_BALANCED asks for (30 ms, in 1.25 ms units). Not LOW_POWER: a link at 100
 * to 120 ms took 1.5 to 1.8 s to become fast when a copy started, and the copy's pace, timing its first
 * acknowledgements, learned 10 KB/s from that (2026-12-04). An idle link at 30 ms costs the radio little; the 7.5 ms
 * links beside a copy were connections being set up, not idle ones.
 */
private const val BALANCED_INTERVAL_UNITS = 24

/**
 * The shortest interval CONNECTION_PRIORITY_LOW_POWER asks for (100 ms, in 1.25 ms units): every other link while one
 * carries a copy. The radio is one for all links, and each other link's connection events, every 30 ms at the
 * balanced interval, cut the copying link's events short.
 */
private const val LOW_POWER_INTERVAL_UNITS = 80

/** The longest interval CONNECTION_PRIORITY_HIGH asks for (15 ms, in 1.25 ms units). */
private const val FAST_INTERVAL_UNITS = 12

/** Whether log lines may name devices by their Bluetooth address: debuggable (test) builds only. */
@Volatile
private var namesDevices = false

/** A random salt per run, so a release build's log names a device the same way within one run and never across runs. */
private val salt = java.util.UUID.randomUUID().toString()

/**
 * A device as log lines name it: its address in a debuggable build, else a short hash of it, so a release build's
 * logcat never holds a Bluetooth address.
 */
internal fun logName(address: String?): String {
    if (address == null) return "?"
    if (namesDevices) return address
    val digest = MessageDigest.getInstance("SHA-256").digest((salt + address).toByteArray())
    return "device-" + digest.take(3).joinToString("") { "%02x".format(it) }
}

@SuppressLint("MissingPermission") // Only on channels BleRadio opened, after the person's grant.
internal class BleLinkSpeed(private val context: Context, private val handler: Handler) {
    init {
        namesDevices = (context.applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE) != 0
    }

    /** Each link's connection interval as the stack last reported it (1.25 ms units), by device address. */
    private val intervals = ConcurrentHashMap<String, Int>()

    /** The links carrying a copy now (fast). */
    private val copying: MutableSet<Link> = ConcurrentHashMap.newKeySet()

    /** Every link with a channel open. */
    private val live: MutableSet<Link> = ConcurrentHashMap.newKeySet()

    /** On the handler: a copy started or ended, so every other link steps aside for it or comes back. */
    private fun copiesChanged() {
        BleEffort.hold("copy", copying.isNotEmpty())
        for (link in live) link.settle()
    }

    /**
     * Whether a link with another device than [address] carries a copy: a connection to [address] waits. While a phone
     * tried to connect to two friends' devices that never answered (10 s each), its copy to its Mac fell from 55 to 14
     * KB/s and came back the moment they gave up (2026-12-04): a pending connection keeps the radio listening.
     */
    fun copyingExcept(address: String): Boolean = copying.any { it.address != address }

    /**
     * BluetoothGattCallback.onConnectionUpdated, hidden from the SDK but called on every callback: declared on ours
     * (not an override as far as the compiler knows) to learn the interval a link really got.
     */
    fun noteInterval(gatt: BluetoothGatt, interval: Int, latency: Int, status: Int) {
        val address = gatt.device?.address ?: return
        intervals[address] = interval
        Log.i(TAG, "link ${logName(address)}: interval ${interval * 1.25} ms, latency $latency (status $status)")
    }

    /**
     * A small send buffer under a channel's socket. What the core writes waits there for the radio, beyond the core's
     * reach: with the default (hundreds of KB), a phone sending a file pushed seconds of data ahead of its own asks and
     * HAVEs. The core keeps its messages ahead of file data in its own queues, so the less waits here, the sooner they
     * go. BluetoothSocket has no setter: its socket is reached by reflection where the platform allows it, and left
     * alone where not. Answers what was set, or why not.
     */
    private fun shrinkSendBuffer(socket: BluetoothSocket): String = runCatching {
        val field = BluetoothSocket::class.java.getDeclaredField("mSocket")
        field.isAccessible = true
        val local = field.get(socket) as android.net.LocalSocket
        val before = local.sendBufferSize
        local.sendBufferSize = SEND_BUFFER_BYTES
        "$before -> ${local.sendBufferSize}"
    }.getOrElse { it.javaClass.simpleName }

    /**
     * One channel's link: fast while it carries a copy ([moved]), at the balanced interval otherwise: from
     * [IDLE_MILLIS] after it opens, and again [COPY_IDLE_MILLIS] after the copy's bytes stop. The radio is one for
     * every link: a phone held links to four friends' devices beside the one copying to its Mac (2026-12-04), and a
     * message, a HAVE or a keepalive on one of them no longer makes it fast.
     *
     * The central decides the interval. CONNECTION_PRIORITY_HIGH asks for 11.25 to 15 ms: on a link this phone dialled
     * it gets 15 ms; on one a Mac dialled the Mac refuses it (Apple accepts only ranges from 15 ms up) and keeps 30 ms.
     * Measured 2026-11-28 (a POCO F7 and a MacBook Pro): 85 to 98 KB/s each way on a link this phone dialled, 20 to
     * 57 KB/s on one the Mac dialled, so a Mac waits for an Android phone to dial it (the Mac's +PhoneDials).
     * BluetoothGatt.requestLeConnectionUpdate, which could ask a Mac for exactly 15 ms, is not there for apps on this
     * phone (NoSuchMethodException).
     */
    inner class Link(private val why: String, val address: String?) :
        java.io.Closeable {
        @Volatile private var gatt: BluetoothGatt? = null
        /** What else ends with the link (an accepted link's own GATT client). */
        @Volatile var alsoClose: (() -> Unit)? = null
        @Volatile private var lastMoved = 0L
        /** The bytes counted towards [BURST_BYTES] since [burstStart]. */
        private var burstStart = 0L
        private var burstBytes = 0
        @Volatile private var ended = false
        private val fast = AtomicBoolean(false)
        private val idleCheck = Runnable { checkIdle() }

        /**
         * The GATT connection the link is asked through, once it is up: the LE 2M PHY at once, the interval on use.
         * [mtuAsked]: this phone already asked for the MTU on it, before the channel opened.
         */
        fun attach(connected: BluetoothGatt, socket: BluetoothSocket, mtuAsked: Boolean = false) {
            if (ended) return
            gatt = connected
            if (!mtuAsked) preferFastPhy(connected)
            // The ATT MTU exchange is what makes Android lengthen this side's LE packets (Data Length Extension, 27 to
            // 251 bytes): the L2CAP channel alone never does. Without it a link this phone dialled sent the Mac 27-byte
            // packets, and the phone's data crossed at 9 to 26 KB/s while the Mac's came back at 85 (bluetoothd: "Rx
            // [27 -> 27]" on the phone's link, 2026-11-28). A Mac that dials asks for the MTU itself.
            val mtu = if (mtuAsked) "before the channel" else runCatching { connected.requestMtu(517) }.getOrNull()
            val buffer = shrinkSendBuffer(socket)
            val sizes = if (Build.VERSION.SDK_INT >= 29) {
                runCatching { "tx ${socket.maxTransmitPacketSize} rx ${socket.maxReceivePacketSize}" }.getOrDefault("?")
            } else "?"
            Log.i(TAG, "link $why: MTU asked $mtu, send buffer $buffer, packets $sizes")
            live.add(this)
            if (fast.get()) handler.post { askFast() } else handler.postDelayed(idleCheck, IDLE_MILLIS)
        }

        /** [bytes] went either way: cheap, called for every read and write. */
        fun moved(bytes: Int) {
            val now = System.nanoTime()
            synchronized(this) {
                if (now - burstStart > BURST_MILLIS * 1_000_000) {
                    burstStart = now
                    burstBytes = 0
                }
                burstBytes += bytes
                if (bytes < COPY_BYTES && burstBytes < BURST_BYTES) return
            }
            lastMoved = now
            if (!ended && fast.compareAndSet(false, true)) {
                copying.add(this)
                // Closed meanwhile, nothing else would take it out again.
                if (ended) copying.remove(this)
                handler.post {
                    handler.removeCallbacks(idleCheck)
                    askFast()
                    handler.postDelayed(idleCheck, COPY_IDLE_MILLIS)
                    copiesChanged()
                }
            }
        }

        private fun checkIdle() {
            if (ended) return
            val idle = (System.nanoTime() - lastMoved) / 1_000_000
            val limit = if (lastMoved == 0L) IDLE_MILLIS else COPY_IDLE_MILLIS
            if (idle < limit) {
                handler.postDelayed(idleCheck, limit - idle)
                return
            }
            fast.set(false)
            copying.remove(this)
            relaxed = null
            settled = true
            settle()
            if (copying.isEmpty()) copiesChanged()
        }

        /** The priority last asked while not fast: LOW_POWER beside another link's copy, else BALANCED. */
        private var relaxed: Int? = null

        /** Past its first [IDLE_MILLIS], or its first copy: the link is set up and may be relaxed. */
        private var settled = false

        /**
         * On the handler, for a link without a copy of its own once its first [IDLE_MILLIS] are over: LOW_POWER while
         * another link carries a copy, BALANCED otherwise.
         */
        fun settle() {
            val connected = gatt ?: return
            if (ended || fast.get() || !settled) return
            val beside = copying.any { it !== this }
            val priority =
                if (beside) BluetoothGatt.CONNECTION_PRIORITY_LOW_POWER else BluetoothGatt.CONNECTION_PRIORITY_BALANCED
            if (relaxed == priority) return
            relaxed = priority
            val has = interval()
            if (!beside && has != null && has in BALANCED_INTERVAL_UNITS until LOW_POWER_INTERVAL_UNITS) return
            if (beside && has != null && has >= LOW_POWER_INTERVAL_UNITS) return
            val asked = runCatching { connected.requestConnectionPriority(priority) }
            val what = if (beside) "beside a copy, low-power" else "idle, balanced"
            Log.i(TAG, "link $why: $what priority ${asked.getOrNull()}")
        }

        private fun askFast() {
            val connected = gatt ?: return
            if (ended || !fast.get()) return
            if (interval()?.let { it <= FAST_INTERVAL_UNITS } == true) return
            val priority = runCatching { connected.requestConnectionPriority(BluetoothGatt.CONNECTION_PRIORITY_HIGH) }
            Log.i(TAG, "link $why: bytes moving, high priority ${priority.getOrNull()}")
        }

        /**
         * The interval the link runs at, when the stack has said. A request the link already meets is not sent: each
         * one is an LL procedure the other side must answer, and a Mac that left one unanswered let the phone's
         * controller drop the link 40 s later (status 34, LL response timeout). Every link this phone dialled to a Mac
         * it was not bonded with ended so, 40 s after a request for the 15 ms it already had (POCO F7, 2026-12-03).
         */
        private fun interval(): Int? = address?.let { intervals[it] }

        /** The channel ended: nothing more is asked, and the link's interval is forgotten. */
        override fun close() {
            ended = true
            live.remove(this)
            if (copying.remove(this)) handler.post { copiesChanged() }
            handler.removeCallbacks(idleCheck)
            address?.let { intervals.remove(it) }
            alsoClose?.invoke()
        }
    }

    /** The LE 2M PHY both ways, asked once a GATT connection is up. */
    fun preferFastPhy(connected: BluetoothGatt) {
        if (Build.VERSION.SDK_INT < 26) return
        runCatching {
            connected.setPreferredPhy(
                BluetoothDevice.PHY_LE_2M_MASK, BluetoothDevice.PHY_LE_2M_MASK, BluetoothDevice.PHY_OPTION_NO_PREFERRED
            )
        }
    }

    /** The link of a channel this phone opened as central, on the GATT connection it dialled through. */
    fun dialled(gatt: BluetoothGatt?, socket: BluetoothSocket, address: String, why: String, mtuAsked: Boolean): Link =
        Link(why, address).also { link -> gatt?.let { link.attach(it, socket, mtuAsked) } }

    /** A GATT client on the link the friend's central made, only to ask for the interval; closed with the channel. */
    @SuppressLint("MissingPermission")
    fun accepted(accepted: BluetoothSocket): Link {
        val device = accepted.remoteDevice
        val name = logName(device?.address)
        val link = Link("accepted from $name", device?.address)
        if (device == null) return link
        val callback = object : BluetoothGattCallback() {
            override fun onConnectionStateChange(connected: BluetoothGatt, status: Int, state: Int) {
                if (state == BluetoothProfile.STATE_CONNECTED) link.attach(connected, accepted)
            }

            override fun onPhyUpdate(connected: BluetoothGatt, txPhy: Int, rxPhy: Int, status: Int) {
                Log.i(TAG, "link accepted from $name: PHY tx $txPhy rx $rxPhy (status $status)")
            }

            override fun onMtuChanged(connected: BluetoothGatt, mtu: Int, status: Int) {
                Log.i(TAG, "link accepted from $name: MTU $mtu (status $status)")
            }

            @Suppress("unused") // called by the platform (noteInterval)
            fun onConnectionUpdated(connected: BluetoothGatt, interval: Int, latency: Int, timeout: Int, status: Int) =
                noteInterval(connected, interval, latency, status)
        }
        val gatt = runCatching { device.connectGatt(context, false, callback, BluetoothDevice.TRANSPORT_LE) }.getOrNull()
        link.alsoClose = { runCatching { gatt?.close() } }
        return link
    }
}
