// Bluetooth for the core (ADR 0004, ADR 0015 § 9): the radio the core's Bluetooth adapter drives. It advertises the
// Friends service (while visible, the public UUID first and the service UUID in the scan response: two 128-bit UUIDs
// do not fit one legacy advertisement),
// serves the presence characteristics from a GATT server, scans for the service, reads each device's values in one
// short connection, and listens and connects on LE L2CAP channels (Android 10 and later; before that it only finds
// people, and another route carries the session). It never turns the radio on or off.

package app.shenzhen.friends.nearby

import android.annotation.SuppressLint
import android.app.Application
import android.bluetooth.BluetoothAdapter
import android.bluetooth.BluetoothDevice
import android.bluetooth.BluetoothGatt
import android.bluetooth.BluetoothGattCallback
import android.bluetooth.BluetoothGattCharacteristic
import android.bluetooth.BluetoothGattServer
import android.bluetooth.BluetoothGattServerCallback
import android.bluetooth.BluetoothGattService
import android.bluetooth.BluetoothManager
import android.bluetooth.BluetoothProfile
import android.bluetooth.BluetoothServerSocket
import android.bluetooth.BluetoothSocket
import android.bluetooth.le.AdvertiseCallback
import android.bluetooth.le.AdvertiseData
import android.bluetooth.le.AdvertiseSettings
import android.bluetooth.le.AdvertisingSet
import android.bluetooth.le.AdvertisingSetCallback
import android.bluetooth.le.AdvertisingSetParameters
import android.bluetooth.le.ScanCallback
import android.bluetooth.le.ScanFilter
import android.bluetooth.le.ScanResult
import android.bluetooth.le.ScanSettings
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.ParcelUuid
import android.os.SystemClock
import android.util.Log
import app.tauri.plugin.Channel
import app.tauri.plugin.JSArray
import app.tauri.plugin.JSObject
import java.util.concurrent.ConcurrentHashMap

/** One line per radio event worth seeing in `adb logcat -s SZFriendsBle` (scripts/friends/ble-hardware-check.sh). */
private const val TAG = "SZFriendsBle"

/** How often the advertisement is switched off and on again (advertise): a Mac scans afresh every 30 s. */
private const val REARM_MS = 20_000L

@SuppressLint("MissingPermission") // Every call follows the person's grant: NearbyPlugin powers up only then.
class BleRadio(private val context: Context) {
    private val manager = context.getSystemService(Context.BLUETOOTH_SERVICE) as BluetoothManager?
    private val adapter: BluetoothAdapter? get() = manager?.adapter
    private val handler = Handler(Looper.getMainLooper())
    private val links = BleLinkSpeed(context, handler)

    /** Whether this phone has Bluetooth LE at all. */
    val present: Boolean
        get() = context.packageManager.hasSystemFeature(PackageManager.FEATURE_BLUETOOTH_LE) && adapter != null

    @Volatile private var channel: Channel? = null
    @Volatile private var radioSession = Any()
    @Volatile private var presence = ByteArray(0)
    @Volatile private var publicValue: ByteArray? = null
    private var receiver: BroadcastReceiver? = null
    private val registration = BleGattRegistration<BluetoothGattServer>(
        open = ::openServer,
        add = { server, entry ->
            val service = if (entry == BleGattRegistration.Entry.SPACER) spacerService() else friendsService()
            runCatching { server.addService(service) }.getOrDefault(false).also {
                if (!it) Log.w(TAG, "GATT service $entry registration rejected")
            }
        },
        close = { server -> runCatching { server.close() } },
        later = { delay, action -> handler.postDelayed({ synchronized(this) { action() } }, delay) },
        advertise = ::startAdvertising,
    )
    /** The running advertisement: an AdvertisingSetCallback on Android 8 and later, an AdvertiseCallback before. */
    private var advertising: Any? = null
    private var advertisingSet: AdvertisingSet? = null
    private val rearm = Runnable { rearmAdvertising() }
    private var advertisedPublic = false
    private var scanning: ScanCallback? = null
    private var scansFully = false
    private var scanStoppedAt = -1_000L
    /** The interval the advertising set was last given. */
    private var interval = 0
    private val channels = ConcurrentHashMap<Int, BluetoothServerSocket>()
    /** When each device was last reported, and with which public flag: scans report devices many times a second. */
    private val reported = ConcurrentHashMap<String, Pair<Boolean, Long>>()

