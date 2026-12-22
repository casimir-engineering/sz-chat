package org.telegram.friends

import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test
import java.util.Base64

class DirectCallTest {
    private val key = CallKey("call-42", "friend")
    private val direct = DirectCall(key, "Alice", Phase.Active, "lan")
    private val pcm = ByteArray(1920) { it.toByte() }
    private val packet = Base64.getEncoder().encodeToString(pcm)

    @Test fun activePollingIncludesRequestAndCaptureTime() {
        assertEquals(48_000, SAMPLE_HZ)
        assertEquals(FRAME_BYTES, (SAMPLE_HZ * 2 * FRAME_MS / 1000L).toInt())
        assertEquals(20L, pollDelay(Phase.Active, 0))
        assertEquals(3L, pollDelay(Phase.Active, 17))
        assertEquals(0L, pollDelay(Phase.Active, 20))
        assertEquals(0L, pollDelay(Phase.Active, 42))
        assertEquals(10L, pollDelay(Phase.Active, 0, queuedAudio = true))
        assertEquals(2L, pollDelay(Phase.Active, 8, queuedAudio = true))
        assertEquals(0L, pollDelay(Phase.Active, 10, queuedAudio = true))
        assertEquals(241L, pollDelay(Phase.Incoming, 9))
        assertEquals(241L, pollDelay(Phase.Incoming, 9, queuedAudio = true))
        assertEquals(800L, pollDelay(null, 0))
    }

    @Test fun hiddenListenerRingsWithoutMicrophoneAccess() {
        for (phase in listOf(null, Phase.Incoming)) {
            assertTrue(canPollCalls(false, true, false, phase, false, false))
            assertFalse(canPollCalls(false, false, false, phase, false, false))
            // A stale microphone service cannot keep an idle listener alive.
            assertFalse(canPollCalls(false, false, true, phase, false, false))
        }
        assertTrue(canPollCalls(false, false, false, Phase.Incoming, false, true))
    }

    @Test fun backgroundVoiceRequiresItsOwnServiceAndSameCallConsent() {
        for (phase in listOf(Phase.Active, Phase.Outgoing)) {
            assertTrue(canPollCalls(true, false, false, phase, false, false))
            assertFalse(canPollCalls(false, true, false, phase, false, false))
            assertTrue(canPollCalls(false, false, true, phase, false, false))
            assertFalse(direct.copy(phase = phase).usable(null))
            assertFalse(direct.copy(phase = phase).usable(key.copy(id = "stale")))
        }
        // A pending answer looks like an invitation until the helper replies.
        assertFalse(canPollCalls(false, true, false, Phase.Incoming, true, false))
        assertTrue(canPollCalls(false, false, true, Phase.Incoming, true, false))
        assertFalse(canPollCalls(false, true, false, null, true, false))
    }

    @Test fun onlyMatchingIncomingInvitationSurvivesMicrophonePrompt() {
        val incoming = direct.copy(phase = Phase.Incoming)
        assertTrue(holdingIncoming(incoming, key))
        assertFalse(holdingIncoming(incoming, key.copy(peer = "other")))
        assertFalse(holdingIncoming(incoming, key.copy(id = "other")))
        assertFalse(holdingIncoming(null, key))
        assertFalse(holdingIncoming(direct, key))
        assertFalse(holdingIncoming(incoming, null))
        assertFalse(holdingIncoming(direct.copy(phase = Phase.Outgoing), key))
        assertFalse(pollFields(incoming, null, false, pcm).has("audio"))
    }

    @Test fun microphoneRequiresMatchingConsentAndActiveCall() {
        val wrongPeer = key.copy(peer = "other")
        val previousCall = key.copy(id = "other")
        for (bad in listOf(null, previousCall, wrongPeer)) {
            assertFalse(direct.usable(bad))
            assertFalse(pollFields(direct, bad, false, pcm).has("audio"))
        }
        for (phase in listOf(Phase.Incoming, Phase.Outgoing)) {
            assertFalse(pollFields(direct.copy(phase = phase), key, false, pcm).has("audio"))
        }
        assertEquals(0, pollFields(null, key, false, pcm).length())
        assertFalse(pollFields(direct, key, true, pcm).has("audio"))
        assertFalse(pollFields(direct, key, false, null).has("audio"))
        assertFalse(pollFields(direct, key, false, ByteArray(1919)).has("audio"))
        val fields = pollFields(direct, key, false, pcm)
        assertEquals(key.id, fields.getString("call_id"))
        assertEquals(packet, fields.getString("audio"))
        assertEquals(2560, fields.getString("audio").length)
        assertEquals(2, fields.length())
    }

    @Test fun noReplayedAudioFromOtherCallsOrUnexpectedSessions() {
        val result = JSONObject().put("audio", JSONArray().put(packet))
        assertTrue(receivedAudio(result, null, direct).isEmpty())
        assertTrue(receivedAudio(result, key, null).isEmpty())
        assertTrue(receivedAudio(result, key.copy(id = "old"), direct).isEmpty())
        assertTrue(receivedAudio(result, key.copy(peer = "old"), direct).isEmpty())
        assertTrue(receivedAudio(result, key, direct.copy(phase = Phase.Outgoing)).isEmpty())
        assertArrayEquals(pcm, receivedAudio(result, key, direct).single())
    }

