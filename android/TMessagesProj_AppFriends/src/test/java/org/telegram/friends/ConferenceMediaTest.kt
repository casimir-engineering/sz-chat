package org.telegram.friends

import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test
import java.util.Base64

class ConferenceMediaTest {
    private val group = "04".repeat(16)
    private fun call(host: Boolean = false) = JSONObject().put("conference", true).put("conference_media", true)
        .put("conversation_id", group).put("group_id", group).put("state", "active")
        .put("host", host).put("participants", 3).put("call_id", "same-call")
        .put("route", if (host) "mixed" else "internet").put("transport", if (host) "mixed" else "udp")

    private val first = Publisher("alpha", "Ada", Source.Camera)
    private val second = Publisher("beta", "Bo", Source.Camera)
    private fun packet(id: String, kind: String = "camera", all: List<Publisher> = listOf(first, second)) =
        JSONObject().put("video_kind", kind).put("video_source", id).put("video_sources", JSONArray().apply {
            all.forEach { put(JSONObject().put("id", it.id).put("name", it.name).put("kind", it.kind.tag)) }
        })

    @Test fun allMembersCanPublishAndLeaveOnlyInNewRooms() {
        for (host in listOf(false, true)) {
            val raw = call(host)
            val next = readCall(raw.put("continuity_ready", host), true)!!
            assertEquals(host, next.continuityReady)
            assertTrue(next.canPublish && next.leaveOnly && next.conferenceMedia)
            for (mode in listOf(null, false, "true")) {
                val legacy = readCall(raw.put("conference_media", mode), true)!!
                assertEquals(host, legacy.canPublish)
                assertEquals(!host, legacy.leaveOnly)
                assertFalse(legacy.conferenceMedia)
            }
        }
    }

    @Test fun onlyTheCurrentMixerSeesAnExplicitContinuityWarning() {
        val host = call(true)
        fun warns(raw: JSONObject) = requireNotNull(readCall(raw, true)).needsLeaveWarning
        assertFalse(warns(host))
        assertFalse(warns(host.put("continuity_ready", "false")))
        assertFalse(warns(host.put("continuity_ready", true)))
        assertTrue(warns(host.put("continuity_ready", false)))
        assertFalse(warns(host.put("participants", 2)))
        assertFalse(warns(host.put("participants", 3).put("state", "outgoing")))
        assertFalse(warns(host.put("state", "active").put("conference_media", false)))
        val guest = call().put("continuity_ready", false)
        assertFalse(warns(guest))
        val standby = guest.put("continuing", true).put("route", "mixed").put("transport", "mixed")
        assertFalse(warns(standby.put("reconnecting", true)))
        assertTrue(warns(standby.put("reconnecting", false)))
    }

    @Test fun onlyContinuingGuestsMayMixAndReconnectionBlocksAudio() {
        val active = readCall(call(), true)!!
        val reconnect = call().put("continuing", true).put("reconnecting", true)
            .put("route", "mixed").put("transport", "mixed")
        val waiting = readCall(reconnect, true)!!
        assertEquals(active.key, waiting.key)
        assertTrue(waiting.usable(active.key))
        val pcm = ByteArray(FRAME_BYTES)
        assertFalse(pollFields(waiting, active.key, false, pcm).has("audio"))
        val audio = JSONObject().put("audio", JSONArray().put(Base64.getEncoder().encodeToString(pcm)))
        assertTrue(receivedAudio(audio, active.key, waiting).isEmpty())
        val successor = readCall(reconnect.put("reconnecting", false), true)!!
        assertEquals(active.key, successor.key)
        assertFalse(successor.key.host)
        assertTrue(successor.continuing && successor.canPublish)
        assertTrue(pollFields(successor, active.key, false, pcm).has("audio"))
        for (route in listOf("internet", "p2p_wifi", "lan", "bluetooth")) {
            val raw = call().put("continuing", true).put("route", route)
            assertEquals(active.key, readCall(raw, true)!!.key)
        }
        assertThrows(IllegalStateException::class.java) { readCall(reconnect.put("continuing", false), true) }
        assertThrows(IllegalStateException::class.java) {
            readCall(call().put("route", "relay").put("continuing", true), true)
        }
        assertThrows(IllegalStateException::class.java) {
            readCall(call().put("transport", "mixed").put("route", "relay").put("continuing", true), true)
        }
    }

    @Test fun cameraToCameraRequiresFreshPermissionEvenIfNameIsTheSame() {
        val a = RemoteOffer().update(Source.Camera, "alpha")
        val showing = a.allow(a, Source.Camera)
        assertTrue(showing.viewing)
        assertSame(showing, showing.update(Source.Camera, "alpha"))
        val b = showing.update(Source.Camera, "beta")
        assertFalse(b.viewing)
        assertFalse(b.allow(a, Source.Off).viewing)
        val viewed = b.allow(b, Source.Screen)
        assertTrue(viewed.viewing)
        assertFalse(viewed.update(Source.Screen, "beta").viewing)
        assertFalse(viewed.update(Source.Camera, "alpha").allow(a, Source.Off).viewing)
        assertFalse(viewed.hide().allow(b, Source.Off).viewing)
        assertFalse(viewed.update(Source.Off).viewing)
    }

    @Test fun focusRejectsLatePacketsAndFallsBackWhenPublisherLeaves() {
        val automatic = VideoSources().update(packet(first.id))
        assertEquals(first, automatic.selected)
        assertSame(automatic, automatic.update(packet(first.id)))
        val reordered = automatic.update(packet(first.id, all = listOf(second, first)))
        assertEquals(first, reordered.selected)
        assertEquals(listOf(second, first), reordered.available)
        val request = JSONObject().also(automatic::append)
        assertEquals("", request.getString("video_focus"))
        val switch = automatic.choose(second)
        assertNull(switch.selected)
        switch.append(request)
        assertEquals(second.id, request.getString("video_focus"))
        assertNull(switch.update(packet(first.id)).selected)
        val focused = switch.update(packet(second.id))
        assertEquals(second, focused.selected)
        assertNull(focused.update(packet(second.id, "screen")).selected)
        assertNull(focused.update(packet("")).selected)
        assertNull(focused.update(packet("stale")).selected)
        assertNull(focused.update(packet(second.id, all = listOf(second, second))).selected)
        val left = focused.update(packet(first.id, all = listOf(first)))
        assertEquals("", left.focus)
        assertEquals(first, left.selected)
        assertSame(left, left.choose(second))
        assertNull(focused.choose(null).selected)
        val sameName = second.copy(name = first.name)
        assertEquals(sameName, automatic.update(packet(second.id, all = listOf(first, sameName))).selected)
    }
}
