package org.telegram.friends

import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test
import java.io.File

class AssistantTest {
    private val gid = "ca".repeat(16)
    private val group = "group:$gid"
    private val inbox = JSONObject("""{"rows":[{"conversation_id":"a","title":"Ada","subtitle":"Private note"},
        {"conversation_id":"b","title":"Hidden","subtitle":"Not selected"}]}""")
    private val groups = JSONObject("""{"groups":[{"group_id":"$gid","title":"Bo","preview":"Group details","state":"active"}]}""")
    private val directory = chatDirectory(inbox, groups)
    private val base = Folders(10, listOf(ChatFolder("f1", "Work", setOf("a", group))), false)
    private val tools = assistantTools(false, true, true)
    private val agent = Agent("agent1", "Assistant", DEFAULT_MODEL, 1, Access())
    private fun question(titles: Boolean, preview: Boolean, share: Boolean = false): Question {
        val once = Access(chats = setOf("a", group), titles = titles, excerpts = preview, shareFolders = share)
        return Question(base, "Organize", agent, once, sharedChats(directory, base, agent.grant, once), emptyList(), tools)
    }
    private val initial = LocalControls(ChatIndex(pins = listOf("b", "a", "c")), DeviceOptions(DisplayMode.SYSTEM, 16, 16, true))

    @Test fun filtersSelectionAndOnlyExplicitlySharedFields() {
        val names = question(true, false).fields()
        assertEquals(listOf("a", group), names.entries("chats").map { it.getString("id") })
        assertEquals(listOf("Ada", "Bo"), names.entries("chats").map { it.getString("title") })
        assertTrue(names.entries("chats").none { it.has("excerpt") })
        for (unshared in listOf("Hidden", "Not selected", "Private note", "Group details", "Work")) {
            assertFalse(names.toString().contains(unshared))
        }
        val previews = question(false, true).fields()
        assertTrue(previews.entries("chats").all { it.getString("title").isEmpty() })
        assertEquals(listOf("Private note", "Group details"), previews.entries("chats").map { it.getString("excerpt") })
        val anonymous = question(false, false).chats
        assertTrue(anonymous.size == 2 && anonymous.all { it.title.isEmpty() && it.excerpt == null })
        assertEquals(emptyList<SharedChat>(), sharedChats(directory, base, Access(), Access()))
        assertEquals(0, names.getJSONArray("history").length())
        assertTrue(question(true, false).copy(prompt = "sk-or-v1-test-only").containsCredential(""))
        assertTrue(question(false, true).containsCredential("Group details"))
        assertFalse(question(true, false).containsCredential("Group details"))
    }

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

    @Test fun undoAfterVaultRoundTripKeepsManualEdits() {
        val changed = initial.apply(listOf(Control(Tool.DRAFT, "Message", listOf(group)), Control(Tool.THEME, "night", emptyList()),
            Control(Tool.PIN, "", listOf(group)), Control(Tool.UNPIN, "", listOf("a")), Control(Tool.ARCHIVE, "", listOf("a", group))))
            .apply(listOf(Control(Tool.THEME, "sunset", emptyList()), Control(Tool.TEXT_SIZE, "24", emptyList())))
        val restored = changed.copy(chats = ChatIndex.decode(changed.chats.encode(), File(".")))
        assertEquals(initial, restored.undo())
        val manual = restored.copy(chats = restored.chats.edit(groupKey(gid), Draft("Changed")).archive("a").archive("other"),
            look = restored.look.copy(theme = DisplayMode.DAY))
        val undone = manual.undo()
        assertEquals("Changed", undone.chats.drafts.getValue(groupKey(gid)).text)
        assertEquals(DisplayMode.DAY, undone.look.theme)
        assertEquals(16, undone.look.size)
        assertEquals(setOf("other"), undone.chats.archived)
        assertEquals(initial.chats.pins, undone.chats.pins)
        assertTrue(undone.chats.assistantEdits.isEmpty())
        assertThrows(IllegalStateException::class.java) { manual.apply(listOf(Control(Tool.DRAFT, "No", listOf(group)))) }
    }

    @Test fun decisionsUseConcreteTitlesAndRejectUnknownActions() {
        fun read(op: String, ref: String = group, share: Boolean = true): Proposal {
            val action = folderAction(op, "f1", listOf(ref))
            val result = JSONObject().put("actions", JSONArray().put(action)).put("reply", "Review")
            return Proposal.read(question(true, false, share), "test", result.put("ticket", "test"), directory)
        }
        assertEquals("Add “Bo” to “Work”", read("add").review.single())
        assertThrows(IllegalStateException::class.java) { read("send_message") }
        assertThrows(NoSuchElementException::class.java) { read("add", "b") }
        assertThrows(IllegalArgumentException::class.java) { read("add", share = false) }
        val setting = JSONObject("""{"actions":[{"op":"setting","key":"hops","label":"Set maximum hops to 4","value":4}]}""")
        assertEquals("Set maximum hops to 4", Proposal.read(question(true, false), "test", setting.put("ticket", "test"), directory).review.single())
    }