    @Test fun ignoreInvalidFramesAndBoundPlaybackBacklog() {
        val broken = JSONArray().put("not base64").put(packet.dropLast(1))
            .put(Base64.getEncoder().encodeToString(ByteArray(1919))).put(packet.replace('/', '!'))
        assertTrue(receivedAudio(JSONObject().put("audio", broken), key, direct).isEmpty())
        val frames = JSONArray()
        repeat(9) { n -> frames.put(Base64.getEncoder().encodeToString(ByteArray(1920) { n.toByte() })) }
        val received = receivedAudio(JSONObject().put("audio", frames), key, direct)
        assertEquals(listOf(3, 4, 5, 6, 7, 8), received.map { it.first().toInt() })
    }

    @Test fun malformedSessionOrRelayFailsClosed() {
        val event = JSONObject().put("state", "active").put("call_id", key.id)
            .put("name", "Alice").put("conversation_id", key.peer)
        for (route in listOf("lan", "bluetooth", "p2p_wifi", "internet")) {
            assertEquals(direct.copy(route = route), readCall(event.put("route", route)))
        }
        for (route in listOf("relay", "future", "RELAY")) {
            assertThrows(IllegalStateException::class.java) { readCall(event.put("route", route)) }
        }
        event.put("route", "internet")
        for (field in listOf("state", "conversation_id", "call_id")) {
            assertThrows(IllegalStateException::class.java) { readCall(JSONObject(event.toString()).put(field, "")) }
        }
        assertNull(readCall(event.put("state", "idle")))
    }

    @Test fun callRequiresAnAcceptedIndividual() {
        val row = JSONObject().put("conversation_id", "friend").put("drop_label", "Send files")
        assertTrue(callablePeer(row))
        assertFalse(callablePeer(JSONObject(row.toString()).put("waiting", JSONObject())))
        assertFalse(callablePeer(JSONObject(row.toString()).put("blocked", true)))
        assertFalse(callablePeer(JSONObject(row.toString()).put("drop_label", "")))
        assertFalse(callablePeer(JSONObject(row.toString()).put("kind", "group")))
        assertFalse(callablePeer(JSONObject(row.toString()).put("conversation_id", "you")))
        assertFalse(callablePeer(null))
    }

    @Test fun fileOffersDoNotBlockTrustedPeerCalls() {
        val row = JSONObject().put("conversation_id", "friend").put("drop_label", "Send files")
        fun waiting(kind: String) = row.put("waiting", JSONObject().put("kind", kind))
        assertTrue(callablePeer(waiting("offer")))
        for (kind in listOf("key_change", "request", "unknown")) assertFalse(callablePeer(waiting(kind)))
        assertFalse(callablePeer(waiting("offer").put("blocked", true)))
        assertFalse(callablePeer(waiting("offer").put("blocked", false).put("drop_label", JSONObject.NULL)))
    }

    @Test fun permissionWindowOnlyRetainsItsOriginalInvitationOrUnsentDial() {
        val incoming = direct.copy(phase = Phase.Incoming)
        val answer = DialRequest(key.peer, direct.name, key)
        val dial = DialRequest(key.peer, direct.name)
        assertTrue(keepDuringPermission(incoming, answer))
        assertTrue(keepDuringPermission(null, dial))
        assertFalse(keepDuringPermission(incoming, dial))
        assertFalse(keepDuringPermission(null, answer))
        assertFalse(keepDuringPermission(incoming, answer.copy(incoming = key.copy(id = "replacement"))))
        assertFalse(keepDuringPermission(direct, answer))
        assertFalse(keepDuringPermission(direct.copy(phase = Phase.Outgoing), dial))
        assertFalse(keepDuringPermission(null, null))
    }

    @Test fun coldDialKeepsTheSameConsentThroughConnectionAndReportsNoPath() {
        val result = JSONObject().put("state", "outgoing").put("call_id", key.id)
            .put("conversation_id", key.peer).put("connecting", true)
        val cold = requireNotNull(readCall(result))
        assertTrue(cold.connecting && cold.usable(key))
        assertTrue(endedBeforeAnswer(cold)!!.contains("directly"))
        val ringing = requireNotNull(readCall(result.put("route", "lan").put("connecting", false)))
        assertTrue(ringing.usable(cold.key))
        assertFalse(ringing.connecting)
        assertTrue(endedBeforeAnswer(ringing)!!.contains("answered"))
        val live = requireNotNull(readCall(result.put("state", "active").put("transport", "udp")))
        assertTrue(live.usable(cold.key))
        assertNull(endedBeforeAnswer(live))
        assertNull(endedBeforeAnswer(live.copy(phase = Phase.Incoming)))
    }
}
