package org.telegram.friends

import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test
import java.util.Base64

class GroupCallTest {
    private val group = "ac".repeat(16)
    private fun sample(host: Boolean) = JSONObject().put("state", "active").put("call_id", "call-1")
        .put("conversation_id", group).put("group_id", group).put("conference", true)
        .put("host", host).put("host_name", if (host) "You" else "Lin").put("name", "Hike")
        .put("participants", 5).put("route", if (host) "mixed" else "bluetooth")
        .put("transport", if (host) "mixed" else "bluetooth")

    @Test fun onlyCreatorsOfActiveGroupsCanInvite() {
        for (distribution in listOf("owner", "direct")) {
            val data = JSONObject().put("group_id", group).put("distribution", distribution)
                .put("title", "Hike").put("state", "active")
            assertFalse(callableGroup(data, group))
            assertFalse(callableGroup(data.put("is_creator", false), group))
            assertTrue(callableGroup(data.put("is_creator", true), group))
            assertFalse(callableGroup(data, "ad".repeat(16)))
            for (state in listOf("waiting", "invited", "declined", "unavailable")) {
                assertFalse(callableGroup(data.put("state", state), group))
            }
        }
    }

    @Test fun conferenceNeedsBothCapabilitiesAndExplicitIdentity() {
        assertFalse(groupCallsEnabled(setOf("calls.direct")))
        assertFalse(groupCallsEnabled(setOf("calls.group")))
        assertTrue(groupCallsEnabled(setOf("calls.direct", "calls.group")))
        assertThrows(IllegalStateException::class.java) { readCall(sample(false)) }
        for (event in listOf(sample(false).put("route", "mixed"), sample(true).put("transport", "relay"),
            sample(false).put("group_id", "de".repeat(16)), sample(false).put("conference", false),
            sample(true).put("state", "incoming"), sample(false).put("host", "false"))) {
            assertThrows(IllegalStateException::class.java) { readCall(event, true) }
        }
    }

    @Test fun groupAndPrivateConsentCannotCrossEvenWhenIdentifiersMatch() {
        val host = requireNotNull(readCall(sample(true), true))
        val guest = requireNotNull(readCall(sample(false), true))
        val direct = CallKey("call-1", group)
        assertTrue(host.canPublish)
        assertFalse(guest.canPublish)
        assertEquals(5, guest.participants)
        assertEquals("Lin", guest.hostName)
        val invited = DialRequest(group, "Hike", guest.key)
        assertTrue(invited.matches(guest.key))
        assertFalse(invited.matches(direct))
        assertFalse(invited.matches(host.key))
        val outgoing = DialRequest(group, "Hike", group = GroupFeed("test", group))
        assertTrue(outgoing.matches(host.key))
        assertFalse(outgoing.matches(guest.key))
        assertFalse(outgoing.matches(direct))
        assertEquals(group, outgoing.startFields().getString("group_id"))
        assertFalse(outgoing.startFields().has("conversation_id"))
        assertFalse(DialRequest(group, "Hike").matches(host.key))
        for (invalid in listOf(host.key, direct)) {
            assertFalse(pollFields(guest, invalid, false, ByteArray(FRAME_BYTES)).has("audio"))
        }
    }

    @Test fun bluetoothUnpacksSixtyMillisecondsWithoutSlowingLocalCapture() {
        val event = sample(false).put("audio_frame_ms", 60)
        val active = requireNotNull(readCall(event, true))
        assertEquals("bluetooth", active.route)
        val frames = JSONArray()
        repeat(3) { n -> frames.put(Base64.getEncoder().encodeToString(ByteArray(FRAME_BYTES) { n.toByte() })) }
        event.put("audio", frames)
        assertEquals(listOf(0, 1, 2), receivedAudio(event, active.key, active).map { it.first().toInt() })
        assertEquals(20L, pollDelay(active.phase, 0))
    }
}
