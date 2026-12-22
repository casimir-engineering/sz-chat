package org.telegram.friends

import org.junit.Assert.assertEquals
import org.junit.Test

class CameraPreviewShapeTest {
    @Test
    fun phonePreviewUsesCamera2NaturalOrientationForBothLenses() {
        for (shape in listOf(
            CameraPreviewShape(640, 480, sensorDegrees = 270, front = true),
            CameraPreviewShape(640, 480, sensorDegrees = 90, front = false),
        )) {
            val expectedAngles = if (shape.front) listOf(0, 90, 180, 270) else listOf(0, 270, 180, 90)
            for ((index, display) in listOf(0, 90, 180, 270).withIndex()) {
                val fit = shape.fit(90f, 100f, display)
                assertEquals(expectedAngles[index], fit.degrees)
                if (index % 2 == 0) {
                    assertEquals(.75f, shape.aspectRatio(display), .001f)
                    assertEquals(75f, fit.scaleX * 90f, .001f)
                    assertEquals(100f, fit.scaleY * 100f, .001f)
                } else {
                    assertEquals(4f / 3f, shape.aspectRatio(display), .001f)
                    assertEquals(90f, fit.scaleY * 100f, .001f)
                    assertEquals(67.5f, fit.scaleX * 90f, .001f)
                }
            }
        }
    }

    @Test
    fun naturalLandscapeAndWideCapturePreserveAspect() {
        val shape = CameraPreviewShape(1280, 720, sensorDegrees = 0, front = false)
        assertEquals(16f / 9f, shape.aspectRatio(0), .001f)
        assertEquals(9f / 16f, shape.aspectRatio(90), .001f)
        assertEquals(CameraPreviewFit(1f, 1f, 0), shape.fit(160f, 90f, 0))
        assertEquals(270, shape.fit(90f, 160f, 90).degrees)
    }
}
