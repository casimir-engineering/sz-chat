package org.telegram.friends

import org.junit.Assert.assertEquals
import org.junit.Test

class CallAudioCountsTest {
    @Test fun countsOnlyCompleteFramesWrittenToTheTrack() {
        val counts = CallAudioCounts()
        val remote = ByteArray(FRAME_BYTES)
        counts.playbackFrame(remote, FRAME_BYTES)
        remote[remote.lastIndex] = -1
        counts.playbackFrame(remote, FRAME_BYTES)
        counts.playbackFrame(remote, FRAME_BYTES - 2)
        counts.playbackFrame(ByteArray(0), 0)
        assertEquals("audio captured=0 played=2 nonSilent=1 submitted=0 received=0 captureDiscarded=0 playbackDiscarded=0 underruns=0",
            counts.summary())
    }

    @Test fun captureAloneIsNoEvidenceOfRemoteAudioAndRedialResetsCounters() {
        val counts = CallAudioCounts()
        repeat(3) { counts.capturedFrame() }
        assertEquals("audio captured=3 played=0 nonSilent=0 submitted=0 received=0 captureDiscarded=0 playbackDiscarded=0 underruns=0",
            counts.summary())
        assertEquals("audio captured=0 played=0 nonSilent=0 submitted=0 received=0 captureDiscarded=0 playbackDiscarded=0 underruns=0",
            CallAudioCounts().summary())
    }

    @Test fun reportsLocalQueueLossSeparatelyFromHelperTrafficAndTrackUnderruns() {
        val counts = CallAudioCounts()
        repeat(3) { counts.receivedFrame() }
        counts.capturedFrame()
        counts.captureDiscarded()
        counts.submittedFrame()
        counts.playbackDiscarded()
        counts.trackUnderruns(4)
        assertEquals("audio captured=1 played=0 nonSilent=0 submitted=1 received=3 captureDiscarded=1 playbackDiscarded=1 underruns=4",
            counts.summary())
    }
}
