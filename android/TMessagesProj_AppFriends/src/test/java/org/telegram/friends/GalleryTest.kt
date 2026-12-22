package org.telegram.friends

import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class GalleryTest {
    private val camera = Publisher("a", "Alex", Source.Camera)
    private val desk = Publisher("d", "Dee", Source.Screen)
    private val slides = Publisher("s", "Sam", Source.Screen)
    private val one = VideoSources(listOf(camera, desk))
    private val two = VideoSources(listOf(camera, desk, slides))
    private val automatic = GalleryLayout()
    private val grid = GalleryLayout(grid = true)
    private val pinned = GalleryLayout(pin = camera)
    private fun wire(publisher: Publisher) = JSONObject()
        .put("video_source", publisher.id).put("video_source_name", publisher.name)
        .put("video_kind", publisher.kind.tag).put("video_key", true)
        .put("video_codec", "avc").put("video_rotation", 90)
        .put("video_width", 320).put("video_height", 240).put("video", "AQIDBAUG")

    @Test fun onlyAConsentingGallerySendsSelectionFlags() {
        val legacy = JSONObject().also(one::append)
        assertFalse(legacy.has("video_gallery"))
        assertFalse(legacy.has("video_grid"))
        for (layout in listOf(automatic, grid, pinned)) {
            val request = JSONObject().also(layout::append)
            assertTrue(request.getBoolean("video_gallery"))
            assertEquals(layout.grid, request.optBoolean("video_grid"))
            assertEquals(layout.pin?.id.orEmpty(), request.getString("video_focus"))
        }
    }

    @Test fun soleScreenTakesFocusAndSecondScreenRestoresTheGrid() {
        var layout = automatic
        for (catalog in listOf(one, two, one, VideoSources(listOf(camera)))) {
            layout = layout.updated(catalog)
            val expected = if (catalog == one) listOf(desk) else catalog.available
            assertEquals(expected, layout.visible(catalog, camera.id))
            assertEquals(catalog.available, grid.updated(catalog).visible(catalog, camera.id))
            assertEquals(listOf(camera), pinned.updated(catalog).visible(catalog, desk.id))
        }
        assertNull(grid.featured(one))
        assertEquals(desk, automatic.featured(one))
        assertNull(automatic.featured(two))
    }

    @Test fun aPinIsClearedWhenItsIdentityOrSourceChanges() {
        for (next in listOf(camera.copy(id = "b"), camera.copy(name = "Bob"),
                camera.copy(kind = Source.Screen))) {
            val changed = VideoSources(listOf(next, desk))
            assertEquals(automatic, pinned.updated(changed))
            assertNull(pinned.publisher(wire(camera), changed))
        }
        val left = VideoSources(listOf(desk))
        assertEquals(desk, pinned.updated(left).featured(left))
        assertEquals(grid, grid.updated(left))
        assertNull(pinned.publisher(wire(desk), one))
        assertNull(automatic.publisher(wire(camera), one))
        assertEquals(camera, grid.publisher(wire(camera), one))
    }

    @Test fun largeCallsKeepOnlyTheCurrentPrimaryAndFirstThreeOthers() {
        val publishers = (0..30).map { camera.copy(id = "id$it") }
        val directory = VideoSources(publishers)
        assertEquals(listOf(publishers.last()) + publishers.take(3), grid.visible(directory, "id30"))
        assertEquals(publishers.take(4), grid.visible(directory, "id0"))
        assertEquals(emptyList<Publisher>(), grid.visible(directory, "missing"))
        assertEquals(listOf(publishers[17]), GalleryLayout(pin = publishers[17]).visible(directory, "id0"))
    }

    @Test fun frameMetadataAndCompatibleCodecsAreRequiredPerTile() {
        for (field in listOf("video_source", "video_source_name", "video_kind")) {
            assertNull(grid.publisher(wire(camera).put(field, "wrong"), one))
            assertNull(grid.publisher(wire(camera).apply { remove(field) }, one))
        }
        val codecs = setOf(Coding.AVC, Coding.AV1)
        for (field in listOf("video_codec", "video_width", "video_height", "video_key", "video_rotation", "video"))
            assertNull(galleryPacket(wire(camera).apply { remove(field) }, codecs))
        assertNull(galleryPacket(wire(camera).put("video_rotation", 45), codecs))
        assertNull(galleryPacket(wire(camera).put("video_width", 9000), codecs))
        assertNull(galleryPacket(wire(camera).put("video", "A".repeat(200000)), codecs))
        assertNull(galleryPacket(wire(camera).put("video_codec", "hevc"), codecs))
        assertEquals(Coding.AVC, galleryPacket(wire(camera), codecs)?.coding)
        assertEquals(Coding.AV1, galleryPacket(wire(slides).put("video_codec", "av1"), codecs)?.coding)
    }
}
