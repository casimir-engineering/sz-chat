package org.telegram.friends

import kotlinx.coroutines.*
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.MutableStateFlow
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test
import java.util.Base64

class MeshRelayTest {
    private class Link(override val address: String, var mtu: Int = 517) : MeshLink {
        override val capacity get() = attCapacity(mtu)
        val sent = mutableListOf<ByteArray>()
        override fun offer(packet: ByteArray) { sent += packet }
    }
    private val source = Link("origin")
    private val target = Link("next")
    private val data = ByteArray(256) { it.toByte() }.apply { this[2] = 5 }
    private fun reply(bytes: ByteArray = data.clone().apply { this[2] = 3 }) =
        JSONObject().put("packet", Base64.getEncoder().encodeToString(bytes)).put("delay_ms", 0)

    @Test fun rapidSessionRestartsPreserveScanCapacityForFriends() {
        val budget = MeshScanBudget()
        assertTrue(budget.claim(2000))
        for (attempt in 2001L..31999L step 1000) assertFalse(budget.claim(attempt))
        assertTrue(budget.claim(32000))
        assertFalse(budget.claim(32001))
    }

    @Test fun backgroundRequiresExistingListenerAndNoBackgroundLocation() {
        for (sdk in 29..36) {
            assertTrue(meshAllowed(sdk, true, false, false, true))
            assertFalse(meshAllowed(sdk, false, false, false, true))
            assertEquals(sdk >= 31, meshAllowed(sdk, false, true, false, true))
            assertFalse(meshAllowed(sdk, true, true, true, true))
            assertFalse(meshAllowed(sdk, true, true, false, false))
            assertFalse(meshAllowed(sdk, false, true, true, true))
        }
    }

    @Test fun radioClosesOnPowerLossOptOutAndSessionCancellation() = runBlocking {
        val on = MeshOptions(true, true, 4, 64, 1024)
        val options = MutableStateFlow<MeshOptions?>(null)
        val bluetooth = MutableStateFlow(false)
        val events = Channel<String>(Channel.UNLIMITED)
        val job = launch {
            radioSessions(options, { bluetooth }) {
                events.trySend("opened")
                try { awaitCancellation() } finally { events.trySend("closed") }
            }
        }
        suspend fun expect(event: String) = assertEquals(event, withTimeout(3000) { events.receive() })
        options.value = on
        bluetooth.value = true
        expect("opened")
        bluetooth.value = false
        expect("closed")
        bluetooth.value = true
        expect("opened")
        options.value = on.copy(bitChat = false)
        expect("closed")
        options.value = on
        expect("opened")
        options.value = null
        expect("closed")
        options.value = on
        expect("opened")
        job.cancelAndJoin()
        expect("closed")
        assertTrue(events.tryReceive().isFailure)
    }

    @Test fun batterySaverCancelsRelayScanningAndResumesWhenDisabled() = runBlocking {
        val saver = MutableStateFlow(false)
        val events = Channel<String>(Channel.UNLIMITED)
        val job = launch {
            batteryAwareScanning(saver) {
                events.trySend("started")
                try { awaitCancellation() } finally { events.trySend("stopped") }
            }
        }
        suspend fun expect(event: String) = assertEquals(event, withTimeout(3000) { events.receive() })
        expect("started")
        saver.value = true
        expect("stopped")
        delay(30)
        assertTrue(events.tryReceive().isFailure)
        saver.value = false
        expect("started")
        job.cancelAndJoin()
        expect("stopped")
        assertTrue(events.tryReceive().isFailure)
    }

    @Test fun missingOrIncompletePolicyDoesNotActivateRadio() {
        val mesh = JSONObject().put("friends", true).put("bitchat", true)
            .put("hops", 4).put("picture_kib", 64).put("budget_kib_hour", 1024)
        assertEquals(MeshOptions(true, true, 4, 64, 1024), MeshOptions.read(mesh))
        assertNull(MeshOptions.read(null))
        assertNull(MeshOptions.read(JSONObject()))
        for ((key, invalid) in listOf("hops" to 8, "hops" to 0, "picture_kib" to 257,
                "budget_kib_hour" to 15, "budget_kib_hour" to 16385, "bitchat" to "true")) {
            assertNull(MeshOptions.read(JSONObject(mesh.toString()).put(key, invalid)))
        }
    }

    @Test fun attPayloadIsBoundedByBothMtuAndAttributeSize() {
        assertEquals(0, attCapacity(-1))
        assertEquals(20, attCapacity(23))
        assertEquals(256, attCapacity(259))
        assertEquals(512, attCapacity(517))
        assertEquals(0, attCapacity(518))
    }

    @Test fun excludesOriginDuplicateRolesAndUndersizedLinksBeforeCharging() = runBlocking {
        val small = Link("small", 258)
        val sameOrigin = Link("origin")
        val duplicate = Link("next")
        val other = Link("other", 259)
        val all = listOf(source, sameOrigin, small, target, duplicate, other)
        relayPacket(source, data, { all }) {
            assertEquals(setOf("fanout", "packet"), it.keys().asSequence().toSet())
            assertEquals(2, it.getInt("fanout"))
            assertArrayEquals(data, Base64.getDecoder().decode(it.getString("packet")))
            reply()
        }
        assertEquals(listOf(0, 0, 0, 1, 0, 1), all.map { it.sent.size })
        assertEquals(3, target.sent.single()[2].toInt())
        assertEquals(5, data[2].toInt())
    }

    @Test fun droppedOrMalformedResponsesNeverEchoInput() = runBlocking {
        val malformed = listOf(JSONObject(), reply(data), reply(ByteArray(10)), reply().put("packet", "?"),
            reply(data.clone().apply { this[2] = 4; this[12] = 9 }), reply().put("delay_ms", -1))
        for (response in malformed) relayPacket(source, data, { listOf(source, target) }) { response }
        assertTrue(target.sent.isEmpty())
    }

    @Test fun avoidsHelperTrafficWhenNoRouteOrPacketTooLarge() = runBlocking {
        val links = listOf(source, target)
        for (peers in listOf(listOf(source), listOf(target)))
            relayPacket(source, data, { peers }) { error("Unexpected authorization") }
        for (bytes in listOf(ByteArray(0), ByteArray(513)))
            relayPacket(source, bytes, { links }) { error("Unexpected authorization") }
        source.mtu = 247
        relayPacket(source, data, { links }) { error("Unexpected authorization") }
    }

    @Test fun admissionIsBoundToTheSamePhysicalSubscription() = runBlocking {
        val replacement = Link("next")
        var active = listOf(source, target)
        relayPacket(source, data, { active }) {
            active = listOf(source, replacement)
            reply()
        }
        assertTrue(replacement.sent.isEmpty())
        assertTrue(target.sent.isEmpty())
        active = listOf(source, target)
        relayPacket(source, data, { active }) {
            target.mtu = 247
            reply()
        }
        assertTrue(target.sent.isEmpty())
    }

    @Test fun neverChargesMoreThanSixteenDistinctRecipients() = runBlocking {
        val all = listOf(source) + (0..21).map { Link("peer$it") }
        relayPacket(source, data, { all }) { assertEquals(16, it.getInt("fanout")); reply() }
        assertEquals(16, all.sumOf { it.sent.size })
    }
}
