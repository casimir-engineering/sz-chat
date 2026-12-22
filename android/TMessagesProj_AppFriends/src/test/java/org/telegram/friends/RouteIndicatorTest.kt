package org.telegram.friends

import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class RouteIndicatorTest {
    @Test fun idleAndCarryingUseLiveRoutesInHelperOrder() {
        val route = JSONObject("""{
            "kind":"online","method":"internet","label":"Online, direct",
            "live_routes":[{"method":"internet","state":"idle"},{"method":"relay","state":"carrying"},
                {"method":"relay","state":"idle"},{"method":"unknown","state":"carrying"}],
            "moving":["internet"],"moving_label":"Sending","vpn":{"ours":true}
        }""")
        val result = requireNotNull(connection(route))
        assertEquals(listOf(RouteMark("internet", shield = true), RouteMark("relay", true)), result.marks)
        assertEquals("Online, direct, Sending", result.description)
        assertFalse(result.dim)
    }

    @Test fun nearbyPresenceReplacesOfflineAndDeduplicatesConnectedMethods() {
        val found = JSONObject("""{"methods":["lan","bluetooth"],"label":"Local network and Bluetooth"}""")
        val local = requireNotNull(connection(JSONObject("""{"kind":"offline","label":"Offline"}"""), found))
        assertEquals(listOf(RouteMark("lan"), RouteMark("bluetooth")), local.marks)
        assertEquals("Local network and Bluetooth", local.label)
        assertFalse(local.dim)
        val route = JSONObject("""{"kind":"local","method":"p2p_wifi","carried":["p2p_wifi","lan"],"moving":["lan"]}""")
        assertEquals(listOf(RouteMark("p2p_wifi"), RouteMark("lan", true), RouteMark("bluetooth")),
            connection(route, found)?.marks)
    }

    @Test fun oldHelperAndUnknownStateFallbacks() {
        assertNull(connection(null))
        assertNull(connection(JSONObject("""{"kind":"none"}""")))
        assertTrue(connection(JSONObject("""{"kind":"offline"}"""))!!.dim)
        val connecting = connection(JSONObject("""{"kind":"connecting"}"""))!!
        assertTrue(connecting.dim)
        assertEquals(listOf(RouteMark("internet")), connecting.marks)
        for ((kind, method) in listOf("local" to "lan", "online" to "internet")) {
            val route = JSONObject().put("kind", kind).put("method", "unknown")
            assertEquals(listOf(RouteMark(method)), connection(route)?.marks)
        }
    }

    @Test fun onlyOfferPrivatePreviews() {
        assertTrue(canRunInline(JSONObject("""{"action":"open_file","label":"Open"}""")))
        for (action in listOf("show_file", "share", "show", "locate_file")) {
            assertFalse(canRunInline(JSONObject().put("action", action).put("label", "Export")))
        }
    }

    @Test fun neverRunDestructiveOrArmedActionsInline() {
        val action = JSONObject("""{"action":"accept_offer","label":"Accept"}""")
        assertTrue(canRunInline(action))
        assertFalse(canRunInline(action.put("arm", JSONObject())))
        assertFalse(canRunInline(action.removeAndConfirm()))
        assertFalse(canRunInline(JSONObject("""{"action":"cancel_transfer","label":"Cancel"}""")))
    }
    private fun JSONObject.removeAndConfirm() = apply { remove("arm"); put("confirm", JSONObject()) }
}
