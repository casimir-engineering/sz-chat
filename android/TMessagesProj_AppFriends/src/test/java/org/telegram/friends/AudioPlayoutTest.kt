package org.telegram.friends

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class AudioPlayoutTest {
    @Test fun followsUnderrunsAndRecoversOnCleanAudio() {
        val timing = AudioPlayout()
        assertFalse(timing.observe(0, 1))
        assertEquals(2, timing.prefill)
        assertTrue(timing.observe(62, 2))
        assertTrue(timing.observe(125, 3))
        assertTrue(timing.observe(188, 4))
        assertFalse(timing.observe(250, 5))
        assertEquals(5, timing.prefill)
        for (at in 270L..12300L step 20) timing.observe(at, 5)
        assertEquals(2, timing.prefill)
    }

    @Test fun silenceOrAnIsolatedPacketDoesNotSlowTheNextTalkSpurt() {
        val timing = AudioPlayout()
        timing.observe(0, 0)
        assertFalse(timing.observe(2000, 4))
        assertEquals(2, timing.prefill)
    }

    @Test fun overdueAudioAccountsForBothQueues() {
        val timing = AudioPlayout()
        val eightyMillisecondTrackQueue = SAMPLE_HZ * 80L / 1000
        assertFalse(timing.tooLate(60, eightyMillisecondTrackQueue))
        assertTrue(timing.tooLate(61, eightyMillisecondTrackQueue))
        assertTrue(timing.tooLate(150, 0))
    }
}
