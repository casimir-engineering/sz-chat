package org.telegram.friends

import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class GroupModelTest {
    private val gid = "ab".repeat(16)
    private val token = "04".repeat(16)
    private fun friend(id: String) = JSONObject().put("conversation_id", id).put("title", id).put("drop_label", "Send")
    private val inbox = JSONObject().put("rows", JSONArray(listOf(
        friend("a"), friend("b"), friend("c").put("blocked", true), friend("you"),
        friend("d").put("waiting", JSONObject()), friend("e").put("drop_label", ""),
    )))

    @Test fun missingContactAvatarStillShowsInitials() {
        assertEquals("AL", initialsAvatar("Alex Lee").getString("initials"))
        assertEquals("🕊", initialsAvatar("🕊").getString("initials"))
        assertEquals("?", initialsAvatar(" ").getString("initials"))
    }

    @Test fun neededUpdateExplainsSnapshotAndCommandFailure() {
        val item = JSONObject().put("group_id", gid).put("state", "unavailable")
            .put("unavailable_reason", "group_needs_update").put("can_send", true)
        val data = JSONObject().put("groups", JSONArray().put(item))
        assertFalse(canSendGroup(item))
        assertTrue(groupUnavailable(item))
        assertEquals(GROUP_UPDATE_NOTICE, inboxWithGroups(inbox, data)?.entries("rows")?.first()?.string("subtitle"))
        assertEquals("Someone in this group needs to update SZ Chat first.",
            groupFailure(app.shenzhen.friends.plugin.FriendsException("group_needs_update")))
    }

    @Test fun namesCountCodePointsAndExcludeControlCharacters() {
        assertTrue(validGroupTitle("🍓".repeat(80)))
        assertFalse(validGroupTitle("🍓".repeat(81)))
        for (bad in listOf("", "\n", "a\nb", "a\u202eb", "a\u2029b", "x\u0000x")) assertFalse(validGroupTitle(bad))
    }

    @Test fun invitationUsesCurrentMembershipAndRejectsDuplicates() {
        assertEquals(listOf("a", "b"), groupMembers(inbox).map { it.string("conversation_id") })
        val fields = groupCreation("  Team  ", listOf("b", "a"), inbox, token)
        assertEquals(token, fields.getString("client_token"))
        assertEquals("Team", fields.getString("title"))
        assertEquals("b", fields.getJSONArray("conversation_ids").getString(0))
        for (ids in listOf(listOf("a"), listOf("a", "a"), listOf("a", "you"), listOf("a", "c"), listOf("b", "d"))) {
            assertThrows(IllegalArgumentException::class.java) { groupCreation("Team", ids, inbox, token) }
        }
    }

    @Test fun messagesAreTextOnlyAndCountTheEntireWireBody() {
        val text = "💫".repeat(1024)
        val draft = Draft(text)
        val fields = groupMessage(gid, draft)
        assertEquals(gid, fields.getString("group_id"))
        assertEquals(draft.token, fields.getString("client_token"))
        assertEquals(text, fields.getString("text"))
        assertFalse(fields.has("conversation_id"))
        for (bad in listOf(draft.replyingTo("quote"), Draft(" "), Draft("a\u0000b"), Draft("test", listOf(java.io.File("test"))))) {
            assertThrows(IllegalArgumentException::class.java) { groupMessage(gid, bad) }
        }
    }

    @Test fun noGroupActionsOrPreviewBeforeAcceptance() {
        val group = JSONObject().put("group_id", gid).put("title", "Team").put("state", "invited")
            .put("preview", "Not visible").put("can_send", true)
        val groups = JSONObject().put("groups", JSONArray().put(group))
        assertFalse(canSendGroup(group))
        val merged = requireNotNull(inboxWithGroups(inbox, groups))
        val first = merged.entries("rows").first()
        assertTrue(first.optBoolean("unread"))
        assertEquals("Group invitation", first.string("subtitle"))
        assertEquals(groupKey(gid), first.string("conversation_id"))
        assertEquals(6, inbox.entries("rows").size)
        assertFalse(callablePeer(first))
        assertTrue(ChatIndex().archive(groupKey(gid)).rows(merged, null, true).single() === first)
        assertTrue(canSendGroup(group.put("state", "active")))
        assertFalse(canSendGroup(group.put("can_send", false)))
    }

    @Test fun groupHistoryUsesSenderScopedIdsAndReceiptState() {
        val fromAlice = JSONObject().put("message_id", "01").put("sender", "Alice")
            .put("sender_conversation_id", "a").put("text", "Hey").put("state", "received")
        val mine = JSONObject().put("message_id", "01").put("sender", "You").put("outgoing", true)
            .put("sender_conversation_id", "you").put("text", "Hello").put("state", "queued")
        val data = JSONObject().put("messages", JSONArray().put(fromAlice).put(mine))
        assertTrue(groupBubbles(data.put("state", "waiting")).isEmpty())
        val bubbles = groupBubbles(data.put("state", "active"))
        assertEquals(2, bubbles.size)
        assertEquals("out", bubbles[0].string("direction"))
        assertEquals("Queued", bubbles[0].getJSONObject("status").getString("label"))
        assertEquals("Alice", bubbles[1].string("sender"))
        assertNotEquals(bubbles[0].string("item_id"), bubbles[1].string("item_id"))
    }

    @Test fun ownerDefaultHasNoDirectGroupCapAndDirectModeRetainsOriginalWireFormat() {
        val ids = List(1500) { "p$it" }
        val contacts = JSONObject().put("rows", JSONArray(ids.map(::friend)))
        val owner = groupCreation("Our neighborhood", ids, contacts, token)
        assertEquals("owner", owner.getString("distribution"))
        assertEquals(ids.size, owner.getJSONArray("conversation_ids").length())
        assertFalse(groupCreation("Old friends", ids.take(7), contacts, token, true).has("distribution"))
        assertThrows(IllegalArgumentException::class.java) {
            groupCreation("Old friends", ids.take(8), contacts, token, true)
        }
        assertThrows(IllegalArgumentException::class.java) {
            groupCreation("Team", ids + "stale", contacts, token)
        }
    }

    @Test fun guestDoesNotSeeFullRosterOrFakeJoinCount() {
        val guest = JSONObject().put("distribution", "owner").put("member_count", 1120)
            .put("creator_name", "Alex Chen").put("state", "waiting")
            .put("members", JSONArray().put(JSONObject().put("self", true))
                .put(JSONObject().put("creator", true)).put(JSONObject().put("name", "Another person")))
        assertEquals(2, firstGroupMembers(guest).size)
        assertEquals("1120 people · Waiting for creator confirmation", groupSummary(guest))
        assertTrue(groupExplanation(guest).contains("Alex Chen"))
        assertTrue(groupExplanation(guest).contains("No past messages are shared"))
        val owner = guest.put("is_creator", true).put("joined_count", 900).put("state", "active")
        assertEquals("900 of 1120 joined", groupSummary(owner))
        assertEquals(3, firstGroupMembers(owner).size)
        assertEquals("Waiting for the first friend to join", groupState(owner.put("state", "waiting")))
        assertTrue(groupSummary(owner.put("state", "unavailable")).contains("unavailable"))
    }

    @Test fun memberPaginationRequiresTheRequestedOffsetAndBoundedProgress() {
        val page = JSONObject().put("member_offset", 500).put("members", JSONArray()).put("has_more_members", true)
        assertThrows(IllegalArgumentException::class.java) { groupPageOffset(page, 500) }
        page.getJSONArray("members").put(JSONObject())
        assertThrows(IllegalArgumentException::class.java) { groupPageOffset(page, 0) }
        assertEquals(501, groupPageOffset(page, 500))
        repeat(500) { page.getJSONArray("members").put(JSONObject()) }
        assertThrows(IllegalArgumentException::class.java) { groupPageOffset(page, 500) }
    }

    @Test fun guestAcknowledgementAndAuthorIdentityStayDistinct() {
        val guest = JSONObject().put("state", "active").put("distribution", "owner")
        val other = JSONObject().put("message_id", "1").put("sender", "Lan Xu · abcd1234")
            .put("sender_conversation_id", "member-abcd1234").put("text", "Hello")
        val mine = JSONObject().put("message_id", "2").put("sender_conversation_id", "you")
            .put("outgoing", true).put("text", "Hi").put("state", "accepted_by_owner")
        val rows = groupBubbles(guest.put("messages", JSONArray().put(other).put(mine)))
        assertEquals("Accepted by creator", rows.first().getJSONObject("status").getString("label"))
        assertEquals("Lan Xu · abcd1234", rows.last().getString("sender"))
        assertEquals("member-abcd1234/1", rows.last().getString("item_id"))
        assertFalse(rows.last().has("conversation_id"))
    }
}
