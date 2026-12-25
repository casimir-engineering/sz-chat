package org.telegram.friends

import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class AssistantTest {
    private val gid = "ca".repeat(16)
    private val group = "group:$gid"
    private val inbox = JSONObject("""{"rows":[{"conversation_id":"a","title":"Ada","subtitle":"Private note"},
        {"conversation_id":"b","title":"Hidden","subtitle":"Not selected"}]}""")
    private val groups = JSONObject("""{"groups":[{"group_id":"$gid","title":"Bo","preview":"Group details","state":"active"}]}""")
    private val directory = chatDirectory(inbox, groups)
    private val base = Folders(10, listOf(ChatFolder("f1", "Work", setOf("a", group))), false)
    private val agent = Agent("agent1", "Assistant", DEFAULT_MODEL, 1, Access())
    private val initial = LocalControls(ChatIndex(pins = listOf("b", "a", "c")), DeviceOptions(DisplayMode.SYSTEM, 16, 16, true))

    @Test fun folderMembershipAndBatchOperationsUseStableKeys() {
        val folder = requireNotNull(base.named("f1"))
        assertEquals(setOf("a", group), folder.chats)
        assertEquals(groupKey(gid), localChatId(group))
        assertTrue(editFolder(folder, "Work", setOf(group, "a")).isEmpty())
        val request = base.request(editFolder(folder, "Colleagues", setOf(group, "b")), false)
        assertEquals(10L, request.getLong("revision"))
        assertFalse(request.getBoolean("agent"))
        assertEquals(listOf("rename", "set"), request.entries("actions").map { it.getString("op") })
        assertEquals(listOf(group, "b"), request.entries("actions").last().strings("chat_ids"))
        val ids = setOf("a", groupKey(gid))
        val pinned = initial.chats.batch(ids, pin = true, archive = true)
        assertEquals(listOf(groupKey(gid), "b", "a", "c"), pinned.pins)
        assertEquals(ids, pinned.archived)
        assertEquals(listOf("b", "c"), pinned.batch(ids, pin = false).pins)
        assertEquals(ids, ids.toggleChat("a").toggleChat("a"))
        assertThrows(IllegalArgumentException::class.java) { editFolder(null, " ", ids) }
    }

    @Test fun switchAndRevocationClearTranscriptContextAndDraft() {
        val session = AssistantSession("synthetic")
        session.choose(agent)
        for (next in listOf(agent.copy(id = "other"), agent.copy(id = "third"))) {
            session.turns += Turn(true, "private")
            session.once = Access(all = true)
            session.draft.value = Draft("private draft")
            session.choose(next)
            assertTrue(session.turns.isEmpty() && session.draft.value.empty)
            assertFalse(session.once.granted)
        }
    }

    @Test fun allChatsExcludesPendingBlockedAndNonMemberGroups() {
        val ok = JSONObject("""{"conversation_id":"ok","drop_label":"send"}""")
        val excluded = listOf(
            JSONObject("""{"conversation_id":"blocked","drop_label":"send","blocked":true}"""),
            JSONObject("""{"conversation_id":"pending","waiting":{"kind":"request"}}"""),
            JSONObject("""{"conversation_id":"group/x","kind":"group","group_state":"invited"}"""))
        val available = accessibleChats((listOf(ok) + excluded).associateBy { it.getString("conversation_id") })
        assertEquals(setOf("ok"), available.keys)
    }

    @Test fun transportRejectsTruncatedRepliesAndHeaderInjection() {
        assertTrue(validModel(DEFAULT_MODEL))
        assertFalse(validSecret("a\r\nOtherHeader"))
        assertFalse(validModel("model"))
        val response = JSONObject("""{"choices":[{"finish_reason":"stop","message":{"content":"reply"}}]}""")
        assertEquals("reply", completion(response))
        response.getJSONArray("choices").getJSONObject(0).put("finish_reason", "length")
        assertThrows(ModelFailure::class.java) { completion(response) }
    }
}
