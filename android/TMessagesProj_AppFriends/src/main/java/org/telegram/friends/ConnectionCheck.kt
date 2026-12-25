package org.telegram.friends

import android.app.AlarmManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.os.PowerManager
import android.os.SystemClock

private const val EVERY = 12 * 60_000L
private const val AWAKE = 10_000L

/**
 * While the phone sleeps, the library's clocks stand still and it can't notice that its connection died. Where no push
 * can wake the phone either, this lets it run for a few seconds now and then. The library does the checking.
 *
 * Where the app rests between pushes ([Quiet]), it fetches what waits.
 */
internal object ConnectionCheck {
    // Unknown at first: an alarm outlives the process that set it.
    private var waiting: Boolean? = null
    // Android lets go of a lock that nothing refers to any more.
    private var lock: PowerManager.WakeLock? = null

    private fun alarm(context: Context) = PendingIntent.getBroadcast(context, 0,
        Intent(context, ConnectionCheckReceiver::class.java), PendingIntent.FLAG_IMMUTABLE)

    fun update(context: Context, wanted: Boolean) {
        if (wanted != waiting) set(context, wanted)
    }

    private fun set(context: Context, wanted: Boolean) {
        waiting = wanted
        val manager = context.getSystemService(AlarmManager::class.java) ?: return
        if (wanted) manager.setAndAllowWhileIdle(AlarmManager.ELAPSED_REALTIME_WAKEUP,
            SystemClock.elapsedRealtime() + EVERY, alarm(context))
        else manager.cancel(alarm(context))
    }

    fun due(context: Context) {
        BackgroundCalls.attach(context)
        val wanted = BackgroundCalls.checks
        if (wanted) {
            if (BackgroundCalls.serving) lock = PushWake.awake(context, AWAKE)
            else {
                BackgroundCalls.work(context) {
                    Quiet.fetch()
                    if (Quiet.askDue(context)) Quiet.ask(context, rest = false, push = true)
                }
                if (Quiet.tries(context)) BackgroundCalls.testing(context) { Quiet.attempt(context) }
            }
        }
        Quiet.ran(context)
        set(context, wanted)
    }
}

class ConnectionCheckReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) = ConnectionCheck.due(context.applicationContext)
}
