package org.telegram.friends

import android.app.AlarmManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.PowerManager
import android.os.SystemClock

private const val EVERY = 12 * 60_000L
private const val OFTEN = 5 * 60_000L
private const val SOON = 2 * 60_000L
private const val AWAKE = 10_000L

/**
 * While the phone sleeps, the library's clocks stand still and it can't notice that its connection died. Where no push
 * can wake the phone either, this lets it run for a few seconds now and then. The library does the checking.
 *
 * Where the app rests between pushes ([Quiet]), it fetches what waits: more often where none arrives, and also when the
 * phone wakes up for whatever reason after a while, such as when the person picks it up.
 */
internal object ConnectionCheck {
    // Unknown at first: an alarm outlives the process that set it.
    private var waiting: Boolean? = null
    private var often = false
    private var awaiting = false
    // Android lets go of a lock that nothing refers to any more.
    private var lock: PowerManager.WakeLock? = null

    private const val WAKES = 0
    private const val AWAITS = 1
    private fun alarm(context: Context, which: Int) = PendingIntent.getBroadcast(context, which,
        Intent(context, ConnectionCheckReceiver::class.java), PendingIntent.FLAG_IMMUTABLE)

    fun update(context: Context, wanted: Boolean) {
        // Also as soon as pushes stop: the next look must not wait for the old alarm.
        if (wanted != waiting || wanted && !often && Quiet.silent(context)) {
            set(context, wanted)
        } else if (wanted && awaiting != Quiet.rests(context)) {
            val manager = context.getSystemService(AlarmManager::class.java) ?: return
            // A change to Stay connected does not move the wakeup alarm.
            setAwaits(context, manager, SystemClock.elapsedRealtime(), Quiet.silent(context))
        }
    }

    private fun set(context: Context, wanted: Boolean) {
        waiting = wanted
        val manager = context.getSystemService(AlarmManager::class.java) ?: return
        if (!wanted) {
            manager.cancel(alarm(context, WAKES))
            manager.cancel(alarm(context, AWAITS))
            awaiting = false
            return
        }
        val now = SystemClock.elapsedRealtime()
        val exact = Build.VERSION.SDK_INT < 31 || manager.canScheduleExactAlarms()
        val silent = Quiet.silent(context)
        often = silent
        if (exact && silent)
            manager.setExactAndAllowWhileIdle(AlarmManager.ELAPSED_REALTIME_WAKEUP, now + OFTEN, alarm(context, WAKES))
        else manager.setAndAllowWhileIdle(AlarmManager.ELAPSED_REALTIME_WAKEUP, now + EVERY, alarm(context, WAKES))
        setAwaits(context, manager, now, silent)
    }

    private fun setAwaits(context: Context, manager: AlarmManager, now: Long, silent: Boolean) {
        // This one leaves the phone asleep. With the service, the app is connected anyway. Never exact: Android 12 deletes
        // those when the person takes the permission away, and one must be left.
        awaiting = Quiet.rests(context)
        if (!awaiting) manager.cancel(alarm(context, AWAITS))
        else manager.set(AlarmManager.ELAPSED_REALTIME, now + if (silent) SOON else EVERY, alarm(context, AWAITS))
    }

    private var looked = -AWAKE

    fun due(context: Context) {
        // Woken by one alarm, the phone delivers the other as well.
        val now = SystemClock.elapsedRealtime()
        if (now - looked < AWAKE) return
        looked = now
        BackgroundCalls.attach(context)
        val wanted = BackgroundCalls.checks
        if (wanted && !BackgroundCalls.visible) {
            if (BackgroundCalls.serving) lock = PushWake.awake(context, AWAKE)
            else if (Quiet.rests(context) &&
                context.getSystemService(android.net.ConnectivityManager::class.java)?.activeNetwork == null) {
                // With no route, wait for one. Keep both alarms as a fallback in case the job cannot run.
                Quiet.watch(context)
            } else if (!Quiet.justChecked(context) || Quiet.askDue(context) || Quiet.tries(context) || PushWake.due(context)) {
                BackgroundCalls.work(context) {
                    Quiet.fetch(context, poll = true)
                    if (Quiet.askDue(context)) Quiet.ask(context, rest = false, push = true)
                }
                if (Quiet.tries(context)) BackgroundCalls.testing(context) { Quiet.attempt(context) }
                if (PushWake.due(context)) BackgroundCalls.testing(context) { PushWake.attempt(context) }
            }
        }
        if (Quiet.online(context)) Quiet.ran(context)
        set(context, wanted)
    }
}

class ConnectionCheckReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) = ConnectionCheck.due(context.applicationContext)
}