    private fun send(event: JSObject) {
        channel?.send(event)
    }

    fun reportPower(power: String) = send(JSObject().put("kind", "power").put("power", power))

    private fun power(): String = when {
        adapter == null -> "unsupported"
        adapter?.isEnabled == true -> "on"
        else -> "off"
    }

    @Synchronized
    fun attach(channel: Channel) {
        this.channel = channel
    }

    /** After the person's grant. Reports the radio's state now and whenever it changes. */
    @Synchronized
    fun powerUp() {
        if (receiver == null) {
            val watcher = object : BroadcastReceiver() {
                override fun onReceive(context: Context, intent: Intent) {
                    val on = intent.getIntExtra(BluetoothAdapter.EXTRA_STATE, 0) == BluetoothAdapter.STATE_ON
                    val off = intent.getIntExtra(BluetoothAdapter.EXTRA_STATE, 0) == BluetoothAdapter.STATE_OFF
                    synchronized(this@BleRadio) {
                        if (receiver !== this) return
                        if (on) registration.start()
                        if (off) forgetRadioSide()
                        if (on || off) reportPower(if (on) "on" else "off")
                    }
                }
            }
            context.registerReceiver(watcher, IntentFilter(BluetoothAdapter.ACTION_STATE_CHANGED))
            receiver = watcher
            (context.applicationContext as? Application)?.let(BleEffort::watch)
            BleEffort.raised = { handler.post { lookHarder() } }
        }
        val state = power()
        if (state == "on") registration.start()
        reportPower(state)
    }

    @Synchronized
    fun powerDown() {
        forgetRadioSide()
        receiver?.let { runCatching { context.unregisterReceiver(it) } }
        receiver = null
        channel = null
    }

    @Synchronized
    private fun forgetRadioSide() {
        radioSession = Any()
        stopScanning()
        stopAdvertising()
        for (socket in channels.values) runCatching { socket.close() }
        channels.clear()
        registration.stop()
        presence = ByteArray(0)
        publicValue = null
        Streams.closeAll()
    }

    private fun openServer(attempt: Any) {
        val callback = object : BluetoothGattServerCallback() {
            override fun onServiceAdded(status: Int, service: BluetoothGattService) {
                Log.i(TAG, "service ${service.uuid.toString().take(8)} at handle ${service.instanceId} status=$status")
                val entry = when (service.uuid) {
                    SPACER -> BleGattRegistration.Entry.SPACER
                    SERVICE -> BleGattRegistration.Entry.FRIENDS
                    else -> return
                }
                synchronized(this@BleRadio) {
                    registration.added(attempt, entry, status == BluetoothGatt.GATT_SUCCESS)
                }
            }

            override fun onCharacteristicReadRequest(
                device: BluetoothDevice, requestId: Int, offset: Int, characteristic: BluetoothGattCharacteristic
            ) {
                val (gatt, value) = synchronized(this@BleRadio) {
                    val active = registration.forRead(attempt) ?: return
                    active to when (characteristic.uuid) {
                        PRESENCE_CHARACTERISTIC -> presence
                        PUBLIC_CHARACTERISTIC -> publicValue ?: ByteArray(0)
                        else -> ByteArray(0)
                    }
                }
                Log.i(TAG, "served ${characteristic.uuid.toString().take(8)} to ${logName(device.address)} offset=$offset size=${value.size}")
                runCatching {
                    if (offset !in 0..value.size) {
                        gatt.sendResponse(device, requestId, BluetoothGatt.GATT_INVALID_OFFSET, offset, null)
                    } else {
                        val rest = value.copyOfRange(offset, value.size)
                        gatt.sendResponse(device, requestId, BluetoothGatt.GATT_SUCCESS, offset, rest)
                    }
                }
            }
        }
        // Android can block opening the server. Never hold the radio lock or main thread while waiting.
        Thread({
            val opened = runCatching { manager?.openGattServer(context, callback) }.getOrNull()
            if (opened == null) Log.w(TAG, "could not open GATT server")
            synchronized(this@BleRadio) { registration.opened(attempt, opened) }
        }, "szfriends-gatt-server").start()
    }

