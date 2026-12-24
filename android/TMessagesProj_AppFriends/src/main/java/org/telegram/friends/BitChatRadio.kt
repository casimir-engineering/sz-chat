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
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import java.util.UUID
import kotlin.random.Random

/** BitChat BLE transport. Wire constants and CCCD flow follow permissionlesstech/bitchat-android
 * core/mesh at 94cb9d5. All radio state runs on MeshRelay's serial dispatcher. Android
 * invokes callbacks on binder threads, so snapshot incoming values before dispatch.
 * The Friends radio has a different service filter and remains independently owned. */
@SuppressLint("MissingPermission")
internal class BitChatRadio(private val app: Application, private val manager: BluetoothManager,
                            private val adapter: BluetoothAdapter, private val scans: MeshScanBudget) {
    private val serviceId = UUID.fromString("F47B5E2D-4A9E-4C5A-9B3F-8E1D2C3A4B5C")
    private val dataId = UUID.fromString("A1B2C3D4-E5F6-4A5B-8C9D-0E1F2A3B4C5D")
    private val cccd = UUID.fromString("00002902-0000-1000-8000-00805f9b34fb")
    private val serviceUuid = ParcelUuid(serviceId)
    private lateinit var scope: CoroutineScope
    private val clients = mutableMapOf<BluetoothDevice, Peer>()
    private val subscribers = mutableMapOf<BluetoothDevice, Peer>()
    private val packets = Channel<Pair<Peer, ByteArray>>(16)
    private val notifyLock = Mutex()
    private var server: BluetoothGattServer? = null
    private var registered = false
    private var advertiser: BluetoothLeAdvertiser? = null
    private val advertising = object : AdvertiseCallback() {
        override fun onStartFailure(errorCode: Int) { scope.launch { advertiser = null } }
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
            launch { batteryAwareScanning(powerSaveMode(app)) { scan() } }
            // Bound in-flight helper work even if a peer floods the characteristic.
            repeat(2) {
                launch {
                    for ((source, packet) in packets) {
                        runCatching {
                            relayPacket(source, packet, {
                                (clients.values + subscribers.values).filter { it.ready }
                            }) { FriendsHost.call("relay_bitchat", it, 2000) }
                        }
                        ensureActive()
                    }
                }
            }
            awaitCancellation()
        } finally {
            packets.cancel()
            (clients.values + subscribers.values).forEach { it.close() }
            runCatching { advertiser?.stopAdvertising(advertising) }
            runCatching { server?.close() }
            server = null
        }
    }

    private inner class Peer(val device: BluetoothDevice, val central: Boolean) : MeshLink {
        override val address = device.address
        var mtu = 23
        var ready = false
        var discovering = false
        var gatt: BluetoothGatt? = null
        var characteristic: BluetoothGattCharacteristic? = null
        private val owners get() = if (central) clients else subscribers
        override val capacity get() = attCapacity(mtu)
        private val queue = Channel<ByteArray>(8)
        private var sent: CompletableDeferred<Boolean>? = null
        private val timeout = scope.launch {
            delay(15_000)
            // A connection observed by our GATT server may belong to another service.
            if (!ready) close(disconnect = central)
        }
        private val writer = scope.launch {
            for (bytes in queue) {
                if (!ready || bytes.size > capacity) continue
                val ok = if (central) send(bytes) else notifyLock.withLock { send(bytes) }
                if (!ok) {
                    close()
                    break
                }
            }
        }

        fun enable() {
            timeout.cancel()
            ready = true
        }
        override fun offer(packet: ByteArray) { if (ready) queue.trySend(packet) }
        fun receive(bytes: ByteArray) {
            if (ready && bytes.size in 22..capacity) packets.trySend(this to bytes)
        }
        fun completed(status: Int) { sent?.complete(status == GATT_SUCCESS) }

        private suspend fun send(bytes: ByteArray): Boolean {
            val result = CompletableDeferred<Boolean>()
            sent = result
            val started = runCatching {
                if (central) {
                    val channel = characteristic ?: return false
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
            }.getOrDefault(false)
            return started && withTimeoutOrNull(2500) { result.await() } == true
        }

        fun close(disconnect: Boolean = true) {
            if (owners[device] !== this) return
            owners.remove(device)
            val ours = central || ready
            ready = false
            timeout.cancel()
            writer.cancel()
            queue.cancel()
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
            // Advertising slots may become available again after another app stops.
            // Retry on the existing scan schedule, never a separate polling loop.
            if (server == null) runCatching { startServer() }
            if (registered && advertiser == null) advertise()
            val scanner = runCatching { adapter.bluetoothLeScanner }.getOrNull()
            if (scanner != null && clients.size < 4 && (front || MeshRelay.offline(app)) && scans.claim(SystemClock.elapsedRealtime())) {
                val attempted = mutableSetOf<BluetoothDevice>()
                var scanning = true
                val callback = object : ScanCallback() {
                    override fun onScanResult(callbackType: Int, result: ScanResult) {
                        if (!result.isConnectable || result.scanRecord?.serviceUuids?.contains(serviceUuid) != true) return
                        scope.launch {
                            val device = result.device
                            if (!scanning || clients.size >= 4 || device in clients || device in subscribers ||
                                attempted.size >= 6 || !attempted.add(device)) return@launch
                            val peer = Peer(device, true)
                            clients[device] = peer
                            peer.gatt = runCatching {
                                device.connectGatt(app, false, Client(peer), BluetoothDevice.TRANSPORT_LE)
                            }.getOrNull()
                            if (peer.gatt == null) peer.close()
                        }
                    }
                }
                try {
                    runCatching { scanner.startScan(listOf(filter), settings, callback) }
                    delay(if (front) 6_000 else 12_000)
                } finally {
                    scanning = false
                    runCatching { scanner.stopScan(callback) }
                }
            }
            val wait = if (front) Random.nextLong(55_000, 85_000) else Random.nextLong(300_000, 360_000)
            withTimeoutOrNull(wait) { MeshRelay.front.first { it != front } }
        }
    }

    private inner class Client(private val peer: Peer) : BluetoothGattCallback() {
        private fun post(gatt: BluetoothGatt, action: () -> Unit) {
            scope.launch {
                if (clients[peer.device] === peer && peer.gatt === gatt)
                    runCatching(action).onFailure { peer.close() }
            }
        }

        private fun discover(gatt: BluetoothGatt) {
            if (peer.discovering) return
            peer.discovering = true
            if (!gatt.discoverServices()) peer.close()
        }

        override fun onConnectionStateChange(gatt: BluetoothGatt, status: Int, state: Int) = post(gatt) {
            if (state != BluetoothProfile.STATE_CONNECTED || status != GATT_SUCCESS) peer.close(false)
            else if (!gatt.requestMtu(517)) discover(gatt)
        }

        override fun onMtuChanged(gatt: BluetoothGatt, mtu: Int, status: Int) = post(gatt) {
            if (status == GATT_SUCCESS) peer.mtu = mtu
            discover(gatt)
        }

        override fun onServicesDiscovered(gatt: BluetoothGatt, status: Int) = post(gatt) {
            val channel = gatt.getService(serviceId)?.getCharacteristic(dataId)
            val descriptor = channel?.getDescriptor(cccd)
            if (status != GATT_SUCCESS || channel == null || descriptor == null ||
                !gatt.setCharacteristicNotification(channel, true)) return@post peer.close()
            peer.characteristic = channel
            val value = BluetoothGattDescriptor.ENABLE_NOTIFICATION_VALUE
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
            val bytes = value.copyOf()
            post(gatt) { peer.receive(bytes) }
        }
    }

    private fun startServer() {
        if (!adapter.isMultipleAdvertisementSupported) return
        val service = BluetoothGattService(serviceId, BluetoothGattService.SERVICE_TYPE_PRIMARY)
        service.addCharacteristic(data)
        server = manager.openGattServer(app, Peripheral())
        if (server?.addService(service) != true) {
            server?.close()
            server = null
        }
    }

    private fun advertise() {
        runCatching {
            val mode = AdvertiseSettings.Builder().setConnectable(true)
                .setAdvertiseMode(AdvertiseSettings.ADVERTISE_MODE_LOW_POWER).build()
            val ad = AdvertiseData.Builder().setIncludeDeviceName(false)
                .setIncludeTxPowerLevel(false).addServiceUuid(serviceUuid).build()
            val radio = adapter.bluetoothLeAdvertiser ?: return
            radio.startAdvertising(mode, ad, advertising)
            advertiser = radio
        }
    }

    private inner class Peripheral : BluetoothGattServerCallback() {
        override fun onServiceAdded(status: Int, service: BluetoothGattService) {
            if (service.uuid != serviceId) return
            scope.launch {
                if (server == null) return@launch
                if (status == GATT_SUCCESS) {
                    registered = true
                    advertise()
                } else {
                    runCatching { server?.close() }
                    server = null
                }
            }
        }

        override fun onConnectionStateChange(device: BluetoothDevice, status: Int, state: Int) {
            scope.launch {
                if (status != GATT_SUCCESS || state != BluetoothProfile.STATE_CONNECTED)
                    subscribers[device]?.close(false)
                else if (device !in subscribers && subscribers.size < 4)
                    subscribers[device] = Peer(device, false)
            }
        }

        override fun onMtuChanged(device: BluetoothDevice, mtu: Int) {
            scope.launch { subscribers[device]?.mtu = mtu }
        }

        private fun respond(device: BluetoothDevice, id: Int, success: Boolean, bytes: ByteArray? = null) {
            runCatching { server?.sendResponse(device, id, if (success) GATT_SUCCESS else BluetoothGatt.GATT_FAILURE, 0, bytes) }
        }

        override fun onDescriptorWriteRequest(device: BluetoothDevice, id: Int, descriptor: BluetoothGattDescriptor,
            prepared: Boolean, response: Boolean, offset: Int, value: ByteArray) {
            val enable = value.contentEquals(BluetoothGattDescriptor.ENABLE_NOTIFICATION_VALUE)
            val disable = value.contentEquals(BluetoothGattDescriptor.DISABLE_NOTIFICATION_VALUE)
            scope.launch {
                val peer = subscribers[device]
                val ok = descriptor.uuid == cccd && !prepared && offset == 0 && peer != null && (enable || disable)
                if (ok && enable) peer?.enable()
                if (response) respond(device, id, ok)
                if (ok && disable) peer?.close()
            }
        }

        override fun onDescriptorReadRequest(device: BluetoothDevice, id: Int, offset: Int,
                                              descriptor: BluetoothGattDescriptor) {
            scope.launch {
                val bytes = if (subscribers[device]?.ready == true) BluetoothGattDescriptor.ENABLE_NOTIFICATION_VALUE
                    else BluetoothGattDescriptor.DISABLE_NOTIFICATION_VALUE
                respond(device, id, descriptor.uuid == cccd && offset == 0, bytes)
            }
        }

        override fun onCharacteristicReadRequest(device: BluetoothDevice, id: Int, offset: Int,
                                                  channel: BluetoothGattCharacteristic) {
            // Never expose the previous notification stored by pre-33 APIs.
            scope.launch { respond(device, id, channel.uuid == dataId && offset == 0, byteArrayOf()) }
        }

        override fun onCharacteristicWriteRequest(device: BluetoothDevice, id: Int, channel: BluetoothGattCharacteristic,
            prepared: Boolean, response: Boolean, offset: Int, value: ByteArray) {
            val bytes = if (channel.uuid == dataId && !prepared && offset == 0 &&
                value.size in 22..512) value.copyOf() else null
            scope.launch {
                val peer = subscribers[device]
                val ok = bytes != null && peer?.ready == true && bytes.size <= peer.capacity
                if (response) respond(device, id, ok)
                if (ok) peer?.receive(requireNotNull(bytes))
            }
        }

        override fun onExecuteWrite(device: BluetoothDevice, id: Int, execute: Boolean) {
            scope.launch { respond(device, id, false) }
        }
        override fun onNotificationSent(device: BluetoothDevice, status: Int) {
            scope.launch { subscribers[device]?.completed(status) }
        }
    }
}
