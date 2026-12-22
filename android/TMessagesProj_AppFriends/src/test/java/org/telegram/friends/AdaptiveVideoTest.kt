package org.telegram.friends

import java.util.Base64
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class AdaptiveVideoTest {
    // 320×240 solid-color access units, produced by SVT-AV1 and x265.
    private val av1 = Base64.getDecoder().decode("EgAKCwIAAAUh5/3iV8gCMhwQAIsAgUUIIEAAAAMUiCFRMd1JdB66QGtr2rsg")
    private val hevc = Base64.getDecoder().decode("AAAAAUABDAH//wFgAAADAJAAAAMAAAMAPJKAkAAAAAFCAQEBYAAAAwCQAAADAAADADygCggPFlkqSTK8BaAgAAADACAAAAMB4QAAAAFEAcFytGJAAAABKAGvchcJPOsCAYXn3P/7/2pdbhUVGEe5JbuAOgDOCTilvRWQFuCvE4nIkwM0ZQAAKSCHAAADAAADAAf4")

    @Test fun generatedKeysRoundTripAndRetainConfiguration() {
        for ((coding, bytes) in listOf(Coding.AV1 to av1, Coding.HEVC to hevc)) {
            val assembler = FrameAssembler(coding)
            val frame = requireNotNull(assembler.append(bytes))
            assertEquals(320 to 240, frame.size)
            assertTrue(frame.key)
            val bare = if (coding == Coding.AV1) av1.copyOfRange(15, av1.size)
                else listOf(nalUnits(hevc).last()).annexB()
            assertThrows(IllegalArgumentException::class.java) { accessUnit(coding, bare) }
            val repeated = requireNotNull(assembler.append(bare))
            assertTrue(repeated.key)
            assertEquals(320 to 240, repeated.size)
            val fields = JSONObject()
            CompressedFrame(Base64.getEncoder().encodeToString(frame.bytes), Source.Camera, 90, true,
                coding, 320, 240).put(fields)
            assertTrue(ReceivedFrame.from(fields, coding)!!.checked().key)
            assertNull(ReceivedFrame.from(fields, Coding.AVC))
            fields.put("video_width", 1922)
            assertNull(ReceivedFrame.from(fields, coding))
            fields.put("video_width", 640)
            assertThrows(IllegalArgumentException::class.java) { ReceivedFrame.from(fields, coding)!!.checked() }
        }
    }

    @Test fun invalidStreamsCannotAllocateDecoder() {
        for (bad in listOf(av1.copyOf(17), av1.copyOf().apply { this[2] = 8 },
            av1.copyOf().apply { this[3] = -1 }, av1 + av1, ByteArray(VIDEO_LIMIT + 1))) {
            assertTrue(runCatching { accessUnit(Coding.AV1, bad) }.isFailure)
        }
        val parts = nalUnits(hevc)
        for (bad in listOf(parts.drop(1), parts.dropLast(1), parts.asReversed(), parts + parts)) {
            assertTrue(runCatching { accessUnit(Coding.HEVC, bad.annexB()) }.isFailure)
        }
        assertFalse(validSize(1440, 1440))
        assertTrue(validSize(1080, 1920))
    }

    @Test fun failedCodecDropsOnlyFromOneDirectionAndOldPeerDefaultsToAvc() {
        val all = Coding.entries.toSet()
        val restricted = CodecSupport(all, all).failed(Coding.AV1, true)
        val fields = JSONObject()
        restricted.advertise(fields)
        assertEquals("hevc", fields.getJSONArray("video_encoders").getString(0))
        assertEquals("av1", fields.getJSONArray("video_decoders").getString(0))
        assertEquals(Coding.AVC, restricted.selected(fields, true))
        fields.put("video_send_codec", "av1").put("video_receive_codec", "av1")
        assertNull(restricted.selected(fields, true))
        assertTrue(restricted.stale(fields, Coding.AV1, true))
        assertFalse(restricted.stale(fields, Coding.AV1, false))
        assertEquals(Coding.AV1, restricted.selected(fields, false))
        fields.put("video_send_codec", "hevc")
        assertEquals(Coding.HEVC, restricted.selected(fields, true))
        assertNull(restricted.failed(Coding.AV1, false).selected(fields, false))
        assertNull(restricted.selected(fields.put("video_send_codec", ""), true))
    }

    @Test fun framingMovesGentlyAndReturnsToNeutralAfterFacesDisappear() {
        val tracker = FaceFraming(4f)
        val face = FaceBox(.12f, .18f, .28f, .38f)
        assertNull(tracker.sample(0, emptyList()))
        var last = Framing()
        for (i in 1..30) {
            val crop = tracker.sample(i * 200L, listOf(face)) ?: continue
            assertTrue(crop.x - crop.span / 2 >= 0 && crop.y - crop.span / 2 >= 0)
            assertTrue(kotlin.math.abs(last.span - crop.span) <= .036f)
            last = crop
        }
        assertTrue(last.x < .42f && last.y < .42f && last.span >= .66f)
        assertNull(tracker.sample(6200, emptyList()))
        for (i in 32..70) last = tracker.sample(i * 200L, emptyList()) ?: last
        assertEquals(Framing(), last)
        assertNull(tracker.sample(15000, listOf(face, FaceBox(.7f, .1f, .95f, .4f))))
    }

    @Test fun screenResistsResolutionLoss() {
        assertEquals(screenPixelBudget(480), screenPixelBudget(160))
        assertTrue(frameRate(Source.Screen, 720) > frameRate(Source.Screen, 160))
        assertTrue(frameRate(Source.Screen, 96) < frameRate(Source.Camera, 96))
    }
}
