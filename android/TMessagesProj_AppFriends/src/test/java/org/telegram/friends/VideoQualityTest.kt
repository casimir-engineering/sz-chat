package org.telegram.friends

import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class VideoQualityTest {
    @Test fun fallingRatesKeepTheActiveCameraAndDebounceResolutionChanges() {
        val changes = CaptureChanges(Source.Camera)
        val started = VideoPlan(480)
        changes.configured(0)
        fun refresh(now: Long, kbps: Int) =
            changes.due(now, started, VideoPlan(kbps), filtered = true, roi = false)
        // Same capture dimensions. The filter already paces outgoing frames.
        assertFalse(refresh(800, 360))
        assertFalse(refresh(1600, 256))
        assertFalse(refresh(2400, 160))
        assertFalse(refresh(5200, 160))
        // Only a sustained transition to 320x240 requires reopening the camera.
        assertFalse(refresh(5300, 96))
        assertFalse(refresh(5600, 160))
        assertFalse(refresh(6400, 96))
        assertFalse(refresh(7300, 96))
        assertTrue(refresh(7400, 96))
    }

    @Test fun transientCarrierSwitchAndRateBounceDoNotReopenEncoders() {
        val changes = CaptureChanges(Source.Screen)
        val started = VideoPlan(720)
        changes.configured(100)
        fun refresh(now: Long, next: VideoPlan) =
            changes.due(now, started, next, filtered = false, roi = false)
        val stream = VideoPlan(480, stream = true)
        assertFalse(refresh(150, stream))
        assertFalse(refresh(1200, stream))
        assertFalse(refresh(1600, started))
        assertFalse(refresh(2600, stream))
        assertFalse(refresh(3350, started))
        assertFalse(refresh(3500, VideoPlan(3200)))
        assertFalse(refresh(5400, VideoPlan(3200)))
        assertTrue(refresh(5500, VideoPlan(3200)))
    }

    @Test fun qualityTiersProtectResolutionAndUseNeutralTopEnd() {
        val rates = listOf(32, 48, 96, 160, 256, 360, 480, 720, 1000, 1600, 2400, 3200)
        for (rate in rates) {
            val tier = videoTier(rate)
            assertEquals(rate, tier.rate)
            if (rate in 720..1600) {
                assertEquals(24, tier.cameraFps)
                assertEquals(15, tier.screenFps)
                assertEquals(1280 * 720, tier.cameraPixels)
                assertEquals(1920 * 1080, tier.screenPixels)
            }
            if (rate >= 1000) {
                assertEquals(0f, tier.smoothing)
                assertEquals(0, tier.faceBias)
                if (rate >= 1600) assertEquals(0f, tier.chromaLoss)
            }
            if (rate >= 160) assertTrue(tier.cameraPixels >= 960 * 540 && tier.screenPixels >= 1280 * 720)
        }
        assertTrue(videoTier(160).chromaLoss > .7f)
        for ((a, b) in rates.map(::videoTier).zipWithNext()) {
            assertTrue(a.cameraFps <= b.cameraFps && a.screenFps <= b.screenFps)
            assertTrue(a.chromaLoss >= b.chromaLoss && a.smoothing >= b.smoothing)
        }
        val ramp = FilterStrength()
        ramp.sample(0, videoTier(1600))
        ramp.sample(60, videoTier(160))
        assertTrue(ramp.chroma in .1f..0.2f)
        ramp.sample(400, videoTier(160))
        assertEquals(videoTier(160).chromaLoss, ramp.chroma, .001f)
        ramp.sample(420, videoTier(1600))
        assertEquals(0f, ramp.chroma)
        assertEquals(0f, ramp.smoothing)
    }

    @Test fun neutralColorAtTheSameResolutionDoesNotReopenTheCamera() {
        val changes = CaptureChanges(Source.Camera)
        changes.configured(0)
        for (at in listOf(5000L, 8000L)) {
            assertFalse(changes.due(at, VideoPlan(720), VideoPlan(1600), filtered = true, roi = false))
        }
    }

    @Test fun streamLimitsFollowTheActiveCarrier() {
        fun plan(link: String, rate: Int) = VideoPlan.read(JSONObject().put("transport", link).put("video_kbps", rate))
        assertTrue(plan("bluetooth", 96).stream)
        assertEquals(12, plan("bluetooth", 1600).kbps) // Older helper has no picture limit.
        assertEquals(720, plan("ice", 720).kbps)
        assertTrue(plan("ice", 480).stream)
        assertFalse(plan("ice", 720).stream)
        assertTrue(plan("mixed", 480).stream)
        assertFalse(plan("mixed", 720).stream)
        assertFalse(plan("udp", 480).stream)
    }

    @Test fun narrowIpKeepsItsCarrierAndLimitsBurstSize() {
        for (link in listOf("udp", "tcp", "ice")) {
            val fields = JSONObject().put("transport", link).put("video_kbps", 48)
            val low = VideoPlan.read(fields)
            assertTrue(low.constrained && !low.bluetooth)
            assertEquals(link != "udp", low.stream)
            assertEquals(3300, low.pictureLimit)
            assertEquals(3, low.fps(Source.Camera))
            val probe = VideoPlan.read(fields.put("video_probing", true).put("video_paused", true))
            assertTrue(probe.constrained && !probe.paused && !probe.bluetooth)
            assertEquals(2200, probe.pictureLimit)
            assertEquals(2, probe.fps(Source.Camera))
            assertFalse(CaptureChanges(Source.Camera).due(6000, probe, VideoPlan(32, stream = low.stream), true, false))
        }
    }

    @Test fun fallingPictureCapsInvalidateQueuedReferencesBeforeTheNextDelta() {
        assertTrue(VideoPlan(48).needsKeyAfter(VideoPlan(96)))
        assertTrue(VideoPlan(32).needsKeyAfter(VideoPlan(48)))
        assertFalse(VideoPlan(48).needsKeyAfter(VideoPlan(32)))
        assertFalse(VideoPlan(32).needsKeyAfter(VideoPlan(32, probing = true)))
        assertTrue(VideoPlan(32, probing = true).needsKeyAfter(VideoPlan(32, paused = true)))
    }

    @Test fun briefPromotionsDoNotBounceCameraBetweenNarrowAndHd() {
        val changes = CaptureChanges(Source.Camera)
        changes.configured(0)
        fun due(at: Long, rate: Int) =
            changes.due(at, VideoPlan(48), VideoPlan(rate), filtered = true, roi = false)
        assertFalse(due(4000, 96))
        assertFalse(due(5000, 48))
        assertFalse(due(6100, 96))
        assertFalse(due(8100, 720))
        assertTrue(due(10100, 1000))
    }

    @Test fun bluetoothPreservesLowRatesAndLimitsIndependentlyOfTheIpTiers() {
        val fields = JSONObject().put("transport", "bluetooth")
        val limits = listOf(2240, 3360, 5040, 7840, 11200, 15680)
        for ((index, rate) in listOf(12, 24, 48, 96, 160, 256).withIndex()) {
            val plan = VideoPlan.read(fields.put("video_kbps", rate).put("video_frame_bytes", limits[index]))
            assertEquals(rate, plan.kbps)
            assertEquals(limits[index], plan.frameBytes)
            assertTrue(plan.bluetooth && plan.stream)
            if (rate >= 24) assertEquals(320 * 240, plan.tier.cameraPixels)
            if (rate == 24) assertEquals(2, plan.fps(Source.Camera))
        }
        fields.put("video_paused", true)
        assertTrue(VideoPlan.read(fields).paused)
        val probe = VideoPlan.read(fields.put("video_probing", true))
        assertFalse(probe.paused)
        assertEquals(12, probe.kbps)
        assertEquals(2, probe.fps(Source.Camera))
        assertEquals(1, probe.fps(Source.Screen))
        assertEquals(2240, probe.frameBytes)
        assertEquals(128 * 96, probe.tier.cameraPixels)
        assertEquals(2240, VideoPlan.read(JSONObject().put("route", "bluetooth")).frameBytes)
    }

    @Test fun bluetoothCameraLeavesWireHeadroomAndReducesRateBeforeChangingSize() {
        val recovery = VideoFrameBudget()
        assertEquals(16, recovery.cameraKbps(24))
        repeat(2) { assertFalse(recovery.rejected(keepSize = true)) }
        assertEquals(12, recovery.cameraKbps(24))
        assertEquals(0, recovery.reductions)
        repeat(2) { assertFalse(recovery.rejected(keepSize = true)) }
        assertEquals(8, recovery.cameraKbps(24))
        assertEquals(0, recovery.reductions)
        assertFalse(recovery.rejected(keepSize = true))
        assertTrue(recovery.rejected(keepSize = true))
        assertEquals(1, recovery.reductions)
        assertEquals(6, recovery.cameraKbps(24))
        recovery.reset()
        assertEquals(16, recovery.cameraKbps(24))
    }

    @Test fun repeatedOversizedPicturesShrinkTheEncoderWithoutForcingAConnectionPause() {
        val recovery = VideoFrameBudget()
        assertFalse(recovery.rejected())
        recovery.accepted()
        assertFalse(recovery.rejected())
        assertTrue(recovery.rejected())
        for (expected in 2..3) {
            assertFalse(recovery.rejected())
            assertTrue(recovery.rejected())
            assertEquals(expected, recovery.reductions)
        }
        repeat(4) { assertFalse(recovery.rejected()) }
        recovery.reset()
        assertEquals(0, recovery.reductions)
        val key = CompressedFrame("AQIDBAU=", Source.Camera, 90, true, Coding.AVC, 128, 96)
        assertEquals(5, key.byteCount)
        assertEquals(4, key.copy(data = "AQIDBA==").byteCount)
    }

    @Test fun pausePreservesCapabilitiesAndRecoveryRequiresFreshKey() {
        val fields = JSONObject().put("video_kbps", 9000)
        assertEquals(8000, VideoPlan.read(fields).kbps)
        assertEquals(8000, VideoPlan.read(fields.put("transport", "tcp")).kbps)
        assertTrue(VideoPlan.read(fields.put("video_paused", true)).paused)
        val plan = VideoPlan.read(fields.put("video_paused", false).put("video_probing", true))
        assertTrue(!plan.paused && plan.probing && plan.kbps == 32)
        val slot = OutgoingFrames(VideoPlan())
        val key = CompressedFrame("sample", Source.Camera, 90, true, Coding.HEVC, 320, 240)
        slot.put(key)
        val stale = slot.block()
        val current = slot.block()
        slot.resume(stale)
        slot.put(key)
        assertNull(slot.take())
        slot.resume(current)
        assertFalse(slot.put(key.copy(key = false)))
        assertTrue(slot.put(key))
        assertEquals(key, slot.take())
        val outgoing = JSONObject()
        CodecSupport(setOf(Coding.HEVC), emptySet()).advertise(outgoing)
        assertTrue(outgoing.getBoolean("video_ready"))
        assertFalse(outgoing.has("video_kind"))
        key.put(outgoing)
        assertEquals(setOf("video_ready", "video_encoders", "video_decoders", "video_kind", "video",
            "video_rotation", "video_codec", "video_width", "video_height", "video_key"), outgoing.keys().asSequence().toSet())
    }

    @Test fun masksRespectAspectCropAndTransientFaceLoss() {
        val full = FaceBox(0f, 0f, 1f, 1f)
        val face = FaceBox(.3f, .2f, .6f, .65f)
        val projected = requireNotNull(face.project(full, 4f / 3, 16f / 9))
        assertEquals(.1f, projected.top, .001f)
        assertEquals(.7f, projected.bottom, .001f)
        assertNull(FaceBox(.1f, .1f, .2f, .2f).project(FaceBox(.3f, .3f, .8f, .8f), 1f, 1f))
        val tracker = FaceMasks()
        tracker.update(10, listOf(face))
        assertEquals(0f, tracker.sample(10).single().weight)
        assertEquals(1f, tracker.sample(300).single().weight)
        tracker.update(310, emptyList())
        assertEquals(.5f, tracker.sample(660).single().weight, .001f)
        tracker.update(710, listOf(face))
        assertEquals(1f, tracker.sample(1000).single().weight)
        assertTrue(tracker.sample(1800).isEmpty())
    }

    @Test fun reorderedFacesAndCrowdsRemainBounded() {
        val tracker = FaceMasks()
        val boxes = listOf(FaceBox(.1f, .1f, .25f, .25f), FaceBox(.65f, .1f, .85f, .3f))
        tracker.update(0, boxes)
        val first = tracker.sample(300)
        tracker.update(310, boxes.reversed())
        assertEquals(first, tracker.sample(400))
        val offsets = faceOffsets(first, 1000, 1000, 4)
        assertEquals("52,602-348,898=-4;64,64-286,286=-4", offsets)
        assertEquals("0,0-720,1280=0", faceOffsets(first, 1280, 720, 0))
        assertEquals("0,0-720,1280=0", faceOffsets(emptyList(), 1280, 720, 4))
        tracker.update(500, List(30) { boxes[it % 2] })
        assertTrue(tracker.sample(700).size <= 4)
        assertTrue(tracker.sample(2000).isEmpty())
    }
}
