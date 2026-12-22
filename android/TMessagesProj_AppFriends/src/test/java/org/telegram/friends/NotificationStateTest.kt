package org.telegram.friends

import org.junit.Assert.*
import org.junit.Test

class NotificationStateTest {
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
