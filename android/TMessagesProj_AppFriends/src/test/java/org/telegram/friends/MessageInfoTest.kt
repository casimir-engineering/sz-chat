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

    @Test fun routePaginationIsScopedAndOnlyOfferedForKnownDebugPages() {
        val key = messageKey(HistoryScope(group = group), groupBubbles(data).single())!!
        for (offset in listOf(0, 32, 64, 32, 0)) {
            val req = key.request(offset)
            assertEquals("h12", req.getString("message_id"))
            assertEquals(group, req.getString("group_id"))
            assertEquals(offset, req.getInt("offset"))
            val result = JSONObject().put("next_offset", offset + 32)
            assertEquals(offset + 32, RouteDetails.read(result, true, offset).nextOffset)
            assertNull(RouteDetails.read(result, false, offset).nextOffset)
            assertNull(RouteDetails.read(result.put("next_offset", offset), true, offset).nextOffset)
            assertNull(RouteDetails.read(result.put("next_offset", offset + 1), true, offset).nextOffset)
        }
        assertTrue(runCatching { key.request(-32) }.isFailure)
    }

    @Test fun wifiDirectIsDistinctFromLanOnEitherGroupLegAndInDirectChats() {
        val route = JSONObject().put("route", "p2p_wifi").put("hops", 1)
        assertEquals(RouteDetails("Wi-Fi Direct", 1, emptyList()), RouteDetails.read(route, false))
        route.put("prior_route", "lan").put("hops", 2)
        assertEquals("Local network → Wi-Fi Direct", RouteDetails.read(route, true).route)
        route.put("prior_route", "p2p_wifi").put("route", "lan")
        assertEquals("Wi-Fi Direct → Local network", RouteDetails.read(route, false).route)
    }

    @Test fun groupRoutePreservesAuthorCreatorAndReaderInDeliveryOrder() {
        val source = JSONObject("""{
            "route":"lan","prior_route":"lan","hops":2,"nodes":[
                {"name":"Zoe","info":"Author"},
                {"name":"Alex","address":"creator-address","info":"Creator"},
                {"name":"You"}
            ]
        }""")
        val view = RouteDetails.read(source, true)
        assertEquals("Local network → Local network", view.route)
        assertEquals(2, view.hops)
        assertEquals(listOf(listOf("Zoe", "Author"), listOf("Alex", "creator-address", "Creator"),
            listOf("You")), view.nodes)
        assertEquals(RouteDetails("Local network → Local network", 2, emptyList()), RouteDetails.read(source, false))
        source.put("prior_route", "bluetooth").put("hops", 3)
        assertEquals(RouteDetails("Bluetooth → Local network", 3, emptyList()), RouteDetails.read(source, false))
    }

    @Test fun groupRouteWithAnUnrecordedLegDoesNotInferHopsFromVisibleNodes() {
        val source = JSONObject("""{
            "route":"lan","prior_route":"unknown","nodes":[{"name":"Creator"},{"name":"You"}]
        }""")
        val view = RouteDetails.read(source, true)
        assertEquals("Unknown → Local network", view.route)
        assertNull(view.hops)
        assertEquals(listOf(listOf("Creator"), listOf("You")), view.nodes)
        assertEquals(RouteDetails("Unknown → Local network", null, emptyList()), RouteDetails.read(source, false))
        source.remove("prior_route")
        assertEquals("Local network", RouteDetails.read(source, true).route)
    }

    @Test fun noNodeDataWithoutExplicitDebugMode() {
        val result = JSONObject().put("route", "bluetooth").put("hops", 2)
            .put("nodes", JSONArray().put(JSONObject().put("name", "Node A").put("address", "a1"))
                .put(JSONObject()).put(JSONObject().put("info", "Local device")))
        assertEquals(RouteDetails("Bluetooth", 2, emptyList()), RouteDetails.read(result, false))
        assertEquals(listOf(listOf("Node A", "a1"), listOf("Local device")), RouteDetails.read(result, true).nodes)
    }

    @Test fun unknownRoutesAndMissingHopCountsStayUnknown() {
        val result = JSONObject().put("route", "unrecognized")
        assertEquals(RouteDetails("Unknown", null, emptyList()), RouteDetails.read(result, false))
        assertNull(RouteDetails.read(result.put("hops", -2), false).hops)
        assertEquals(0, RouteDetails.read(result.put("hops", 0), false).hops)
        assertEquals("Multiple routes", RouteDetails.read(result.put("route", "mixed"), false).route)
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