    @Test fun rejectRawNativeMethodsUnselectedChatsAndMalformedControls() {
        fun parse(id: String, value: String = "", ids: List<String> = emptyList()) = Control.parse(
            JSONObject().put("id", id).put("value", value).put("chat_ids", JSONArray(ids)), tools, setOf("a", group))
        assertEquals(Tool.PIN, parse("pin", ids = listOf(group)).tool)
        assertEquals(Tool.THEME, parse("theme", "sunset").tool)
        assertEquals(Tool.CALL, parse("call", ids = listOf("a")).tool)
        for (id in listOf("send_message", "call_start", "set_notifications", "updates", "chat_folders_apply"))
            assertThrows(NoSuchElementException::class.java) { parse(id) }
        assertThrows(IllegalArgumentException::class.java) { parse("pin", ids = listOf("b")) }
        assertThrows(IllegalArgumentException::class.java) { parse("draft", "message", listOf(group, "a")) }
        assertThrows(IllegalArgumentException::class.java) { parse("chat", "https://example.com", listOf("a")) }
        assertThrows(IllegalArgumentException::class.java) { parse("text_size", "200") }
        assertThrows(IllegalArgumentException::class.java) { parse("theme", "bad") }
        assertThrows(IllegalArgumentException::class.java) { parse("settings", ids = listOf("a")) }
    }

    @Test fun reversibleDeviceSettingsHonorLaterManualEdits() {
        val changes = listOf("text_priority" to "off", "background_calls" to "off", "sunset_city" to "Shenzhen").map { (id, value) ->
            Control.parse(JSONObject().put("id", id).put("value", value).put("chat_ids", JSONArray()), tools, emptySet())
        }
        val applied = initial.apply(changes)
        assertFalse(applied.look.textPriority || applied.look.backgroundCalls)
        assertEquals("Shenzhen", applied.look.city)
        assertEquals(initial, applied.undo())
        assertEquals("Beijing", applied.copy(look = applied.look.copy(city = "Beijing")).undo().look.city)
    }

    @Test fun perFieldPermissionsFollowFolderChangesAndNeverExpandOtherScopes() {
        val names = Access(folders = setOf("f1"), titles = true)
        val preview = Access(chats = setOf("b", group), excerpts = true)
        val visible = sharedChats(directory, base, names, preview).associateBy { it.ref }
        assertEquals("Ada", visible.getValue("a").title)
        assertNull(visible.getValue("a").excerpt)
        assertEquals("", visible.getValue("b").title)
        assertEquals("Not selected", visible.getValue("b").excerpt)
        assertEquals("Bo", visible.getValue(group).title)
        assertEquals("Group details", visible.getValue(group).excerpt)
        val changed = base.copy(items = listOf(ChatFolder("f1", "Work", setOf("b"))))
        assertEquals("b", sharedChats(directory, changed, names, Access()).single().ref)
        assertEquals(3, sharedChats(directory, base, Access(all = true), Access()).size)
        assertEquals(names, Access.read(names.encode()))
        val huge = (0..2000).associate { it.toString() to JSONObject() }
        assertThrows(ModelFailure::class.java) { sharedChats(huge, base, Access(all = true), Access()) }
    }

    @Test fun approvalRequiresMatchingTicketEvenWithoutFolderActions() {
        val request = question(false, false)
        val response = JSONObject("""{"ticket":"expected","actions":[],"controls":[{"id":"settings","value":"","chat_ids":[]}]}""")
        assertThrows(IllegalArgumentException::class.java) { Proposal.read(request, "other", response, directory) }
        val approved = Proposal.read(request, "expected", response, directory).approval()
        assertEquals("expected", approved.getString("ticket"))
        assertEquals("agent1", approved.getString("agent_id"))
        assertEquals(1L, approved.getLong("agent_version"))
        assertTrue(approved.getBoolean("agent"))
        assertEquals(0, approved.getJSONArray("actions").length())
        assertFalse(request.fields().has("ticket"))
    }

    @Test fun switchAndRevocationClearKeyTranscriptContextAndDraft() {
        val session = AssistantSession("synthetic")
        session.choose(agent)
        for (next in listOf(agent.copy(id = "other"), agent.copy(id = "other", version = 2))) {
            session.secret = "local"
            session.turns += Turn(true, "private")
            session.history = true
            session.once = Access(all = true)
            session.draft.value = Draft("private draft")
            session.choose(next)
            assertTrue(session.secret.isEmpty() && session.turns.isEmpty() && session.draft.value.empty)
            assertFalse(session.history || session.once.granted)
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
