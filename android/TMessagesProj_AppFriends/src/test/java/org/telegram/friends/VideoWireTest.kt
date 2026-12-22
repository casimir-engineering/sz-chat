package org.telegram.friends

import java.util.Base64
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class VideoWireTest {
    @Test fun automaticViewingKeepsLocalCaptureOffAndRespectsVisibilityAndHide() {
        val empty = VideoSources()
        for (kind in listOf(Source.Camera, Source.Screen)) {
            val offer = RemoteOffer(kind)
            assertTrue(offer.autoView(empty, false, true, false, Source.Off))
            assertTrue(offer.autoView(empty, false, true, false, Source.Camera))
            assertFalse(offer.autoView(empty, false, true, false, Source.Screen))
            assertFalse(offer.autoView(empty, false, false, false, Source.Off))
            assertFalse(offer.autoView(empty, false, true, true, Source.Off))
            assertFalse(offer.autoView(empty, true, true, false, Source.Off))
            assertFalse(offer.update(Source.Off).autoView(empty, false, true, false, Source.Off))
            assertFalse(offer.allow(offer, Source.Off).autoView(empty, false, true, false, Source.Off))
        }
    }

    @Test fun automaticGroupDisplayRespectsPinsAndRequiresTheSoleScreen() {
        val camera = Publisher("one", "Alex", Source.Camera)
        val screen = Publisher("two", "Kai", Source.Screen)
        val directory = VideoSources(listOf(camera, screen), selected = screen)
        val offer = RemoteOffer(Source.Screen, publisher = screen.id)
        fun visible(sources: VideoSources) = offer.autoView(sources, true, true, false, Source.Off)
        assertTrue(visible(directory))
        assertFalse(visible(directory.copy(selected = null)))
        assertFalse(visible(directory.copy(selected = camera)))
        assertFalse(visible(directory.copy(focus = camera.id)))
        assertFalse(visible(directory.copy(available = listOf(camera.copy(kind = Source.Screen), screen))))
        assertFalse(offer.update(Source.Screen, "other").autoView(directory, true, true, false, Source.Off))
        val cameraOffer = RemoteOffer(Source.Camera, publisher = camera.id)
        val selected = directory.copy(selected = camera)
        assertTrue(cameraOffer.autoView(selected, true, true, false, Source.Off))
        assertFalse(cameraOffer.autoView(selected.copy(available = listOf(camera, screen.copy(kind = Source.Camera))),
            true, true, false, Source.Off))
    }

    private val sps = "6742c016d900a03db0110000030001000003001e0f162e48"
        .chunked(2).map { it.toInt(16).toByte() }.toByteArray()
    private val pps = byteArrayOf(0x68, 0x22)
    private val idr = byteArrayOf(0x65, 5, 7, 99)
    private val delta = byteArrayOf(0x41, 5, 6, 7)

    @Test fun audioAndEarlierOffersDoNotAuthorizeVideo() {
        val none = RemoteOffer()
        assertFalse(none.allow(none, Source.Off).viewing)
        val offer = none.update(Source.Camera)
        assertFalse(offer.viewing)
        assertFalse(offer.allow(offer, Source.Screen).viewing)
        val viewed = offer.allow(offer, Source.Off)
        assertTrue(viewed.viewing)
        assertSame(viewed, viewed.update(Source.Camera))
        val screen = viewed.update(Source.Screen)
        assertFalse(screen.viewing)
        assertFalse(screen.allow(offer, Source.Off).viewing)
        assertTrue(screen.allow(screen, Source.Camera).viewing)
        val resumed = viewed.update(Source.Off).update(Source.Camera)
        assertFalse(resumed.viewing)
        assertFalse(resumed.allow(offer, Source.Camera).viewing)
        assertFalse(viewed.hide().viewing)
    }

    @Test fun displayRotationCompensatesSensorOrientation() {
        assertEquals(90, rotation(90, 0, false))
        assertEquals(270, rotation(90, 180, false))
        assertEquals(0, rotation(270, 90, true))
        assertEquals(180, rotation(270, 270, true))
        assertFalse(validRotation(360))
        assertFalse(validRotation(135))
    }

    @Test fun baselineSpsBoundsAndDimensions() {
        assertEquals(640 to 480, baselineSize(sps))
        assertNull(baselineSize(sps.copyOf(6)))
        assertNull(baselineSize(sps.clone().apply { this[1] = 100 }))
        assertNull(baselineSize(ByteArray(128) { 0 }))
    }

    @Test fun tinyBluetoothAvcAndHevcUseSoftwareWhenHardwareHasA96PixelMinimum() {
        // Generated solid-color AVC Baseline and HEVC Main IDRs with their parameter sets.
        val avc = "AAAAAWdCwArcIL+XARAAAAMAEAAAAwBA8SJ4AAAAAWjODyyAAAAAAWWIhAS8RigADMTHAAF9aOAAIkMnJycnJycnXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXgA=="
        val hevc = "AAAAAUABDAH//wFgAAADAJAAAAMAAAMAHpKAkAAAAAFCAQEBYAAAAwCQAAADAAADAB6gFCBh8mWSpJMrwFoCAAADAAIAAAMABBAAAAABRAHBcrRiQAAAAAEoAa90WkDrAoJ//e7Wg9XUT+JPUVGEe5JcppCnNAgiQA=="
        for ((codec, encoded, shape) in listOf(
            Triple(Coding.AVC, avc, 128 to 72), Triple(Coding.HEVC, hevc, 160 to 90)
        )) {
            val (width, height) = shape
            val fields = JSONObject().put("video", encoded).put("video_key", true)
                .put("video_codec", codec.tag).put("video_width", width).put("video_height", height)
            val frame = requireNotNull(ReceivedFrame.from(fields, codec)).checked()
            assertTrue(frame.key)
            assertEquals(shape, frame.size)
            assertEquals("software", selectVideoDecoder(width, height, "hardware", listOf("software")) {
                it == "software" || height >= 96
            })
        }
        assertEquals("hardware", selectVideoDecoder(128, 96, "hardware", listOf("software")) { true })
        assertNull(selectVideoDecoder(640, 360, "hardware", listOf("software")) { it == "software" })
    }

    @Test fun asymmetricReceiveDoesNotDependOnOurSendBitrate() {
        assertTrue(preferSmallDecoder("c2.qti.hevc.decoder", 240, 426))
        assertTrue(preferSmallDecoder("OMX.qcom.avc.decoder", 192, 144))
        assertFalse(preferSmallDecoder("c2.qti.avc.decoder", 1280, 720))
        assertFalse(preferSmallDecoder("c2.other.avc.decoder", 320, 240))
    }

    @Test fun slowBluetoothUsesSoftwareAt426By240ButKeepsNormalHardwarePreference() {
        val software = listOf("unsupported", "software")
        fun supported(device: String) = device != "unsupported"
        assertEquals("hardware", selectVideoDecoder(426, 240, "hardware", software, supports = ::supported))
        assertEquals("software", selectVideoDecoder(426, 240, "hardware", software,
            preferSoftware = true, supports = ::supported))
        assertEquals("software", selectVideoDecoder(240, 426, "hardware", software,
            preferSoftware = true, supports = ::supported))
        assertEquals("hardware", selectVideoDecoder(640, 360, "hardware", software,
            preferSoftware = true, supports = ::supported))
        assertEquals("hardware", selectVideoDecoder(426, 240, "hardware", listOf("unsupported"),
            preferSoftware = true, supports = ::supported))
    }

    @Test fun decoderStartupRenewsOnceAtConfigureAndWaitsDuringMissingInput() {
        val startup = DecoderStartup()
        assertFalse(startup.stalled(3000))
        startup.received(2750)
        assertFalse(startup.stalled(3000))
        startup.received(2913)
        assertTrue(startup.stalled(3000))
        assertTrue(startup.configured())
        assertFalse(startup.configured())
        startup.queued(2913)
        assertFalse(startup.stalled(5913))
        startup.queued(5300)
        assertFalse(startup.stalled(5913))
        startup.queued(5650)
        assertTrue(startup.stalled(5913))
        assertFalse(startup.stalled(7513))
    }

    @Test fun parseThreeFourByteAndLengthPrefixes() {
        val three = byteArrayOf(0, 0, 1) + idr
        assertArrayEquals(idr, nalUnits(three).single())
        val length = byteArrayOf(0, 0, 0, 4) + idr
        assertArrayEquals(idr, nalUnits(length, true).single())
        assertTrue(nalUnits(length).isEmpty())
        assertTrue(nalUnits(length.dropLast(1).toByteArray(), true).isEmpty())
        assertTrue(nalUnits(ByteArray(VIDEO_LIMIT + 1)).isEmpty())
    }

    @Test fun eachKeyframeIncludesParameterSets() {
        val encoder = ParameterSets()
        assertNull(encoder.collect(listOf(idr).annexB()))
        assertNull(encoder.collect(listOf(sps, pps).annexB()))
        repeat(3) {
            assertArrayEquals(listOf(sps, pps, idr).annexB(), encoder.collect(listOf(idr).annexB()))
            assertArrayEquals(listOf(delta).annexB(), encoder.collect(listOf(delta).annexB()))
        }
    }

    @Test fun frameFieldsLeaveAudioUntouched() {
        val frame = listOf(sps, pps, idr).annexB()
        val fields = JSONObject().put("audio", "voice")
        CompressedFrame(Base64.getEncoder().encodeToString(frame), Source.Screen, 270, true, Coding.AVC, 640, 480).put(fields)
        assertEquals("voice", fields.getString("audio"))
        assertEquals("screen", fields.getString("video_kind"))
        assertEquals(270, fields.getInt("video_rotation"))
        assertArrayEquals(frame, compressedBytes(fields.getString("video")))
        assertNull(compressedBytes(Base64.getEncoder().encodeToString(ByteArray(VIDEO_LIMIT + 1))))
        assertNull(compressedBytes("!!!!"))
        assertEquals(Source.Off, videoSource("unknown"))
    }

    @Test fun frameRateFallsUnderPressure() {
        assertTrue(frameRate(Source.Screen, 96) < frameRate(Source.Screen, 480))
        assertTrue(frameRate(Source.Camera, 96) < frameRate(Source.Camera, 480))
        assertEquals(0, frameRate(Source.Off, 480))
    }

    @Test fun autoDialMayHaveNoRouteWhileConnecting() {
        val data = JSONObject().put("state", "outgoing").put("conversation_id", "peer")
            .put("call_id", "test").put("connecting", true)
        val dialing = requireNotNull(readCall(data))
        assertTrue(dialing.connecting)
        val ringing = requireNotNull(readCall(data.put("connecting", false).put("route", "internet")))
        assertEquals(dialing.key, ringing.key)
        assertFalse(ringing.connecting)
    }
}
