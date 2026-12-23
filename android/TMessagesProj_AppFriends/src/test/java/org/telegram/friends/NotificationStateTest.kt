package org.telegram.friends

import org.junit.Assert.*
import org.junit.Test

class NotificationStateTest {
    @Test fun notificationReadIsBoundToItsDisplayedGroupRowEvenAcrossHelperVersions() {
        val thread = "group:" + "ac".repeat(16)
        assertEquals("h17", groupNoticeHistory(thread, "opaque", "h17"))
        assertEquals("h21", groupNoticeHistory(thread, "$thread:21:mid", null))
        assertEquals("h22", groupNoticeHistory(thread, "$thread:22:mid:with:colon", null))
        assertNull(groupNoticeHistory(thread, "other:21:mid", null))
        assertNull(groupNoticeHistory("peer", "peer:21:mid", "h17"))
        for (handle in listOf("", "17", "h-1", "h0", "h001", "h4wire", "h9223372036854775808"))
            assertNull(groupNoticeHistory(thread, "$thread:21:mid", handle))
        for (bad in listOf(":21", ":21:", ":0:mid", ":abc:mid"))
            assertNull(groupNoticeHistory(thread, thread + bad, null))
    }

    @Test fun aReplayStaysSuppressedAfterTheFirstBatchOrFocusChange() {
        val recent = NoticeReplayWindow(capacity = 2)
        assertTrue(recent.remember("thread-one", "message"))
        assertFalse(recent.remember("thread-one", "message"))
        assertTrue(recent.remember("thread-two", "message"))
        assertTrue(recent.remember("thread-one", "new-message"))
        assertTrue(recent.remember("thread-one", "message"))
        recent.clear()
        assertTrue(recent.remember("thread-one", "message"))
    }

    @Test fun losingAnOldWindowCannotClearFocusForAReplacementWindow() {
        val focused = NoticeFocus()
        val first = focused.enter("chat")
        val replacement = focused.enter("chat")
        assertFalse(focused.leave(first))
        assertEquals("chat", focused.thread)
        val other = focused.enter("other")
        assertFalse(focused.leave(replacement))
        assertEquals("other", focused.thread)
        assertTrue(focused.leave(other))
        assertNull(focused.thread)
    }

    @Test fun aReplyCannotReadNewHistoryOrDismissAReplacementCard() {
        for (group in listOf(false, true)) {
            for (pending in listOf(false, true)) {
                assertEquals(NoticeCompletion.DismissCard, noticeCompletion(true, group, true, pending))
                assertEquals(NoticeCompletion.Keep, noticeCompletion(true, group, false, pending))
            }
        }
        assertEquals(NoticeCompletion.ReadConversation, noticeCompletion(false, false, true, false))
        assertEquals(NoticeCompletion.ReadGroup, noticeCompletion(false, true, true, false))
        assertEquals(NoticeCompletion.Keep, noticeCompletion(false, false, true, true))
    }

    @Test fun notificationManagerLagCannotReauthorizeSupersededOrConsumedActions() {
        val revisions = NoticeRevisions()
        assertTrue(revisions.accepts("thread", "old"))
        revisions.posted("thread", "old")
        assertTrue(revisions.accepts("thread", "old"))
        revisions.posted("thread", "new")
        assertFalse(revisions.accepts("thread", "old"))
        assertTrue(revisions.accepts("thread", "new"))
        revisions.retired("thread")
        assertFalse(revisions.accepts("thread", "new"))
    }

    @Test fun onlyAnUnansweredInvitationIsMissedWhenItEndsOrIsReplaced() {
        val incoming = DirectCall(CallKey("old-call", "friend"), "Friend", Phase.Incoming, "lan")
        val next = incoming.copy(key = CallKey("new-call", "friend"))
        assertEquals(incoming, missedInvitation(incoming, null, answering = false))
        assertEquals(incoming, missedInvitation(incoming, next, answering = false))
        assertNull(missedInvitation(incoming, incoming, answering = false))
        assertNull(missedInvitation(incoming, incoming.copy(phase = Phase.Active), answering = false))
        assertNull(missedInvitation(incoming, next, answering = true))
        assertNull(missedInvitation(incoming.copy(phase = Phase.Active), null, answering = false))
        assertNull(missedInvitation(null, next, answering = false))
    }
}