    @Synchronized
    fun startScanning() {
        val scanner = adapter?.bluetoothLeScanner ?: return
        // A search that begins. One that runs is started afresh every 30 s by the core, and then only goes on.
        if (scanning == null && SystemClock.elapsedRealtime() - scanStoppedAt >= 1_000) {
            // A cached phone can keep scanning slowly across periodic restarts.
            // Keep first discovery, foreground work and explicit holds at their usual effort.
            val cachedRestart = scanStoppedAt >= 0 && !BleEffort.full && runCatching {
                val state = android.app.ActivityManager.RunningAppProcessInfo()
                android.app.ActivityManager.getMyMemoryState(state)
                state.importance == android.app.ActivityManager.RunningAppProcessInfo.IMPORTANCE_CACHED
            }.getOrDefault(false)
            if (!cachedRestart) BleEffort.begin()
        }
        stopScanning()
        reported.clear()
        val callback = object : ScanCallback() {
            override fun onScanResult(type: Int, result: ScanResult) {
                val uuids = result.scanRecord?.serviceUuids.orEmpty()
                if (ParcelUuid(SERVICE) !in uuids && ParcelUuid(PUBLIC) !in uuids) return
                val public = ParcelUuid(PUBLIC) in uuids || moreUuidsElsewhere(result.scanRecord?.bytes)
                val address = result.device.address
                val now = System.currentTimeMillis()
                val last = reported[address]
                if (last != null && last.first == public && now - last.second < 10_000) return
                if (last == null || last.first != public) {
                    Log.i(TAG, "nearby advertisement seen")
                }
                reported[address] = Pair(public, now)
                send(JSObject().put("kind", "discovered").put("peripheral", address).put("public", public))
            }

            override fun onScanFailed(errorCode: Int) {
                Log.w(TAG, "scan failed: $errorCode")
            }
        }
        // Either UUID: a visible phone puts the public UUID first and the service UUID in its scan response.
        val filters = listOf(SERVICE, PUBLIC).map { ScanFilter.Builder().setServiceUuid(ParcelUuid(it)).build() }
        val full = BleEffort.full
        val mode = if (full) ScanSettings.SCAN_MODE_BALANCED else ScanSettings.SCAN_MODE_LOW_POWER
        val settings = ScanSettings.Builder().setScanMode(mode).build()
        scanner.startScan(filters, settings, callback)
        scanning = callback
        scansFully = full
        Log.i(TAG, if (full) "scanning" else "scanning less often")
    }

    @Synchronized
    fun stopScanning() {
        scanning?.let { callback ->
            runCatching { adapter?.bluetoothLeScanner?.stopScan(callback) }
            scanStoppedAt = SystemClock.elapsedRealtime()
        }
        scanning = null
    }

    /** Somebody waits for what is around, as when the app came to the front. */
    @Synchronized
    private fun lookHarder() {
        if (scanning != null && !scansFully) runCatching { startScanning() }.onFailure { Log.w(TAG, "could not search again: $it") }
        if (advertisingSet != null && interval != wantedInterval()) {
            handler.removeCallbacks(rearm)
            rearmAdvertising()
        }
    }

    private fun wantedInterval() =
        if (BleEffort.full || advertisedPublic) AdvertisingSetParameters.INTERVAL_MEDIUM else AdvertisingSetParameters.INTERVAL_HIGH

    private fun setParameters() = AdvertisingSetParameters.Builder()
        .setLegacyMode(true)
        .setConnectable(true)
        .setScannable(true)
        .setInterval(interval)
        .setTxPowerLevel(AdvertisingSetParameters.TX_POWER_MEDIUM)
        .build()

    /** Serves both values from now on; advertises again only when the public UUID comes or goes. */
    @Synchronized
    fun advertise(presence: ByteArray, publicValue: ByteArray?) {
        this.presence = presence
        this.publicValue = publicValue
        registration.requestAdvertising()
    }

