package app.shenzhen.friends.nearby

import org.junit.Assert.*
import org.junit.Test

class BleGattReadsTest {
    @Test fun aFailedFirstServiceDoesNotHideASecondApplication() {
        val keys = List(6) { Any() }
        val requests = mutableListOf<Any>()
        val replies = mutableListOf<List<BleGattReads.Values>>()
        val reads = BleGattReads<Any>(
            read = { requests.add(it); it !== keys[0] },
            finished = { replies.add(it) },
        )
        reads.start(sequenceOf(keys[0] to keys[1], keys[2] to keys[3], keys[4] to keys[5]))
        assertEquals(keys.take(2), requests)
        reads.received(keys[0], byteArrayOf(90))
        reads.received(keys[1], byteArrayOf(1))
        reads.received(keys[1], byteArrayOf(91))
        reads.received(keys[2], byteArrayOf(2))
        reads.received(keys[3], byteArrayOf(3))
        reads.received(keys[4], byteArrayOf(4))
        reads.received(keys[5], null)
        reads.finish()
        assertEquals(keys, requests)
        val values = replies.single()
        assertEquals(3, values.size)
        assertNull(values[0].hidden)
        assertArrayEquals(byteArrayOf(1), values[0].publicValue)
        assertArrayEquals(byteArrayOf(2), values[1].hidden)
        assertArrayEquals(byteArrayOf(3), values[1].publicValue)
        assertArrayEquals(byteArrayOf(4), values[2].hidden)
        assertNull(values[2].publicValue)
    }

    @Test fun dialTouchesEveryPresenceOnceWithoutReadingPublicValues() {
        val keys = List(3) { Any() }
        val requests = mutableListOf<Any>()
        var completed = 0
        val reads = BleGattReads<Any>(read = { requests.add(it) }, finished = { completed++ })
        reads.start(keys.asSequence().map { it to null })
        reads.start(keys.asSequence().map { it to null })
        for (key in keys) {
            assertEquals(0, completed)
            assertSame(key, requests.last())
            reads.received(key, null)
        }
        assertEquals(keys, requests)
        assertEquals(1, completed)
    }

    @Test fun aLateCallbackAfterTimeoutCannotAdvanceOrFinishAgain() {
        val keys = List(20) { Any() }
        val requests = mutableListOf<Any>()
        val replies = mutableListOf<List<BleGattReads.Values>>()
        val reads = BleGattReads<Any>(read = { requests.add(it) }, finished = { replies.add(it) })
        reads.start(keys.asSequence().map { it to null })
        reads.received(keys.first(), byteArrayOf(8))
        reads.finish()
        reads.received(keys[1], byteArrayOf(9))
        reads.finish()
        assertEquals(16, replies.single().size)
        assertEquals(keys.take(2), requests)
        assertArrayEquals(byteArrayOf(8), replies.single().first().hidden)
        assertNull(replies.single()[1].hidden)
    }

    @Test fun emptyDiscoveryRetriesOnceWithinTheOriginalDeadline() {
        val budget = BleReadBudget(1_000L)
        assertTrue(budget.retryEmpty(emptyList(), 1_050L))
        assertEquals(9_500L, budget.remaining(1_500L))
        assertFalse(budget.retryEmpty(emptyList(), 1_600L))
        assertEquals(0L, budget.remaining(11_500L))
        assertFalse(BleReadBudget(1_000L).retryEmpty(emptyList(), 8_001L))
        assertTrue(BleReadBudget(1_000L).retryEmpty(listOf(BleGattReads.Values(hidden = byteArrayOf())), 2_000L))
    }

    @Test fun anyNonEmptyPresenceKeepsTheFirstConnectionResult() {
        val values = listOf(BleGattReads.Values(), BleGattReads.Values(hidden = byteArrayOf(1)))
        assertFalse(BleReadBudget(0L).retryEmpty(values, 500L))
    }

    @Test fun serviceChangeDiscardsOldHandlesAndIgnoresLateCallbacks() {
        val hidden = Any()
        val publicValue = Any()
        val replies = mutableListOf<List<BleGattReads.Values>>()
        val reads = BleGattReads<Any>(read = { true }, finished = { replies.add(it) })
        reads.start(sequenceOf(hidden to publicValue))
        reads.received(hidden, byteArrayOf(7))
        reads.invalidated()
        reads.received(publicValue, byteArrayOf(9))
        reads.finish()
        assertTrue(replies.single().isEmpty())
        assertTrue(BleReadBudget(0L).retryEmpty(replies.single(), 1_500L))
    }
}
