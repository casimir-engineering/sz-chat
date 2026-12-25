package org.telegram.friends

import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class MessageOperationsTest {
    private fun row(id: String) = JSONObject().put("conversation_id", id).put("title", "Name $id")
        .put("drop_label", "Send").put("subtitle", "Last message").put("time_label", "12:20")

    private fun list(vararg rows: JSONObject, account: String = "owner") = JSONObject()
        .put("footer", JSONObject().put("friends_id", account)).put("rows", JSONArray(rows.toList()))

    private fun history(id: String, size: Int = 1) = JSONObject().put("conversation_id", id)
        .put("items", JSONArray(List(size) {
            JSONObject().put("kind", "message").put("item_id", "msg-$it").put("text", "Hello")
                .put("actions", JSONArray().put(JSONObject().put("action", "retry_item")))
                .put("file", JSONObject().put("name", "Report").put("path", "/private/file"))
        }))

    @Test fun replyFormatRoundTripsMultilineAndEmptyLines() {
        val quote = "蓝色\n\n📖"
        val wire = replyText(quote, "Here\nis my answer")
        assertEquals("> 蓝色\n> \n> 📖\n\nHere\nis my answer", wire)
        assertEquals(QuotedMessage(quote, "Here\nis my answer"), splitReply(wire))
        val item = JSONObject().put("kind", "message").put("text", wire)
        assertEquals("Here\nis my answer", replyExcerpt(item))
        assertEquals(wire, forwarded(item)?.text)
    }

    @Test fun capAvoidsSplittingSurrogatePairs() {
        val quote = splitReply(replyText("📖".repeat(260), "yes"))!!.quote
        assertEquals(240, quote.codePointCount(0, quote.length))
        assertEquals("📖".repeat(239) + "…", quote)
        assertNull(splitReply("> " + "a".repeat(241) + "\n\nbody"))
    }

    @Test fun regularTextIsNeverSilentlyDiscarded() {
        for (text in listOf("hello", "> only a quote", "> line\nplain\n\nbody", "> \n\nbody", ">word\n\nbody")) {
            assertNull(splitReply(text))
            assertEquals(text, Draft(text).body)
        }
    }

    @Test fun replyRetainsBodyAndRestoredToken() {
        val start = Draft().replyingTo("Previous")
        assertTrue(start.empty)
        val answer = start.withBody("Answer")
        val restored = Draft(answer.text, answer.files, answer.token)
        assertEquals("Answer", restored.body)
        assertEquals("> Previous\n\nAnswer", restored.fields("a").getString("text"))
        assertEquals(answer.token, restored.fields("a").getString("client_token"))
        assertNotEquals(answer.token, restored.withBody("Edited").token)
        assertEquals("Answer", restored.replyingTo(null).text)
    }

    @Test fun forwardingOnlyIncludesEligibleFriendsAndText() {
        val targets = list(row("a"), row("b"), row("c").put("blocked", true), row("d").put("kind", "you"),
            row("e").put("drop_label", JSONObject.NULL), row("f").put("title", ""))
        assertEquals(listOf("a", "b", "d"), forwardRecipients(targets, "NAME").map { it.string("conversation_id") })
        assertNull(forwarded(JSONObject().put("kind", "transfer").put("text", "private path")))
    }

    @Test fun confirmationsAreBoundToTheOriginalItemAndRecheckAvailability() {
        for ((name, field) in mapOf("cancel_message" to "message_id", "retry_item" to "item_id",
            "accept_offer" to "transfer_id", "decline_offer" to "transfer_id", "cancel_transfer" to "transfer_id")) {
            val item = JSONObject().put("kind", if (field == "transfer_id") "transfer" else "message")
                .put("item_id", "m").put("transfer_id", "f")
            val action = JSONObject().put("action", name).put("label", "Action")
            item.put("actions", JSONArray().put(action))
            assertTrue(needsConfirmation(action))
            val operation = requireNotNull(messageCommand(item, action))
            assertEquals(if (field == "transfer_id") "f" else "m", operation.arguments().getString(field))
            val pending = PendingAction("m", operation)
            val snapshot = JSONObject().put("items", JSONArray().put(item))
            assertTrue(pending.stillOffered(snapshot))
            assertFalse(pending.stillOffered(null))
            assertNull(messageCommand(item, JSONObject(action.toString())))
            action.put("confirm", JSONObject())
            assertFalse(pending.stillOffered(snapshot))
            item.put("actions", JSONArray())
            assertFalse(pending.stillOffered(snapshot))
        }
    }

    @Test fun cacheStripsPathsCommandsAndExcessHistory() {
        val list = list(row("a"))
        val cache = RecentChats()
        cache.keep("owner", history("a", 70), true, list)
        val items = cache.get("a", true, list)!!.entries("items")
        assertEquals(24, items.size)
        assertEquals("msg-69", items.last().string("item_id"))
        assertTrue(items.none { it.has("actions") || it.getJSONObject("file").has("path") })
        cache.keep("owner", history("a", 0), true, list)
        assertNull(cache.get("a", true, list))
    }

    @Test fun cacheNeverSurvivesResetBlockRemovalOrHistoryChange() {
        val original = list(row("a"))
        for (changed in listOf(null, list(), list(row("a"), account = "new"), list(row("a").put("blocked", true)),
            list(row("a").put("subtitle", "No messages yet")), list(row("a")).put("state", "device_removed"))) {
            val cache = RecentChats()
            cache.keep("owner", history("a"), true, original)
            assertNotNull(cache.get("a", true, original))
            assertNull(cache.get("a", true, changed))
            assertNull(cache.get("a", true, original))
        }
        val cache = RecentChats()
        cache.keep("owner", history("a"), true, original)
        cache.update(false, original)
        assertNull(cache.get("a", true, original))
        cache.keep("wrong", history("a"), true, original)
        assertNull(cache.get("a", true, original))
    }

    @Test fun cacheIsBounded() {
        val rows = list(*(1..7).map { row("$it") }.toTypedArray())
        val cache = RecentChats()
        for (id in 1..7) cache.keep("owner", history("$id"), true, rows)
        assertNull(cache.get("1", true, rows))
        assertNotNull(cache.get("7", true, rows))
    }
}