    private fun startAdvertising() {
        val public = publicValue != null
        if (advertising != null && advertisedPublic == public) return
        stopBroadcast()
        val advertiser = adapter?.bluetoothLeAdvertiser ?: return registration.advertisingFailed()
        val settings = AdvertiseSettings.Builder()
            .setAdvertiseMode(AdvertiseSettings.ADVERTISE_MODE_BALANCED)
            .setTxPowerLevel(AdvertiseSettings.ADVERTISE_TX_POWER_MEDIUM)
            .setConnectable(true)
            .build()
        // Two 128-bit UUIDs do not fit one legacy advertisement, so one goes in the scan response. While visible the
        // public UUID is the one in the advertisement: a Mac scanning without duplicates reports a device once, from
        // its first advertisement, and never saw a public UUID that came only in the scan response, so it never
        // listed a visible phone. Every Friends scanner looks for either UUID; the GATT service is the same.
        val (first, second) = if (public) PUBLIC to SERVICE else SERVICE to null
        val data = AdvertiseData.Builder().addServiceUuid(ParcelUuid(first)).setIncludeDeviceName(false).build()
        val response = AdvertiseData.Builder().apply { if (second != null) addServiceUuid(ParcelUuid(second)) }.build()
        advertisedPublic = public
        if (Build.VERSION.SDK_INT < 26) {
            val callback = object : AdvertiseCallback() {
                override fun onStartSuccess(settingsInEffect: AdvertiseSettings) {
                    Log.i(TAG, "advertising public=$public")
                }

                override fun onStartFailure(errorCode: Int) {
                    Log.w(TAG, "advertising failed: $errorCode public=$public")
                    broadcastFailed(this)
                }
            }
            advertising = callback
            runCatching { advertiser.startAdvertising(settings, data, response, callback) }
                .onFailure { broadcastFailed(callback) }
            return
        }
        // One advertising set, kept, so it can be switched off and on again with the same address: on the Boox Note
        // Air4 C the advertisement went off the air seconds after it started (once devices had connected to read it)
        // while Android still listed it as running, so no one found the tablet over Bluetooth until the next window
        // restarted it 15 minutes later (2026-12-03). Re-arming it every REARM_MS keeps it on the air; the address
        // stays, so those who read it keep their copy instead of reading again.
        interval = wantedInterval()
        val parameters = setParameters()
        val callback = object : AdvertisingSetCallback() {
            override fun onAdvertisingSetStarted(set: AdvertisingSet?, txPower: Int, status: Int) {
                synchronized(this@BleRadio) {
                    if (advertising !== this) {
                        // Stopped or replaced while starting.
                        runCatching { adapter?.bluetoothLeAdvertiser?.stopAdvertisingSet(this) }
                        return
                    }
                    if (status != AdvertisingSetCallback.ADVERTISE_SUCCESS || set == null) {
                        Log.w(TAG, "advertising failed: $status public=$public")
                        broadcastFailed(this)
                        return
                    }
                    advertisingSet = set
                    Log.i(TAG, "advertising public=$public")
                    handler.removeCallbacks(rearm)
                    handler.postDelayed(rearm, REARM_MS)
                }
            }

            override fun onAdvertisingEnabled(set: AdvertisingSet, enable: Boolean, status: Int) {
                // Off, then on again (rearmAdvertising).
                if (!enable) synchronized(this@BleRadio) {
                    if (advertisingSet !== set) return
                    val wanted = wantedInterval()
                    // Only a set that is off takes another interval. If no answer comes, the next round switches it on.
                    if (interval != wanted) {
                        interval = wanted
                        if (runCatching { set.setAdvertisingParameters(setParameters()) }.isSuccess) return
                    }
                    runCatching { set.enableAdvertising(true, 0, 0) }
                }
            }

            override fun onAdvertisingParametersUpdated(set: AdvertisingSet, txPower: Int, status: Int) {
                Log.i(TAG, "advertising interval $interval status=$status")
                synchronized(this@BleRadio) {
                    if (advertisingSet !== set) return
                    if (status != AdvertisingSetCallback.ADVERTISE_SUCCESS) interval = 0 // Again at the next round.
                    runCatching { set.enableAdvertising(true, 0, 0) }
                }
            }
        }
        advertising = callback
        runCatching { advertiser.startAdvertisingSet(parameters, data, response, null, null, callback) }
            .onFailure { broadcastFailed(callback) }
    }

    @Synchronized
    private fun broadcastFailed(callback: Any) {
        if (advertising !== callback) return
        stopBroadcast()
        registration.advertisingFailed()
    }

    @Synchronized
    private fun rearmAdvertising() {
        val set = advertisingSet ?: return
        runCatching { set.enableAdvertising(false, 0, 0) }.onFailure { Log.w(TAG, "advertising: re-arm failed: $it") }
        handler.postDelayed(rearm, REARM_MS)
    }

    @Synchronized
    fun stopAdvertising() {
        registration.stopAdvertising()
        stopBroadcast()
    }

