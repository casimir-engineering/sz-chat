package org.telegram.friends

import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class MessageInfoTest {
    private val group = "ac".repeat(16)
    private val message = JSONObject().put("sender_conversation_id", "alice").put("message_id", "wire")
        .put("text", "Meeting").put("history_id", "h12")
    private val data = JSONObject().put("group_id", group).put("state", "active")
        .put("latest_history_id", "h12").put("unread_count", 2).put("messages", JSONArray().put(message))

    @Test fun groupInfoRequiresSenderBoundHistoryHandle() {
        val scope = HistoryScope(group = group)
        val item = groupBubbles(data).single()
        val request = messageKey(scope, item)!!.request()
        assertEquals("h12", request.getString("message_id"))
        assertEquals(group, request.getString("group_id"))
        assertFalse(request.has("conversation_id"))
        message.remove("history_id")
        assertNull(messageKey(scope, groupBubbles(data).single()))
    }

    @Test fun directMessageAndFileInfoUseOnlyTheirTrackedItemId() {
        val scope = HistoryScope(direct = "alice")
        val item = JSONObject().put("kind", "message").put("item_id", "d12")
        val request = messageKey(scope, item)!!.request()
        assertEquals("alice", request.getString("conversation_id"))
        assertEquals("d12", request.getString("message_id"))
        assertFalse(request.has("group_id"))
        assertNull(messageKey(HistoryScope(), item))
        assertEquals("d12", messageKey(scope, item.put("kind", "transfer"))!!.id)
        assertNull(messageKey(scope, item.put("item_id", "")))
        assertNull(messageKey(scope, item.put("kind", "separator").put("item_id", "d1")))
    }

    @Test fun localLookupHasNoDiagnosticOrPaginationFields() {
        val groupKey = messageKey(HistoryScope(group = group), groupBubbles(data).single())!!
        val req = groupKey.request()
        assertEquals(setOf("group_id", "message_id"), req.keys().asSequence().toSet())
        val direct = MessageKey(HistoryScope(direct = "peer"), "m4")
        assertEquals(setOf("conversation_id", "message_id"), direct.request().keys().asSequence().toSet())
    }

    @Test fun routeLabelsComeFromTheLocalAllowlistOnly() {
        for ((wire, label) in mapOf("lan" to "Local network", "bluetooth" to "Bluetooth",
            "p2p_wifi" to "Wi-Fi Direct", "internet" to "Internet", "relay" to "Relay",
            "mailbox" to "Offline relay", "mixed" to "Multiple routes")) {
            val safe = RouteDetails.read(JSONObject().put("route", wire))
            assertEquals(label, safe.route)
            assertEquals("Route", safe.title)
            assertNull(safe.hops)
        }
        for (input in listOf("lan / 198.51.100.7", "creator-secret", "bluetooth/lan", "LAN",
                JSONObject().put("name", "private-name"), JSONArray().put("lan"), 1, JSONObject.NULL)) {
            assertEquals("Unknown", RouteDetails.read(JSONObject().put("route", input)).route)
        }
    }

    @Test fun hopsRequireIntegerInProtocolRangeWithoutCoercion() {
        val source = JSONObject().put("route", "bluetooth")
        for (count in 1..7) {
            assertEquals(count, RouteDetails.read(source.put("hops", count)).hops)
            assertEquals(count, RouteDetails.read(source.put("hops", count.toLong())).hops)
        }
        for (bad in listOf("4", "1.0", 2.0, 7.5, true, -1, 0, 8, Long.MAX_VALUE,
                4294967297L, JSONObject.NULL, JSONObject().put("value", 3))) {
            assertNull(RouteDetails.read(source.put("hops", bad)).hops)
        }
    }

    @Test fun hostileLegacyFieldsAreNeverReadOrRetained() {
        val accessed = mutableSetOf<String>()
        val response = object : JSONObject() {
            override fun opt(key: String?): Any? {
                accessed += requireNotNull(key)
                check(key in setOf("route", "hops", "forwarded"))
                return super.opt(key)
            }
        }
        response.put("route", "lan").put("hops", 1)
            .put("next_offset", 32)
            .put("nodes", JSONArray().put(JSONObject().put("address", "198.51.100.7")
                .put("name", "private-name").put("info", "private-details").put("id", "private-id")))
            .put("debug", "private-marker")
        val safe = RouteDetails.read(response)
        assertEquals(setOf("route", "hops", "forwarded"), accessed)
        assertEquals("Route", safe.title)
        assertEquals("Local network", safe.route)
        assertEquals(1, safe.hops)
        val fields = RouteDetails::class.java.declaredFields.filterNot {
            java.lang.reflect.Modifier.isStatic(it.modifiers)
        }
        assertEquals(setOf("title", "route", "hops"), fields.map { it.name }.toSet())
    }

    @Test fun forwardedPostsShowOnlyTheFinalLink() {
        val result = JSONObject().put("route", "p2p_wifi").put("forwarded", true)
            .put("prior_route", "internet").put("hops", 2)
        val final = RouteDetails.read(result)
        assertEquals("Final link", final.title)
        assertEquals("Wi-Fi Direct", final.route)
        assertNull(final.hops)
        result.remove("prior_route")
        assertNull(RouteDetails.read(result).hops)
        assertEquals("Route", RouteDetails.read(result.put("forwarded", "true")).title)
    }

    @Test fun legacyForwardingIsPresenceOnlyAndNeverReadsACombinedHopCount() {
        val response = object : JSONObject() {
            override fun opt(key: String?): Any? {
                check(key == "route") { "Unexpected field read" }
                return super.opt(key)
            }
        }
        response.put("route", "bluetooth").put("hops", 3)
        for (legacy in listOf("internet", "sensitive-name", JSONObject.NULL, JSONObject().put("bad", "value"))) {
            response.put("prior_route", legacy)
            val safe = RouteDetails.read(response)
            assertEquals("Final link", safe.title)
            assertEquals("Bluetooth", safe.route)
            assertNull(safe.hops)
        }
    }

    @Test fun countsMustAgreeWithTheReportedTransport() {
        val response = JSONObject().put("hops", 2)
        for (wire in listOf("lan", "internet", "p2p_wifi", "unknown", "malformed"))
            assertNull(RouteDetails.read(response.put("route", wire)).hops)
        for (wire in listOf("relay", "mailbox"))
            assertEquals(2, RouteDetails.read(response.put("route", wire)).hops)
        response.put("hops", 4)
        for (wire in listOf("relay", "mailbox"))
            assertNull(RouteDetails.read(response.put("route", wire)).hops)
    }

    @Test fun groupBadgeReflectsUnreadCountIndependentlyOfInvites() {
        fun row() = inboxWithGroups(JSONObject(), JSONObject().put("groups", JSONArray().put(data)))!!.entries("rows").single()
        assertTrue(row().getBoolean("unread"))
        assertEquals(2, row().getInt("unread_count"))
        assertEquals("h12", row().getString("latest_history_id"))
        data.put("unread_count", 0)
        assertFalse(row().getBoolean("unread"))
        data.put("state", "invited")
        assertTrue(row().getBoolean("unread"))
        assertEquals(0, row().getInt("unread_count"))
    }

    @Test fun onlyCurrentNewestMessageCanAdvanceReadPosition() {
        val newest = groupBubbles(data).single()
        assertEquals("h12", groupReadTarget(data, newest))
        assertNull(groupReadTarget(data, null))
        assertNull(groupReadTarget(data.put("has_later", true), newest))
        assertNull(groupReadTarget(data.put("has_later", false).put("latest_history_id", "h13"), newest))
        assertNull(groupReadTarget(data.put("latest_history_id", "h12").put("unread_count", 0), newest))
        assertNull(groupReadTarget(data.put("unread_count", 2).put("state", "invited"), newest))
    }
}
