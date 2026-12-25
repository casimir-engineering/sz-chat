package org.telegram.friends

import android.annotation.SuppressLint
import android.app.Activity
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.PixelFormat
import android.graphics.Rect as Area
import android.view.Gravity
import android.view.MotionEvent
import android.view.View
import android.view.ViewConfiguration
import android.view.ViewTreeObserver
import android.view.WindowInsets
import android.view.WindowManager
import android.view.WindowManager.LayoutParams
import android.view.accessibility.AccessibilityNodeInfo
import android.view.inspector.WindowInspector
import androidx.compose.ui.geometry.Rect
import kotlin.math.abs
import kotlin.math.roundToInt

/** What [activity] shows now: its own window, then menus and dialogs in the order they opened. */
internal fun shownWindows(activity: Activity): List<View> {
    val screen = activity.window.decorView
    return WindowInspector.getGlobalWindowViews().dropWhile { it !== screen }
        .filter { it !is FeedbackHandle && it.isShown && it.windowVisibility == View.VISIBLE && it.width > 0 && it.height > 0 }
}

/**
 * The feedback button in a small window of its own. Menus and dialogs are windows too, and would lie above a button
 * that is part of the screen. Each time one of them opens, the button's window goes above it.
 */
internal class FeedbackWindow(private val activity: Activity, private val button: FeedbackButton) :
    ViewTreeObserver.OnWindowFocusChangeListener, ViewTreeObserver.OnGlobalLayoutListener {
    private val manager: WindowManager = activity.windowManager
    private val density = activity.resources.displayMetrics.density
    private val width = (18 * density).roundToInt()
    private val height = (48 * density).roundToInt()
    private var handle: FeedbackHandle? = null
    private var below = emptyList<View>()
    private var heard = emptyList<View>()
    private var closed = false
    private var screen = ""
    private var area = Rect.Zero
    private var place = 0f
    private var controls = emptyList<Pair<View, Rect>>()
    private var fill = 0
    private var ink = 0
    private var dragged: Float? = null
    private val params = LayoutParams(width, height, LayoutParams.TYPE_APPLICATION, LayoutParams.FLAG_NOT_FOCUSABLE or
        LayoutParams.FLAG_NOT_TOUCH_MODAL or LayoutParams.FLAG_LAYOUT_IN_SCREEN or LayoutParams.FLAG_LAYOUT_NO_LIMITS,
        PixelFormat.TRANSLUCENT).apply {
        gravity = Gravity.TOP or Gravity.LEFT
        title = "Feedback"
        layoutInDisplayCutoutMode = LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES
        if (android.os.Build.VERSION.SDK_INT >= 30) fitInsetsTypes = 0
    }

    fun show(screen: String, area: Rect, place: Float, controls: List<Pair<View, Rect>>, fill: Int, ink: Int) {
        this.screen = screen
        this.area = area
        this.place = place
        this.controls = controls
        this.fill = fill
        this.ink = ink
        refresh()
    }

    fun close() {
        closed = true
        heard.forEach(::forget)
        heard = emptyList()
        below = emptyList()
        handle?.let(::remove)
        handle = null
    }

    // A window that opens takes the focus from the one below it.
    override fun onWindowFocusChanged(hasFocus: Boolean) = refresh()
    // The keyboard, or a dialog that changes its size.
    override fun onGlobalLayout() = refresh()

    private fun forget(window: View) {
        window.viewTreeObserver.removeOnWindowFocusChangeListener(this)
        window.viewTreeObserver.removeOnGlobalLayoutListener(this)
    }

    private fun remove(view: View) {
        try { manager.removeViewImmediate(view) } catch (_: IllegalArgumentException) { /* Gone with its activity. */ }
    }

    private fun refresh() {
        if (closed || activity.isFinishing || activity.isDestroyed) return
        val windows = shownWindows(activity)
        val opened = windows.filter { it !in below }
        // While the phone is locked no window shows, and the screen's own is the one that tells when it is back.
        val hear = (windows + activity.window.decorView).distinct()
        heard.filter { it !in hear }.forEach(::forget)
        hear.filter { it !in heard }.forEach {
            it.viewTreeObserver.addOnWindowFocusChangeListener(this)
            it.viewTreeObserver.addOnGlobalLayoutListener(this)
        }
        heard = hear
        below = windows
        val top = spot(windows)
        val old = handle
        if (top == null || windows.isEmpty()) {
            old?.let(::remove)
            handle = null
            return
        }
        val x = (area.right - width).roundToInt()
        val y = top.roundToInt()
        if (old != null && opened.isEmpty()) {
            old.paint(fill, ink)
            if (params.x != x || params.y != y) {
                params.x = x
                params.y = y
                manager.updateViewLayout(old, params)
            }
            return
        }
        params.x = x
        params.y = y
        val next = FeedbackHandle(activity, { Feedback.open(activity, screen) }, ::drag).also { it.paint(fill, ink) }
        try { manager.addView(next, params) } catch (_: RuntimeException) { return } // The activity is closing.
        handle = next
        old?.let(::remove)
    }

    /** Where the button goes in the window of the screen, or null if there is no room for it. */
    private fun spot(windows: List<View>): Float? {
        val screen = windows.firstOrNull() ?: return null
        val origin = IntArray(2).also(screen::getLocationOnScreen)
        val keyboard = if (android.os.Build.VERSION.SDK_INT < 30) 0 else maxOf(keyboard(screen), keyboard(windows.last()))
        val room = minOf(area.bottom, (screen.height - keyboard).toFloat()) - area.top - height
        if (room <= 0f) return null
        dragged?.let { return area.top + it.coerceIn(0f, room) }
        val taken = controls.mapNotNull { (root, rect) ->
            if (root !in windows || rect.isEmpty) return@mapNotNull null
            val at = IntArray(2).also(root::getLocationOnScreen)
            rect.translate((at[0] - origin[0]).toFloat(), (at[1] - origin[1]).toFloat())
                .takeIf { it.right > area.right - width && it.left < area.right }
        }.map { it.top - area.top..it.bottom - area.top }
        return freeSpot(place * (area.height - height), height.toFloat(), 0f, room + height, taken)?.plus(area.top)
    }

    @androidx.annotation.RequiresApi(30)
    private fun keyboard(window: View) = window.rootWindowInsets?.getInsets(WindowInsets.Type.ime())?.bottom ?: 0

    private fun drag(change: Float?) {
        val now = params.y - area.top
        if (change != null) dragged = (dragged ?: now) + change
        else {
            dragged = null
            button.move(now / (area.height - height))
            place = button.place
        }
        refresh()
    }
}