    private fun stopBroadcast() {
        handler.removeCallbacks(rearm)
        when (val callback = advertising) {
            is AdvertiseCallback -> runCatching { adapter?.bluetoothLeAdvertiser?.stopAdvertising(callback) }
            is AdvertisingSetCallback -> runCatching { adapter?.bluetoothLeAdvertiser?.stopAdvertisingSet(callback) }
        }
        advertising = null
        advertisingSet = null
    }

    /** A new L2CAP channel; Android 9 and older have none, which the core hears as psm 0. */
    fun publish(public: Boolean) {
        val radio = adapter
        if (Build.VERSION.SDK_INT < 29 || radio == null) {
            send(JSObject().put("kind", "published").put("psm", 0).put("public", public))
            return
        }
        Thread({
            val socket = runCatching { radio.listenUsingInsecureL2capChannel() }.getOrNull()
            val psm = socket?.psm ?: 0
            if (socket != null) channels[psm] = socket
            Log.i(TAG, "published psm=$psm public=$public")
            send(JSObject().put("kind", "published").put("psm", psm).put("public", public))
            val opened = channel
            while (socket != null && opened != null) {
                val accepted = runCatching { socket.accept() }.getOrNull() ?: break
                val link = links.accepted(accepted)
                val owner = java.io.Closeable {
                    runCatching { accepted.close() }
                    runCatching { link.close() }
                }
                val id = Streams.add(accepted.inputStream, accepted.outputStream, owner, opened, link::moved)
                val peer = accepted.remoteDevice?.address
                Log.i(TAG, "accepted channel from ${logName(peer)} public=$public")
                send(JSObject().put("kind", "accepted").put("stream", id).put("public", public).put("peer", peer))
            }
        }, "szfriends-l2cap-listen").start()
    }

    fun unpublish(psm: Int) {
        channels.remove(psm)?.let { runCatching { it.close() } }
    }

    // On multi-app hosts getService(SERVICE) returns just the first publisher.
    // Dialling touches each presence characteristic so the owner of the selected
    // PSM has served this central, even when it was the last instance.
    private fun BluetoothGatt.instances(includePublic: Boolean) = services.asSequence()
        .filter { it.uuid == SERVICE }
        .map {
            val publicValue = if (includePublic) it.getCharacteristic(PUBLIC_CHARACTERISTIC) else null
            it.getCharacteristic(PRESENCE_CHARACTERISTIC) to publicValue
        }

    /** Both values in one short connection; nothing read is reported as a failed read. */
    fun read(peripheral: String, public: Boolean) {
        readAttempt(peripheral, channel ?: return, radioSession, BleReadBudget(SystemClock.elapsedRealtime()))
    }

