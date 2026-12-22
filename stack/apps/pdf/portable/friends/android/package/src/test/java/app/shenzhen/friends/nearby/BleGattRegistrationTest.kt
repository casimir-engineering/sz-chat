package app.shenzhen.friends.nearby

import app.shenzhen.friends.nearby.BleGattRegistration.Entry
import org.junit.Assert.*
import org.junit.Test

class BleGattRegistrationTest {
    private val attempts = mutableListOf<Any>()
    private val added = mutableListOf<Pair<Int, Entry>>()
    private val closed = mutableListOf<Int>()
    private val timers = mutableListOf<Pair<Long, () -> Unit>>()
    private var rejected: Entry? = null
    private var visible = false
    private val advertised = mutableListOf<Boolean>()
    private val registration = BleGattRegistration<Int>(
        open = { attempts.add(it) },
        add = { server, entry -> added.add(server to entry); entry != rejected },
        close = { closed.add(it) },
        later = { delay, action -> timers.add(delay to action) },
        advertise = { advertised.add(visible) },
    )

    private fun begin(): Any {
        registration.start()
        registration.requestAdvertising()
        return attempts.last().also { registration.opened(it, attempts.size) }
    }

    private fun complete(attempt: Any) {
        registration.added(attempt, Entry.SPACER, true)
        registration.added(attempt, Entry.FRIENDS, true)
    }

    @Test fun onlyAdvertisesLatestValuesAfterBothServicesSucceed() {
        val attempt = begin()
        assertEquals(listOf(1 to Entry.SPACER), added)
        registration.added(attempt, Entry.FRIENDS, true)
        registration.added(attempt, Entry.SPACER, true)
        visible = true
        registration.requestAdvertising()
        assertTrue(advertised.isEmpty())
        assertNull(registration.forRead(attempt))
        complete(attempt)
        complete(attempt)
        assertEquals(listOf(1 to Entry.SPACER, 1 to Entry.FRIENDS), added)
        assertEquals(listOf(true), advertised)
        assertEquals(1, registration.forRead(attempt))
        timers.forEach { it.second() }
        assertTrue(closed.isEmpty())
    }

    @Test fun callbackFailuresCloseAndRetryBothServices() {
        for (failure in Entry.entries) {
            val original = begin()
            if (failure == Entry.FRIENDS) registration.added(original, Entry.SPACER, true)
            registration.added(original, failure, false)
            assertEquals(attempts.size, closed.last())
            assertNull(registration.forRead(original))
            val retry = timers.last()
            assertEquals(1000L, retry.first)
            registration.start()
            val before = attempts.size
            retry.second()
            retry.second()
            assertEquals(before + 1, attempts.size)
            val fresh = attempts.last()
            registration.opened(fresh, attempts.size)
            complete(original)
            assertTrue(advertised.isEmpty())
            complete(fresh)
            assertEquals(listOf(false), advertised)
            advertised.clear()
            registration.stop()
        }
    }

    @Test fun immediateAddServiceRejectionRecoversWithOneNewServer() {
        for (failure in Entry.entries) {
            rejected = failure
            val first = begin()
            registration.added(first, Entry.SPACER, true)
            assertEquals(attempts.size, closed.last())
            assertTrue(advertised.isEmpty())
            rejected = null
            timers.last().second()
            val fresh = attempts.last()
            registration.opened(fresh, attempts.size)
            complete(fresh)
            assertEquals(listOf(false), advertised)
            advertised.clear()
            registration.stop()
        }
    }

    @Test fun missingCallbacksTimeOutAndRetryWithoutRevivingStoppedAdvertising() {
        val old = begin()
        val expired = timers.last()
        registration.added(old, Entry.SPACER, true)
        expired.second()
        assertTrue(closed.isEmpty())
        timers.last().second()
        assertEquals(listOf(1), closed)
        registration.stopAdvertising()
        timers.last().second()
        val fresh = attempts.last()
        registration.opened(fresh, 2)
        complete(old)
        complete(fresh)
        assertTrue(advertised.isEmpty())
        assertNull(registration.forRead(old))
        assertEquals(2, registration.forRead(fresh))
    }

    @Test fun failedBroadcastRetriesOnceAndStopInvalidatesTheRetry() {
        complete(begin())
        registration.advertisingFailed()
        val timer = timers.last()
        registration.advertisingFailed()
        assertSame(timer, timers.last())
        timer.second()
        timer.second()
        assertEquals(2, advertised.size)
        registration.advertisingFailed()
        registration.stopAdvertising()
        timers.last().second()
        assertEquals(2, advertised.size)
    }

    @Test fun shutdownInvalidatesLateOpenAndBackoffIsCapped() {
        registration.start()
        val late = attempts.last()
        registration.stop()
        registration.start()
        registration.opened(late, 99)
        assertEquals(listOf(99), closed)
        assertTrue(added.isEmpty())
        for (delay in listOf(1000L, 2000L, 4000L, 8000L, 16000L, 30000L, 30000L)) {
            registration.opened(attempts.last(), null)
            assertEquals(delay, timers.last().first)
            timers.last().second()
        }
        registration.opened(attempts.last(), null)
        val before = attempts.size
        registration.stop()
        timers.last().second()
        assertEquals(before, attempts.size)
    }
}
