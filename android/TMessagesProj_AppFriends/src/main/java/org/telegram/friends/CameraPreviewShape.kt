package org.telegram.friends

internal data class CameraPreviewShape(
    val bufferWidth: Int,
    val bufferHeight: Int,
    val sensorDegrees: Int,
    val front: Boolean,
) {
    private val sensorSwapsAxes get() = sensorDegrees % 180 != 0
    private val naturalWidth get() = if (sensorSwapsAxes) bufferHeight else bufferWidth
    private val naturalHeight get() = if (sensorSwapsAxes) bufferWidth else bufferHeight

    fun aspectRatio(displayDegrees: Int): Float =
        if (displayDegrees % 180 == 0) naturalWidth.toFloat() / naturalHeight
        else naturalHeight.toFloat() / naturalWidth

    fun fit(viewWidth: Float, viewHeight: Float, displayDegrees: Int): CameraPreviewFit {
        val quarterTurn = displayDegrees % 180 != 0
        val width = if (quarterTurn) naturalHeight else naturalWidth
        val height = if (quarterTurn) naturalWidth else naturalHeight
        val scale = minOf(viewWidth / width, viewHeight / height)
        // Camera2 has already oriented the texture and mirrored the front camera
        // along the natural display's horizontal axis. A quarter turn exchanges
        // the mirror axes, so compensate by reversing both axes in that case.
        val degrees = (360 - displayDegrees + if (front && quarterTurn) 180 else 0) % 360
        return CameraPreviewFit(scale * naturalWidth / viewWidth, scale * naturalHeight / viewHeight, degrees)
    }
}

internal data class CameraPreviewFit(val scaleX: Float, val scaleY: Float, val degrees: Int)