    private fun readAttempt(peripheral: String, reports: Channel, session: Any, budget: BleReadBudget) {
        if (channel !== reports || session !== radioSession) return
        val device = runCatching { adapter?.getRemoteDevice(peripheral) }.getOrNull()
        if (device == null || links.copyingExcept(peripheral) || budget.remaining(SystemClock.elapsedRealtime()) == 0L) {
            reports.send(JSObject().put("kind", "read").put("peripheral", peripheral))
            return
        }
        var gatt: BluetoothGatt? = null
        val reads = BleGattReads<BluetoothGattCharacteristic>(
            read = { runCatching { gatt?.readCharacteristic(it) == true }.getOrDefault(false) },
            finished = { values ->
                runCatching { gatt?.disconnect() }
                runCatching { gatt?.close() }
                if (channel === reports && session === radioSession) {
                    if (budget.retryEmpty(values, SystemClock.elapsedRealtime())) {
                        // Let the previous ATT connection close before reconnecting.
                        // Do not report failure to the core until this attempt ends.
                        Log.i(TAG, "GATT discovery empty, retrying once")
                        handler.postDelayed({ readAttempt(peripheral, reports, session, budget) }, 450L)
                        return@BleGattReads
                    }
                    val event = JSObject().put("kind", "read").put("peripheral", peripheral)
                    if (values.size > 1) {
                        val services = JSArray()
                        for (entry in values) {
                            services.put(JSObject().put("value", hex(entry.hidden)).put("publicValue", hex(entry.publicValue)))
                        }
                        event.put("services", services)
                    } else {
                        val entry = values.firstOrNull()
                        event.put("value", hex(entry?.hidden)).put("publicValue", hex(entry?.publicValue))
                    }
                    if (values.none { it.hidden?.isNotEmpty() == true }) Log.w(TAG, "GATT discovery returned no presence")
                    reports.send(event)
                }
            },
        )
        val callback = object : BluetoothGattCallback() {
            override fun onConnectionStateChange(connected: BluetoothGatt, status: Int, state: Int) {
                when (state) {
                    BluetoothProfile.STATE_CONNECTED -> {
                        if (status != BluetoothGatt.GATT_SUCCESS || !runCatching { connected.discoverServices() }.getOrDefault(false)) {
                            reads.finish()
                        }
                    }
                    BluetoothProfile.STATE_DISCONNECTED -> reads.finish()
                }
            }

            override fun onServiceChanged(connected: BluetoothGatt) = reads.invalidated()

            override fun onServicesDiscovered(connected: BluetoothGatt, status: Int) {
                // CoreBluetooth may put a public UUID in its overflow area, invisible to Android.
                if (status == BluetoothGatt.GATT_SUCCESS) reads.start(connected.instances(true)) else reads.finish()
            }

            override fun onCharacteristicRead(
                connected: BluetoothGatt, characteristic: BluetoothGattCharacteristic, bytes: ByteArray, status: Int
            ) = reads.received(characteristic, bytes.takeIf { status == BluetoothGatt.GATT_SUCCESS })

            @Deprecated("Android 12 and older")
            @Suppress("DEPRECATION")
            override fun onCharacteristicRead(
                connected: BluetoothGatt, characteristic: BluetoothGattCharacteristic, status: Int
            ) = reads.received(characteristic, characteristic.value?.takeIf { status == BluetoothGatt.GATT_SUCCESS })
        }
        synchronized(reads) {
            gatt = runCatching { device.connectGatt(context, false, callback, BluetoothDevice.TRANSPORT_LE) }.getOrNull()
            if (gatt == null) return reads.finish()
        }
        handler.postDelayed({ reads.finish() }, budget.remaining(SystemClock.elapsedRealtime()))
    }

