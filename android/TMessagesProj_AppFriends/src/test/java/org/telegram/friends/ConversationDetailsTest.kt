package org.telegram.friends

import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class ConversationDetailsTest {
    @Test fun helperActionsAreBoundToTheOpenConversation() {
        for (kind in listOf("accept_request", "decline_request", "cancel_request", "mark_verified",
            "accept_key_change", "delete_history", "remove_friend", "block", "unblock")) {
            val action = JSONObject().put("action", kind).put("conversation_id", "other")
            val fields = requireNotNull(contactActionFields("contact", action, false))
            assertEquals("contact", fields.getString("conversation_id"))
            assertEquals(1, fields.length())
        }
        assertNull(contactActionFields("contact", JSONObject().put("action", "show_file"), false))
        assertNull(contactActionFields("contact", JSONObject().put("action", "send_message"), false))
        assertNull(contactActionFields("", JSONObject().put("action", "block"), false))
    }

    @Test fun removeOnlyDeletesHistoryWhenThePersonExplicitlyChecksTheOfferedOption() {
        val action = JSONObject("""{"action":"remove_friend","confirm":{"option":{"field":"delete_history"}}}""")
        assertFalse(requireNotNull(contactActionFields("contact", action, false)).has("delete_history"))
        assertTrue(requireNotNull(contactActionFields("contact", action, true)).getBoolean("delete_history"))
        assertFalse(requireNotNull(contactActionFields("contact",
            JSONObject("""{"action":"remove_friend","confirm":{"option":{"field":"other"}}}"""), true)).has("other"))
        assertFalse(requireNotNull(contactActionFields("contact",
            JSONObject("""{"action":"block","confirm":{"option":{"field":"delete_history"}}}"""), true)).has("delete_history"))
    }
}
