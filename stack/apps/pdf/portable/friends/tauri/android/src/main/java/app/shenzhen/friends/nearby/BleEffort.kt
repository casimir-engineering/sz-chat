// How hard Bluetooth looks for others and shows itself (BleRadio): fully for half a minute after the app came to the
// front, and for as long as somebody waits for it (the nearby screen, a call, a copy, being visible to everyone).
// Otherwise both go on, less often, which costs the battery less and finds others a few seconds later.

package app.shenzhen.friends.nearby

import android.app.Activity
import android.app.Application
import android.os.Bundle
import android.os.SystemClock
import java.util.concurrent.ConcurrentHashMap

private const val FULL_MS = 30_000L

object BleEffort {
    private val holds: MutableSet<String> = ConcurrentHashMap.newKeySet()
    @Volatile private var until = 0L
    /** The radio's: it goes from less to full at once, and back at its next fresh start of the scan. */
    @Volatile internal var raised: () -> Unit = {}
    private var watching = false

    internal val full: Boolean get() = holds.isNotEmpty() || SystemClock.elapsedRealtime() < until

    /** Fully for half a minute from now. */
    fun begin() = raise { until = SystemClock.elapsedRealtime() + FULL_MS }

    /** Fully while [on], and half a minute longer. */
    fun hold(why: String, on: Boolean) {
        if (on) raise { holds.add(why) }
        else if (holds.remove(why)) until = SystemClock.elapsedRealtime() + FULL_MS
    }

    private fun raise(change: () -> Unit) {
        val before = full
        change()
        if (!before) raised()
    }

    /** From now on, whenever the app comes to the front. */
    @Synchronized
    internal fun watch(app: Application) {
        if (watching) return
        watching = true
        app.registerActivityLifecycleCallbacks(object : Application.ActivityLifecycleCallbacks {
            private val shown = HashSet<Activity>()
            override fun onActivityStarted(activity: Activity) {
                if (shown.isEmpty()) begin()
                shown.add(activity)
            }
            override fun onActivityStopped(activity: Activity) { shown.remove(activity) }
            override fun onActivityCreated(activity: Activity, savedInstanceState: Bundle?) {}
            override fun onActivityResumed(activity: Activity) {}
            override fun onActivityPaused(activity: Activity) {}
            override fun onActivitySaveInstanceState(activity: Activity, outState: Bundle) {}
            override fun onActivityDestroyed(activity: Activity) {}
        })
    }
}
