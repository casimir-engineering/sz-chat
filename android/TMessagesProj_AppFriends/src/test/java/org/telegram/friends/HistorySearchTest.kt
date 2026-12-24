package org.telegram.friends

import kotlinx.coroutines.runBlocking
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class HistorySearchTest {
    private val gid = "bc".repeat(16)
    private val scope = HistoryScope(group = gid)
    private fun match(id: String, group: String = gid) = JSONObject()
        .put("group_id", group).put("conversation_id", "group:$group").put("message_id", id)
    private fun page(vararg ids: String, more: Boolean = false) = JSONObject()
        .put("results", JSONArray(ids.map { match(it) })).put("more", more)

    @Test fun scopedRequestsDoNotBroadenSearchOrSendWireMessageIds() {
        val req = scope.request("gate", 50, true)
        assertEquals(50, req.getInt("offset"))
        assertEquals(50, req.getInt("limit"))
        assertEquals(gid, req.getString("group_id"))
        assertFalse(req.has("conversation_id"))
        assertFalse(req.has("include_groups"))
        assertTrue(HistoryScope().request("gate", 0, true).getBoolean("include_groups"))
        assertFalse(HistoryScope().request("gate", 0, false).has("include_groups"))
        val direct = HistoryScope(direct = "peer")
        assertEquals("peer", direct.request("gate", 0, false).getString("conversation_id"))
        assertFalse(direct.request("gate", 0, true).has("include_groups"))
        assertFalse(direct.accepts(match("h8")))
        assertFalse(scope.accepts(match("h8", "aa".repeat(16))))
        assertFalse(HistoryScope().accepts(match("h8").put("conversation_id", "peer")))
        assertFalse(HistoryScope().accepts(match("h8").apply { remove("group_id") }))
        assertTrue(runCatching { scope.request("gate", 10, false) }.isFailure)
    }

    @Test fun directAndOwnerGroupJumpsUseLocalHistoryHandlesForCollidingWireIds() {
        for (mode in listOf("direct", "owner")) {
            fun row(sender: String, handle: String) = JSONObject().put("sender_conversation_id", sender)
                .put("message_id", "same").put("history_id", handle).put("text", "gate")
            val data = JSONObject().put("distribution", mode).put("state", "active")
                .put("highlight_item_id", "h8").put("messages", JSONArray().put(row("a", "h8")).put(row("b", "h9")))
            val bubbles = groupBubbles(data)
            assertEquals(listOf("h9", "h8"), bubbles.map { it.string("item_id") })
            assertFalse(bubbles.first().getBoolean("highlighted"))
            assertTrue(bubbles.last().getBoolean("highlighted"))
            assertTrue(groupBubbles(data.put("state", "invited")).isEmpty())
        }
    }

    @Test fun pagingSkipsFilteredRowsAndStableKeysDeduplicateIncomingData() = runBlocking {
        val jumps = mutableListOf<String>()
        val search = HistorySearch(scope, true) { jumps.add(it) }
        search.edit("gate")
        search.fetch(search.revision) { page("h5", "h4", more = true).put("next_offset", 3) }
        assertEquals("h5", jumps.single())
        search.select(1)
        search.more(next = true)
        search.fetch(search.revision) {
            assertEquals(3, it.getInt("offset"))
            page("h4", "h3")
        }
        assertEquals(listOf("h5", "h4", "h3"), jumps)
        assertEquals(3, search.hits.size)
        assertFalse(search.page.more)
        assertFalse(search.failed)
        search.select(1)
        assertEquals("h4", jumps.last())
        search.edit(null)
        assertFalse(search.visible)
        assertTrue(search.hits.isEmpty())
    }

    @Test fun obsoleteResponsesCannotJumpOrReplaceCurrentQuery() = runBlocking {
        val search = HistorySearch(scope, true) { fail("No valid match expected") }
        search.edit("first")
        search.fetch(search.revision) {
            search.edit("second")
            page("h1")
        }
        assertEquals("second", search.input)
        assertTrue(search.loading)
        assertTrue(search.hits.isEmpty())
        search.fetch(search.revision) { error("offline") }
        assertTrue(search.failed)
        search.more()
        search.fetch(search.revision) { page() }
        assertFalse(search.failed)
        assertFalse(search.loading)
    }

    @Test fun limitsAreUtf16SafeAndLegacyPagesCannotLoop() {
        val search = HistorySearch(scope, true) {}
        search.edit("a".repeat(199) + "🛖")
        assertEquals(199, search.input!!.length)
        assertFalse(HistoryPage().append(scope, page(more = true), true).more)
        assertFalse(HistoryPage().append(scope, page("h1", more = true), false).more)
        assertTrue(runCatching { HistoryPage().append(scope, page("h1").put("next_offset", -1), true) }.isFailure)
    }
}