@SuppressLint("ViewConstructor")
internal class FeedbackHandle(activity: Activity, private val open: () -> Unit, private val drag: (Float?) -> Unit) : View(activity) {
    private val density = resources.displayMetrics.density
    private val slop = ViewConfiguration.get(activity).scaledTouchSlop
    private val paint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val icon = checkNotNull(activity.getDrawable(R.drawable.feedback)).mutate()
    private var last = 0f
    private var dragging = false

    init {
        contentDescription = "Send feedback"
        isClickable = true
    }

    fun paint(fill: Int, ink: Int) {
        if (paint.color == fill) return
        paint.color = fill
        icon.setTint(ink)
        invalidate()
    }

    override fun onInitializeAccessibilityNodeInfo(info: AccessibilityNodeInfo) {
        super.onInitializeAccessibilityNodeInfo(info)
        info.className = "android.widget.Button"
    }

    override fun onLayout(changed: Boolean, left: Int, top: Int, right: Int, bottom: Int) {
        // Otherwise a drag that begins here could count as the system's back gesture.
        systemGestureExclusionRects = listOf(Area(0, 0, width, height))
    }

    override fun onDraw(canvas: Canvas) {
        val left = width - 14 * density
        val top = (height - 44 * density) / 2
        val round = 7 * density
        // Only the corners on the left are round.
        canvas.save()
        canvas.clipRect(left, top, width.toFloat(), height - top)
        canvas.drawRoundRect(left, top, width + round, height - top, round, round, paint)
        canvas.restore()
        val size = (12 * density).roundToInt()
        val x = (left + density).roundToInt()
        val y = (height - size) / 2
        icon.setBounds(x, y, x + size, y + size)
        icon.draw(canvas)
    }

    override fun performClick(): Boolean {
        super.performClick()
        open()
        return true
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> { last = event.rawY; dragging = false }
            MotionEvent.ACTION_MOVE -> {
                if (!dragging && abs(event.rawY - last) > slop) { dragging = true; last = event.rawY }
                if (dragging) { drag(event.rawY - last); last = event.rawY }
            }
            MotionEvent.ACTION_UP -> if (dragging) drag(null) else performClick()
            MotionEvent.ACTION_CANCEL -> if (dragging) drag(null)
        }
        return true
    }
}
