package org.telegram.friends

import java.io.File
import java.nio.file.Files
import org.junit.Assert.*
import org.junit.Test

class ComposerTest {
    @Test fun aRepeatedTapIsIgnoredButIdenticalNewMessagesHaveDifferentTokens() {
        val first = Draft("hello")
        val cleared = first.submit()
        assertTrue(cleared.empty)
        assertSame(cleared, cleared.submit())
        assertSame(first, cleared.pending.single())
        val second = cleared.withBody("hello")
        val waiting = second.submit().withBody("next unsent text")
        assertEquals(listOf(first.token, second.token), waiting.pending.map { it.token })
        assertNotEquals(first.token, second.token)
        assertTrue(waiting.pending.all { it.pending.isEmpty() })
        assertSame(waiting, waiting.accepted(waiting.pending.last()))
        val one = waiting.accepted(first)
        assertSame(one, one.accepted(first))
        val done = one.accepted(one.pending.single())
        assertEquals("next unsent text", done.body)
        assertEquals(waiting.token, done.token)
        assertTrue(done.pending.isEmpty())
    }

    @Test fun aFailureRestoresTheOriginalOrLeavesTheNextDraftUntouched() {
        val first = Draft("hello").replyingTo("quoted message")
        val submitted = first.submit()
        assertSame(first, submitted.recover())
        val newer = submitted.withBody("newer").replyingTo("new quote").withFiles(listOf(File("new.pdf")))
        assertSame(newer, newer.recover())
        assertEquals(first.token, newer.pending.first().token)
        val complete = newer.accepted(first)
        assertEquals("newer", complete.body)
        assertEquals("new quote", complete.reply?.quote)
        assertEquals("new.pdf", complete.files.single().name)
        assertEquals(newer.token, complete.token)
    }

    @Test fun encryptedIndexPayloadPreservesOrderTokensAndAttachmentsAcrossNavigation() {
        val staging = Files.createTempDirectory("queue").toFile()
        try {
            val attachment = File(staging, "file.mp3").apply { writeText("synthetic") }
            val first = Draft("caption", listOf(attachment))
            val next = first.submit().withBody("next").replyingTo("previous").submit()
            val active = next.withBody("unfinished")
            fun roundTrip(draft: Draft) = ChatIndex.decode(ChatIndex().edit("x", draft).encode(), staging).drafts.getValue("x")
            val restored = roundTrip(active)
            assertEquals(active.token, restored.token)
            assertEquals("unfinished", restored.body)
            assertEquals(next.pending.map { it.token }, restored.pending.map { it.token })
            assertEquals(attachment.canonicalFile, restored.pending.first().files.single())
            assertEquals("previous", restored.pending.last().reply?.quote)
            assertFalse(restored.pending.first().fields("x").has("pending"))
            val single = roundTrip(first.submit())
            assertEquals(first.token, single.token)
            assertEquals(first.text, single.text)
            assertTrue(single.pending.isEmpty())
        } finally { staging.deleteRecursively() }
    }

    @Test fun tailFollowsDelayedInsertionsAndPreservesOlderReadingPosition() {
        val cursor = ChatCursor()
        assertEquals("", cursor.move("one", 0, "", false))
        assertNull(cursor.move("one", 0, "", false))
        assertNull(cursor.move("two", 0, "", true))
        assertEquals("", cursor.move("two", 1, "", true))
        assertEquals("", cursor.move("three", 1, "", false))
        assertEquals("", cursor.move("four", 1, "", false))
        assertTrue(readingEarlier(1, 0, 80))
        assertFalse(readingEarlier(0, 70, 80))
        assertTrue(readingEarlier(0, 81, 80))
    }

    @Test fun openSearchResultOnceAndLetSendsReturnToNewest() {
        val cursor = ChatCursor()
        assertEquals("hit", cursor.move("one", 0, "hit", false))
        assertNull(cursor.move("two", 0, "hit", true))
        assertEquals("", cursor.move("two", 1, "hit", true))
        assertEquals("", cursor.move("three", 1, "hit", false))
        assertNull(cursor.move("three", 1, "hit", false))
    }
}
