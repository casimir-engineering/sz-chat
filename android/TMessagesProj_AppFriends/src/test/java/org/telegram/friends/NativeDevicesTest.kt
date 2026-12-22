package org.telegram.friends

import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class NativeDevicesTest {
    @Test fun approvalAndRevocationUseTheChosenRowOnly() {
        val join = "a".repeat(32)
        val approval = JSONObject().put("action", "approve_join").put("join_id", join).put("irrelevant", "ignored")
        assertEquals("approve_join", deviceIntent(approval, join)?.name)
        assertEquals(setOf("join_id"), deviceIntent(approval, join)?.fields?.keys()?.asSequence()?.toSet())
        assertNull(deviceIntent(approval, "b".repeat(32)))
        val device = "d_" + "0".repeat(16)
        val removal = JSONObject().put("action", "revoke_device").put("device_id", device)
        assertNull(deviceIntent(removal, device))
        removal.put("confirm", JSONObject())
        assertEquals(device, deviceIntent(removal, device)?.fields?.string("device_id"))
        assertNull(deviceIntent(removal, "d_" + "1".repeat(16)))
    }

    @Test fun onlyAConfirmedResetOfferCanOpenPairingAfterReset() {
        val action = JSONObject().put("action", "reset_friends")
        assertNull(deviceIntent(action))
        action.put("then", "open_join")
        assertNull(deviceIntent(action))
        action.put("confirm", JSONObject())
        assertEquals("reset", deviceIntent(action)?.fields?.string("confirm"))
        assertNull(deviceIntent(JSONObject().put("action", "delete_history")))
    }

    @Test fun joinFieldsAreBoundedAndPasteCanContainCodeSeparators() {
        val action = JSONObject().put("action", "join_profile").put("friends_id", "  example-entry ")
        assertEquals("example-entry", deviceIntent(action)?.fields?.string("friends_id"))
        assertNull(deviceIntent(action.put("friends_id", "x".repeat(129))))
        assertEquals("12345678", joinCode("1234 5678-99", 8))
        assertEquals("129", joinCode("1０29x", 8))
    }
}
