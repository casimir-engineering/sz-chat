package org.telegram.friends

import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class NearbyTest {
    private fun action(name: String) = JSONObject().put("action", name)
    private fun inbox(vararg rows: JSONObject) = JSONObject().put("rows", JSONArray(rows.toList()))
    private fun nearby(vararg people: JSONObject) = JSONObject().put("people", JSONArray(people.toList()))
    private fun row(id: String) = JSONObject().put("conversation_id", id).put("title", "Sam")
    private fun incoming(id: String) = row(id).put("waiting", JSONObject().put("kind", "request"))
        .put("actions", JSONArray().put(action("accept_request")).put(action("decline_request")).put(action("block")))
    private fun stranger(id: String) = JSONObject().put("title", "Sam").put("nearby_id", id)
        .put("action", action("send_request"))

    @Test fun sameDisplayNameNeverJoinsDiscoveryAndRequest() {
        val cards = nearbyPeople(inbox(incoming("40")), nearby(stranger("40"), row("40"), row("40")))
        assertEquals(2, cards.size)
        assertNotEquals(cards[0].key, cards[1].key)
        assertEquals(NearbyState.Incoming, cards[0].state)
        assertEquals("40", cards[0].fields("accept_request").getString("conversation_id"))
        assertFalse(cards[0].fields("decline_request").has("nearby_id"))
        assertEquals("40", cards[1].fields("send_request").getString("nearby_id"))
        assertFalse(cards[1].fields("send_request").has("conversation_id"))
        assertThrows(IllegalArgumentException::class.java) { cards[0].fields("block") }
        assertThrows(IllegalArgumentException::class.java) { cards[1].fields("accept_request") }
    }

    @Test fun requestsOutliveDiscoveryAndRetainWarnings() {
        val pending = row("23").put("request_direction", "outgoing")
        val answer = incoming("24").put("request_direction", "incoming").put("unconfirmed_answer", true)
            .put("subtitle", "Answered your request for 1234")
        val rows = nearbyPeople(inbox(pending, answer), nearby())
        assertTrue(rows[0].unconfirmed)
        assertEquals("Answered your request for 1234", rows[0].subtitle)
        assertEquals(NearbyState.Pending, rows[1].state)
        assertEquals("23", rows[1].fields("cancel_request").getString("conversation_id"))
        assertThrows(IllegalArgumentException::class.java) { rows[1].fields("accept_request") }
        val friend = row("23").put("drop_label", "Send")
        assertTrue(nearbyPeople(inbox(friend), nearby()).isEmpty())
        val chat = nearbyPeople(inbox(friend), nearby(), setOf("23")).single()
        assertEquals(NearbyState.Chat, chat.state)
        assertTrue(chat.offers.isEmpty())
        assertTrue(nearbyPeople(inbox(), nearby(), setOf("23")).isEmpty())
    }

    @Test fun noRowsForBlockedContactsOrAmbiguousHandles() {
        val data = nearby(stranger("46").put("conversation_id", "abc"), row("blocked"), row("unknown"),
            stranger("42").put("action", action("send_request").put("confirm", JSONObject())))
        assertTrue(nearbyPeople(inbox(incoming("blocked").put("blocked", true)), data).isEmpty())
        assertFalse(incomingRequest(incoming("42").put("waiting", JSONObject().put("kind", "key_change"))))
        val pending = row("11").put("subtitle", "Request sent")
        assertTrue(nearbyPeople(inbox(pending), nearby()).isEmpty())
    }

    @Test fun staleAndUnadvertisedControlsFailClosed() {
        val data = nearby().put("visibility", JSONObject().put("state", "hidden").put("action", action("start_visibility")))
        assertTrue(nearbyAction(data, "start_visibility"))
        assertFalse(nearbyAction(data, "stop_visibility"))
        data.getJSONObject("visibility").put("state", "visible")
        assertFalse(nearbyAction(data, "start_visibility"))
        data.put("note", JSONObject().put("action", action("open_settings").put("settings_target", "wifi")))
        assertTrue(nearbyAction(data, "open_settings", "wifi"))
        assertFalse(nearbyAction(data, "open_settings", "bluetooth"))
        assertFalse(nearbyAction(data, "open_settings", "https://example.org"))
        assertFalse(nearbyAction(data, "reset_friends"))
    }
}
