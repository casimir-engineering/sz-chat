package org.telegram.friends

import android.content.Context
import android.view.InputDevice
import android.view.MotionEvent
import android.view.ViewConfiguration
import android.widget.ImageButton

// A standard View posts its click after UP, so the IME can commit the first
// character of the next message into this one. Finish the tap in this input
// dispatch. Keep performClick for touch, accessibility, sound and keyboard.
internal class ComposerSendButton(context: Context) : ImageButton(context) {
    private val slop = ViewConfiguration.get(context).scaledTouchSlop
    private var pointer = MotionEvent.INVALID_POINTER_ID

    private fun resetTap() {
        pointer = MotionEvent.INVALID_POINTER_ID
        isPressed = false
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        val inside = event.x >= 0 && event.x < width && event.y >= 0 && event.y < height
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                resetTap()
                if (!inside || !isEnabled || !isClickable || event.pointerCount != 1 ||
                    (event.isFromSource(InputDevice.SOURCE_MOUSE) &&
                        !event.isButtonPressed(MotionEvent.BUTTON_PRIMARY))) return false
                pointer = event.getPointerId(0)
                drawableHotspotChanged(event.x, event.y)
                isPressed = true
            }
            MotionEvent.ACTION_MOVE -> {
                if (!isEnabled || event.pointerCount != 1 || pointer != event.getPointerId(0) ||
                    event.x < -slop || event.x >= width + slop || event.y < -slop || event.y >= height + slop) resetTap()
            }
            MotionEvent.ACTION_UP -> {
                val send = isEnabled && isClickable && isPressed && inside && event.pointerCount == 1 &&
                    pointer == event.getPointerId(0)
                resetTap()
                if (send) performClick()
            }
            else -> resetTap()
        }
        return true
    }

    override fun performClick(): Boolean = isEnabled && super.performClick()

    override fun onCancelPendingInputEvents() {
        resetTap()
        super.onCancelPendingInputEvents()
    }

    override fun onDetachedFromWindow() {
        resetTap()
        super.onDetachedFromWindow()
    }
}