    /**
     * The channel a dial asked for, reported as opened with a stream or with none.
     *
     * The channel rides on a GATT connection that has read the Friends value first and stays up while the channel
     * lives. A Mac accepts an L2CAP channel only from a central its Friends service has already served on that link:
     * a bare connection to the PSM is rejected ("Could not find a session, endpoint or pipe"), which is what every
     * dial from a phone to a Mac got. Apple centrals never notice, because they always touch the GATT database
     * themselves when they connect.
     */
    fun open(peripheral: String, psm: Int, dial: Long) {
        val radio = adapter
        val device = runCatching { radio?.getRemoteDevice(peripheral) }.getOrNull()
        if (Build.VERSION.SDK_INT < 29 || radio == null || device == null) {
            send(JSObject().put("kind", "opened").put("dial", dial))
            return
        }
        // Not while another device's link carries a copy (BleLinkSpeed.copyingExcept): the dial fails at once.
        if (links.copyingExcept(peripheral)) {
            Log.i(TAG, "open ${logName(peripheral)} psm=$psm: not now, a copy is on another link")
            send(JSObject().put("kind", "opened").put("dial", dial))
            return
        }
        var settled = false
        var gatt: BluetoothGatt? = null
        /** Whether this phone asked for the ATT MTU before the channel (so the link need not ask again). */
        var mtuAsked = false
        fun closeGatt() {
            runCatching { gatt?.disconnect() }
            runCatching { gatt?.close() }
        }
        fun fail(why: String) {
            synchronized(this) {
                if (settled) return
                settled = true
            }
            Log.i(TAG, "open ${logName(peripheral)} psm=$psm failed: $why")
            closeGatt()
            send(JSObject().put("kind", "opened").put("dial", dial))
        }
        fun connectChannel() = Thread({
            val opened = channel
            // The Mac sets up its side of the link (it reads this phone's GATT database) right after the first read;
            // a channel asked for before that is refused like one with no GATT at all. So wait, and try once more.
            var socket: Result<BluetoothSocket> = Result.failure(IllegalStateException("not tried"))
            for (attempt in 1..3) {
                Thread.sleep(if (attempt == 1) 1_500L else 2_000L)
                if (settled) break
                socket = runCatching { device.createInsecureL2capChannel(psm).apply { connect() } }
                Log.i(TAG, "open ${logName(peripheral)} psm=$psm attempt $attempt: ${socket.exceptionOrNull()?.message ?: "ok"}")
                if (socket.isSuccess) break
            }
            val connected = socket.getOrNull()
            synchronized(this) {
                if (settled || connected == null || opened == null) {
                    runCatching { connected?.close() }
                    if (!settled) {
                        settled = true
                        closeGatt()
                        Log.i(TAG, "open ${logName(peripheral)} psm=$psm failed: ${socket.exceptionOrNull()?.message}")
                        send(JSObject().put("kind", "opened").put("dial", dial))
                    }
                    return@Thread
                }
                settled = true
            }
            val link = connected ?: return@Thread
            val reports = opened ?: return@Thread
            Log.i(TAG, "open ${logName(peripheral)} psm=$psm ok")
            val speed = links.dialled(gatt, link, peripheral, "open ${logName(peripheral)}", mtuAsked)
            val owner = java.io.Closeable {
                runCatching { link.close() }
                speed.close()
                closeGatt()
            }
            val id = Streams.add(link.inputStream, link.outputStream, owner, reports, speed::moved)
            send(JSObject().put("kind", "opened").put("dial", dial).put("stream", id))
        }, "szfriends-l2cap-open").start()

        var started = false
        fun startChannelOnce() {
            synchronized(this) {
                if (started || settled) return
                started = true
            }
            connectChannel()
        }
        val reads = BleGattReads<BluetoothGattCharacteristic>(
            read = { runCatching { gatt?.readCharacteristic(it) == true }.getOrDefault(false) },
            finished = { startChannelOnce() },
        )
        var discovering = false
        fun discover(connected: BluetoothGatt) {
            synchronized(this) {
                if (discovering) return
                discovering = true
            }
            if (!connected.discoverServices()) startChannelOnce()
        }
        val callback = object : BluetoothGattCallback() {
            override fun onConnectionStateChange(connected: BluetoothGatt, status: Int, state: Int) {
                when (state) {
                    BluetoothProfile.STATE_CONNECTED -> {
                        // Full-size packets before the channel: the MTU exchange is what makes Android lengthen its LE
                        // packets, and asked only once the channel was up it took effect seconds into a copy (the
                        // phone's data reached a Mac at 30 KB/s, then 80). Services after the answer, or after 2 s.
                        links.preferFastPhy(connected)
                        mtuAsked = runCatching { connected.requestMtu(517) }.getOrDefault(false)
                        if (mtuAsked) handler.postDelayed({ discover(connected) }, 2_000) else discover(connected)
                    }
                    BluetoothProfile.STATE_DISCONNECTED -> fail("disconnected (status $status)")
                }
            }

            override fun onServicesDiscovered(connected: BluetoothGatt, status: Int) {
                if (status == BluetoothGatt.GATT_SUCCESS) reads.start(connected.instances(false)) else reads.finish()
            }

            override fun onCharacteristicRead(
                connected: BluetoothGatt, characteristic: BluetoothGattCharacteristic, bytes: ByteArray, status: Int
            ) = reads.received(characteristic, null)

            @Deprecated("Android 12 and older")
            override fun onCharacteristicRead(
                connected: BluetoothGatt, characteristic: BluetoothGattCharacteristic, status: Int
            ) = reads.received(characteristic, null)

            override fun onPhyUpdate(connected: BluetoothGatt, txPhy: Int, rxPhy: Int, status: Int) {
                Log.i(TAG, "link open ${logName(peripheral)}: PHY tx $txPhy rx $rxPhy (status $status)")
            }

            override fun onMtuChanged(connected: BluetoothGatt, mtu: Int, status: Int) {
                Log.i(TAG, "link open ${logName(peripheral)}: MTU $mtu (status $status)")
                discover(connected)
            }

            @Suppress("unused") // called by the platform (noteInterval)
            fun onConnectionUpdated(connected: BluetoothGatt, interval: Int, latency: Int, timeout: Int, status: Int) =
                links.noteInterval(connected, interval, latency, status)
        }
        gatt = device.connectGatt(context, false, callback, BluetoothDevice.TRANSPORT_LE)
        if (gatt == null) return fail("no GATT connection")
        handler.postDelayed({ if (!started) fail("timed out") }, 10_000)
    }
}
