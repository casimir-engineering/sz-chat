@file:Suppress("DEPRECATION", "OVERRIDE_DEPRECATION")

package org.telegram.friends

import android.annotation.SuppressLint
import android.app.Application
import android.bluetooth.*
import android.bluetooth.BluetoothGatt.GATT_SUCCESS
import android.bluetooth.le.*
import android.os.Build
import android.os.ParcelUuid
import android.os.SystemClock
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.*
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.collect
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap
import kotlin.random.Random

/** BitChat BLE transport. Wire constants and CCCD flow follow permissionlesstech/bitchat-android
 * core/mesh at 94cb9d5. All radio state runs on MeshRelay's serial dispatcher. Android
 * invokes callbacks on binder threads, so snapshot incoming values before dispatch.
 * The Friends radio has a different service filter and remains independently owned. */
@SuppressLint("MissingPermission")
internal class BitChatRadio(private val app: Application, private val manager: BluetoothManager,
                            private val adapter: BluetoothAdapter, private val scans: MeshScanBudget,
                            private val transit: StateFlow<BitchatTransit?>, private val publicDemand: StateFlow<BitchatTraffic?>,
                            private val generation: Long) {
    // Stock peers can send one whole packet up to the GATT characteristic limit.
    private val fullPacketCapacity = 512
    private val serviceId = UUID.fromString("F47B5E2D-4A9E-4C5A-9B3F-8E1D2C3A4B5C")
    private val dataId = UUID.fromString("A1B2C3D4-E5F6-4A5B-8C9D-0E1F2A3B4C5D")
    private val cccd = UUID.fromString("00002902-0000-1000-8000-00805f9b34fb")
    private val serviceUuid = ParcelUuid(serviceId)
    private lateinit var scope: CoroutineScope
    private val clients = mutableMapOf<BluetoothDevice, Peer>()
    private val subscribers = mutableMapOf<BluetoothDevice, Peer>()
    private val subscriberTokens = ConcurrentHashMap<BluetoothDevice, Any>()
    private val packets = Channel<Ingress>(16)
    private val notifyLock = Mutex()
    private data class Outgoing(val frames: List<ByteArray>, val permit: BitChatSendPermit)
    private data class Recipients(val session: BitchatTraffic?, val transit: BitchatTransit?)
    private data class Ingress(val source: Peer, val bytes: ByteArray, val recipients: Recipients)
    private var announcedTo: BitchatTraffic? = null

    private fun recipients() = Recipients(publicDemand.value, MeshRelay.currentTransit())

    private inner class TransitLink(val peer: Peer, val lease: BitchatTransit) : MeshLink {
        override val address get() = peer.address
        override val capacity get() = peer.capacity
        private val permit = object : BitChatSendPermit {
            override fun allowed() = MeshRelay.currentTransit() === lease
            override fun submit(action: () -> Boolean?) = MeshRelay.submitTransit(lease, action)
        }
        override fun offer(packet: ByteArray) { peer.enqueue(Outgoing(listOf(packet), permit)) }
    }

    private fun readyLinks() = (clients.values + subscribers.values).filter { it.readyForPublic }

    private fun publishLinks() {
        if (!MeshRelay.currentRadio(generation)) return
        publicDemand.value?.takeIf { it.canUseRadio() }?.linksChanged(readyLinks())
    }
    private var server: BluetoothGattServer? = null
    private var registered = false
    private val peripheralLock = Any()
    @Volatile private var peripheral: Peripheral? = null
    private data class Advertising(val radio: BluetoothLeAdvertiser, val callback: AdvertiseCallback)
    private var advertising: Advertising? = null

    // Public revocation can precede collection and cancellation on this dispatcher.
    private fun allowsRadioWork() = scope.isActive && MeshRelay.granted(app) &&
        (publicDemand.value?.canUseRadio() == true || MeshRelay.currentTransit() != null) && MeshRelay.currentRadio(generation)

    private fun stopAdvertising() {
        val active = advertising ?: return
        advertising = null
        runCatching { active.radio.stopAdvertising(active.callback) }
    }

    private fun closeServer() {
        val active = server
        synchronized(peripheralLock) {
            peripheral = null
            subscriberTokens.clear()
        }
        registered = false
        server = null
        subscribers.values.toList().forEach { it.close(disconnect = false) }
        stopAdvertising()
        runCatching { active?.close() }
    }
    private val data = BluetoothGattCharacteristic(dataId,
        BluetoothGattCharacteristic.PROPERTY_READ or BluetoothGattCharacteristic.PROPERTY_WRITE or
            BluetoothGattCharacteristic.PROPERTY_WRITE_NO_RESPONSE or BluetoothGattCharacteristic.PROPERTY_NOTIFY,
        BluetoothGattCharacteristic.PERMISSION_READ or BluetoothGattCharacteristic.PERMISSION_WRITE).apply {
        addDescriptor(BluetoothGattDescriptor(cccd,
            BluetoothGattDescriptor.PERMISSION_READ or BluetoothGattDescriptor.PERMISSION_WRITE))
    }

    suspend fun run(): Unit = coroutineScope {
        scope = this
        try {
            // Give Friends presence discovery and advertising first access to the controller.
            delay(750)
            launch {
                val saving = combine(powerSaveMode(app), publicDemand) { saver, session -> saver && session == null }
                batteryAwareScanning(saving) { scan() }
            }
            launch {
                combine(publicDemand, transit) { session, relay -> session to relay }.collect { (selected, _) ->
                    (clients.values + subscribers.values).forEach { it.purgeStale() }
                    if (announcedTo !== selected) {
                        announcedTo = selected
                        subscribers.values.forEach { it.publicUpgradeTried = false }
                        publishLinks()
                    }
                }
            }
            // Bound in-flight helper work even if a peer floods the characteristic.
            repeat(2) {
                launch {
                    for ((source, packet, captured) in packets) {
                        if (allowsRadioWork() && source.readyForPublic) {
                            captured.session?.takeIf { it === publicDemand.value && it.canUseRadio() }
                                ?.receive(source, packet)
                            val lease = captured.transit
                            if (lease != null && MeshRelay.currentTransit() === lease && source.readyForPublic) {
                                val links = readyLinks().map { TransitLink(it, lease) }
                                val origin = links.firstOrNull { it.peer === source }
                                if (origin != null) runCatching {
                                    relayPacket(origin, packet, {
                                        if (MeshRelay.currentTransit() === lease) links.filter { it.peer.readyForPublic }
                                        else emptyList()
                                    }) { FriendsHost.call("relay_bitchat", it, 2000) }
                                }
                            }
                        }
                        ensureActive()
                    }
                }
            }
            awaitCancellation()
        } finally {
            packets.cancel()
            (clients.values + subscribers.values).forEach { it.close() }
            subscriberTokens.clear()
            if (MeshRelay.currentRadio(generation)) publicDemand.value?.linksChanged(emptyList())
            closeServer()
        }
    }

    private inner class Peer(val device: BluetoothDevice, val central: Boolean,
                             val subscriberToken: Any? = null) : BitChatPublicLink {
        override val address = device.address
        var mtu = 23
        var ready = false
        var discovering = false
        var publicUpgradeTried = false
        var gatt: BluetoothGatt? = null
        var characteristic: BluetoothGattCharacteristic? = null
        private val owners get() = if (central) clients else subscribers
        override val capacity get() = attCapacity(mtu)
        private val pending = ArrayDeque<Outgoing>()
        private val work = Channel<Unit>(Channel.CONFLATED)
        private var sent: CompletableDeferred<Boolean>? = null
        private val timeout = scope.launch {
            delay(15_000)
            // A connection observed by our GATT server may belong to another service.
            if (!ready) close(disconnect = central)
        }
        private val writer = scope.launch {
            for (signal in work) {
                while (pending.isNotEmpty()) {
                    val item = pending.removeFirst()
                    if (item.frames.any { it.size > capacity }) continue
                    for (bytes in item.frames) {
                        val ok = if (central) send(bytes, item.permit)
                            else notifyLock.withLock { send(bytes, item.permit) }
                        when (ok) {
                            true -> Unit
                            false -> {
                                close()
                                return@launch
                            }
                            null -> break
                        }
                    }
                }
            }
        }

        fun enable() {
            timeout.cancel()
            ready = true
            publishLinks()
        }
        override val readyForPublic get() = ready && MeshRelay.currentRadio(generation) && owners[device] === this &&
            (central || subscriberTokens[device] === subscriberToken)

        fun enqueue(item: Outgoing): Boolean {
            if (!readyForPublic || !item.permit.allowed() || item.frames.isEmpty() ||
                item.frames.any { it.size !in 22..capacity } ||
                pending.sumOf { it.frames.size } + item.frames.size > 8) return false
            pending.addLast(item)
            work.trySend(Unit)
            return true
        }

        override fun offerPublic(packets: List<ByteArray>, permit: BitChatSendPermit): Boolean =
            enqueue(Outgoing(packets, permit))

        fun purgeStale() { pending.removeAll { !it.permit.allowed() } }
        fun receive(bytes: ByteArray, captured: Recipients) {
            if (readyForPublic && bytes.size in 22..capacity) packets.trySend(Ingress(this, bytes, captured))
        }
        fun completed(status: Int) { sent?.complete(status == GATT_SUCCESS) }

        private suspend fun send(bytes: ByteArray, permit: BitChatSendPermit): Boolean? {
            if (!readyForPublic || !permit.allowed()) return null
            val result = CompletableDeferred<Boolean>()
            sent = result
            val started = runCatching {
                permit.submit {
                    if (!readyForPublic || !MeshRelay.granted(app) || bytes.size > capacity) return@submit null
                    if (central) {
                        val channel = characteristic ?: return@submit false
                        val type = BluetoothGattCharacteristic.WRITE_TYPE_NO_RESPONSE
                        if (Build.VERSION.SDK_INT >= 33)
                            gatt?.writeCharacteristic(channel, bytes, type) == BluetoothStatusCodes.SUCCESS
                        else {
                            channel.writeType = type
                            channel.value = bytes
                            gatt?.writeCharacteristic(channel) == true
                        }
                    } else {
                        if (Build.VERSION.SDK_INT >= 33)
                            server?.notifyCharacteristicChanged(device, data, false, bytes) == BluetoothStatusCodes.SUCCESS
                        else {
                            data.value = bytes
                            server?.notifyCharacteristicChanged(device, data, false) == true
                        }
                    }
                }
            }.getOrDefault(false)
            return try {
                started?.let { it && withTimeoutOrNull(2500) { result.await() } == true }
            } finally {
                sent = null
            }
        }

        fun close(disconnect: Boolean = true) {
            if (owners[device] !== this) return
            owners.remove(device)
            if (subscriberToken != null) subscriberTokens.remove(device, subscriberToken)
            val ours = central || ready
            ready = false
            timeout.cancel()
            writer.cancel()
            pending.clear()
            work.cancel()
            publishLinks()
            if (disconnect && ours) runCatching {
                if (central) gatt?.disconnect() else server?.cancelConnection(device)
            }
            runCatching { gatt?.close() }
        }
    }

    private suspend fun scan() {
        val filter = ScanFilter.Builder().setServiceUuid(serviceUuid).build()
        val settings = ScanSettings.Builder().setScanMode(ScanSettings.SCAN_MODE_LOW_POWER).build()
        // Short windows and one attempt per address per window. No alarms or wake locks.
        while (scope.isActive) {
            val front = MeshRelay.front.value
            val joined = publicDemand.value?.canUseRadio() == true
            // Advertising slots may become available again after another app stops.
            // Retry on the existing scan schedule, never a separate polling loop.
            if (server == null) runCatching { startServer() }
            if (registered && advertising == null) advertise()
            val scanner = if (allowsRadioWork()) runCatching { adapter.bluetoothLeScanner }.getOrNull() else null
            if (scanner != null && clients.size < 4 && (front || MeshRelay.offline(app)) && scans.claim(SystemClock.elapsedRealtime())) {
                val attempted = mutableSetOf<BluetoothDevice>()
                var scanning = true
                val callback = object : ScanCallback() {
                    override fun onScanResult(callbackType: Int, result: ScanResult) {
                        if (!result.isConnectable || result.scanRecord?.serviceUuids?.contains(serviceUuid) != true) return
                        scope.launch {
                            val device = result.device
                            if (!scanning || !allowsRadioWork() || clients.size >= 4 || device in clients ||
                                attempted.size >= 6 || device in attempted) return@launch
                            val subscriber = subscribers[device]
                            if (subscriber != null) {
                                // An incoming link can be unsubscribed or stuck at a small MTU. Try the
                                // central MTU request once while the public session is open.
                                if (publicDemand.value?.canUseRadio() != true || subscriber.publicUpgradeTried ||
                                    (subscriber.readyForPublic && subscriber.capacity >= fullPacketCapacity)) return@launch
                                subscriber.publicUpgradeTried = true
                            }
                            attempted.add(device)
                            val peer = Peer(device, true)
                            clients[device] = peer
                            peer.gatt = runCatching {
                                if (allowsRadioWork()) device.connectGatt(app, false, Client(peer), BluetoothDevice.TRANSPORT_LE)
                                else null
                            }.getOrNull()
                            if (peer.gatt == null) peer.close()
                        }
                    }
                }
                if (allowsRadioWork()) {
                    try {
                        runCatching { scanner.startScan(listOf(filter), settings, callback) }
                        delay(if (front && !joined) 6_000 else 12_000)
                    } finally {
                        scanning = false
                        runCatching { scanner.stopScan(callback) }
                    }
                }
            }
            val wait = when {
                joined -> 30_000L
                front -> Random.nextLong(55_000, 85_000)
                else -> Random.nextLong(300_000, 360_000)
            }
            withTimeoutOrNull(wait) {
                combine(MeshRelay.front, publicDemand) { foreground, session ->
                    foreground to (session?.canUseRadio() == true)
                }.first { it != (front to joined) }
            }
        }
    }

    private inner class Client(private val peer: Peer) : BluetoothGattCallback() {
        private fun post(gatt: BluetoothGatt, action: () -> Unit) {
            scope.launch {
                if (clients[peer.device] === peer && peer.gatt === gatt && allowsRadioWork())
                    runCatching(action).onFailure { peer.close() }
            }
        }

        private fun discover(gatt: BluetoothGatt) {
            if (peer.discovering || !allowsRadioWork()) return
            peer.discovering = true
            if (!gatt.discoverServices()) peer.close()
        }

        override fun onConnectionStateChange(gatt: BluetoothGatt, status: Int, state: Int) = post(gatt) {
            if (state != BluetoothProfile.STATE_CONNECTED || status != GATT_SUCCESS) peer.close(false)
            else if (!gatt.requestMtu(517)) discover(gatt)
        }

        override fun onMtuChanged(gatt: BluetoothGatt, mtu: Int, status: Int) = post(gatt) {
            if (status == GATT_SUCCESS) {
                peer.mtu = mtu
                if (peer.ready) publishLinks()
            }
            discover(gatt)
        }

        override fun onServicesDiscovered(gatt: BluetoothGatt, status: Int) = post(gatt) {
            val channel = gatt.getService(serviceId)?.getCharacteristic(dataId)
            val descriptor = channel?.getDescriptor(cccd)
            if (status != GATT_SUCCESS || channel == null || descriptor == null ||
                !gatt.setCharacteristicNotification(channel, true)) return@post peer.close()
            peer.characteristic = channel
            val value = BluetoothGattDescriptor.ENABLE_NOTIFICATION_VALUE
            if (!allowsRadioWork()) return@post
            val started = if (Build.VERSION.SDK_INT >= 33)
                gatt.writeDescriptor(descriptor, value) == BluetoothStatusCodes.SUCCESS
            else {
                descriptor.value = value
                gatt.writeDescriptor(descriptor)
            }
            if (!started) peer.close()
        }

        override fun onDescriptorWrite(gatt: BluetoothGatt, descriptor: BluetoothGattDescriptor,
                                       status: Int) = post(gatt) {
            if (status == GATT_SUCCESS && descriptor.uuid == cccd) peer.enable() else peer.close()
        }
        override fun onCharacteristicWrite(gatt: BluetoothGatt, channel: BluetoothGattCharacteristic,
                                            status: Int) = post(gatt) { peer.completed(status) }

        override fun onCharacteristicChanged(gatt: BluetoothGatt, channel: BluetoothGattCharacteristic) {
            if (Build.VERSION.SDK_INT < 33) channel.value?.let { onCharacteristicChanged(gatt, channel, it) }
        }
        override fun onCharacteristicChanged(gatt: BluetoothGatt, channel: BluetoothGattCharacteristic,
                                              value: ByteArray) {
            if (channel.uuid != dataId || value.size !in 22..512) return
            val captured = recipients()
            val bytes = value.copyOf()
            post(gatt) { peer.receive(bytes, captured) }
        }
    }

    private fun startServer() {
        if (!allowsRadioWork() || !adapter.isMultipleAdvertisementSupported) return
        val service = BluetoothGattService(serviceId, BluetoothGattService.SERVICE_TYPE_PRIMARY)
        service.addCharacteristic(data)
        val owner = Peripheral()
        server = manager.openGattServer(app, owner) ?: return
        synchronized(peripheralLock) { peripheral = owner }
        if (!allowsRadioWork() || server?.addService(service) != true) closeServer()
    }

    private fun advertise() {
        if (!registered || advertising != null || !allowsRadioWork()) return
        runCatching {
            val mode = AdvertiseSettings.Builder().setConnectable(true)
                .setAdvertiseMode(AdvertiseSettings.ADVERTISE_MODE_LOW_POWER).build()
            val ad = AdvertiseData.Builder().setIncludeDeviceName(false)
                .setIncludeTxPowerLevel(false).addServiceUuid(serviceUuid).build()
            val radio = adapter.bluetoothLeAdvertiser ?: return
            val callback = object : AdvertiseCallback() {
                override fun onStartFailure(errorCode: Int) {
                    val retired = this
                    scope.launch {
                        if (advertising?.callback === retired) stopAdvertising()
                    }
                }
            }
            if (!allowsRadioWork()) return
            radio.startAdvertising(mode, ad, callback)
            advertising = Advertising(radio, callback)
        }
    }

    private inner class Peripheral : BluetoothGattServerCallback() {
        private fun onCurrentServer(action: () -> Unit) {
            if (peripheral !== this) return
            scope.launch {
                if (peripheral === this@Peripheral && server != null && MeshRelay.currentRadio(generation)) action()
            }
        }

        private fun tokenFor(device: BluetoothDevice): Any? = synchronized(peripheralLock) {
            if (peripheral === this) subscriberTokens[device] else null
        }

        override fun onServiceAdded(status: Int, service: BluetoothGattService) {
            if (service.uuid != serviceId) return
            onCurrentServer {
                if (status == GATT_SUCCESS) {
                    registered = true
                    advertise()
                } else {
                    closeServer()
                }
            }
        }

        override fun onConnectionStateChange(device: BluetoothDevice, status: Int, state: Int) {
            val connected = status == GATT_SUCCESS && state == BluetoothProfile.STATE_CONNECTED
            val token = synchronized(peripheralLock) {
                if (peripheral !== this) return
                if (connected) Any().also { subscriberTokens[device] = it }
                else subscriberTokens.remove(device) ?: return
            }
            onCurrentServer {
                if (!connected) {
                    subscribers[device]?.takeIf { it.subscriberToken === token }?.close(false)
                } else {
                    if (subscriberTokens[device] !== token) return@onCurrentServer
                    subscribers[device]?.close(false)
                    if (subscribers.size < 4) subscribers[device] = Peer(device, false, token)
                    else subscriberTokens.remove(device, token)
                }
            }
        }

        override fun onMtuChanged(device: BluetoothDevice, mtu: Int) {
            val token = tokenFor(device) ?: return
            onCurrentServer {
                subscribers[device]?.takeIf { it.subscriberToken === token }?.let { peer ->
                    peer.mtu = mtu
                    if (peer.ready) publishLinks()
                }
            }
        }

        private fun respond(device: BluetoothDevice, id: Int, success: Boolean, bytes: ByteArray? = null) {
            runCatching { server?.sendResponse(device, id, if (success) GATT_SUCCESS else BluetoothGatt.GATT_FAILURE, 0, bytes) }
        }

        override fun onDescriptorWriteRequest(device: BluetoothDevice, id: Int, descriptor: BluetoothGattDescriptor,
            prepared: Boolean, response: Boolean, offset: Int, value: ByteArray) {
            val enable = value.contentEquals(BluetoothGattDescriptor.ENABLE_NOTIFICATION_VALUE)
            val disable = value.contentEquals(BluetoothGattDescriptor.DISABLE_NOTIFICATION_VALUE)
            val token = tokenFor(device)
            onCurrentServer {
                val peer = subscribers[device]?.takeIf {
                    token != null && it.subscriberToken === token && subscriberTokens[device] === token
                }
                val ok = descriptor.uuid == cccd && !prepared && offset == 0 && peer != null && (enable || disable)
                if (ok && enable) peer?.enable()
                if (response) respond(device, id, ok)
                if (ok && disable) peer?.close()
            }
        }

        override fun onDescriptorReadRequest(device: BluetoothDevice, id: Int, offset: Int,
                                              descriptor: BluetoothGattDescriptor) {
            val token = tokenFor(device)
            onCurrentServer {
                val peer = subscribers[device]?.takeIf { token != null && it.subscriberToken === token }
                val bytes = if (peer?.readyForPublic == true) BluetoothGattDescriptor.ENABLE_NOTIFICATION_VALUE
                    else BluetoothGattDescriptor.DISABLE_NOTIFICATION_VALUE
                respond(device, id, descriptor.uuid == cccd && offset == 0 && peer != null, bytes)
            }
        }

        override fun onCharacteristicReadRequest(device: BluetoothDevice, id: Int, offset: Int,
                                                  channel: BluetoothGattCharacteristic) {
            // Never expose the previous notification stored by pre-33 APIs.
            onCurrentServer { respond(device, id, channel.uuid == dataId && offset == 0, byteArrayOf()) }
        }

        override fun onCharacteristicWriteRequest(device: BluetoothDevice, id: Int, channel: BluetoothGattCharacteristic,
            prepared: Boolean, response: Boolean, offset: Int, value: ByteArray) {
            val captured = recipients()
            val token = tokenFor(device)
            val bytes = if (channel.uuid == dataId && !prepared && offset == 0 &&
                value.size in 22..512) value.copyOf() else null
            onCurrentServer {
                val peer = subscribers[device]?.takeIf { token != null && it.subscriberToken === token }
                val ok = bytes != null && peer?.readyForPublic == true && bytes.size <= peer.capacity
                if (response) respond(device, id, ok)
                if (ok) peer?.receive(requireNotNull(bytes), captured)
            }
        }

        override fun onExecuteWrite(device: BluetoothDevice, id: Int, execute: Boolean) {
            onCurrentServer { respond(device, id, false) }
        }
        override fun onNotificationSent(device: BluetoothDevice, status: Int) {
            val token = tokenFor(device) ?: return
            onCurrentServer {
                subscribers[device]?.takeIf { it.subscriberToken === token && it.readyForPublic }?.completed(status)
            }
        }
    }
}
