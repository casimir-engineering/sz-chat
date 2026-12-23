package org.telegram.friends

import android.app.Notification
import android.app.NotificationManager
import android.content.Context
import android.media.AudioAttributes
import android.media.RingtoneManager
import android.os.Build

// Disposable emulator, fresh channels. No call is placed and no ringtone is played.
internal fun checkIncomingNotifications(context: Context) {
    val system = requireNotNull(context.getSystemService(NotificationManager::class.java))
    val calls = IncomingNotifications
    calls.ensureChannels(context)
    check(calls.canNotify(context))
    val channel = requireNotNull(system.getNotificationChannel(calls.INCOMING_CHANNEL))
    check(channel.importance == NotificationManager.IMPORTANCE_HIGH)
    check(channel.sound == RingtoneManager.getDefaultUri(RingtoneManager.TYPE_RINGTONE))
    check(channel.audioAttributes?.usage == AudioAttributes.USAGE_NOTIFICATION_RINGTONE)
    check(!channel.canBypassDnd())
    check(channel.shouldVibrate())

    val marker = "private-call-token"
    val invite = DirectCall(CallKey("call", "peer"), "Alice Test Caller", Phase.Incoming, "lan")
    val group = invite.copy(key = invite.key.copy(conference = true), name = "Test Group")
    val accepted = mutableListOf<Notification>()
    check(calls.postIncoming(context, marker, invite) { accepted.add(it) })
    // Also run with the full-screen app op denied. The first request must
    // still carry the intent so Android can replace it with a heads-up alert.
    val normal = accepted.single()
    fun checkFallback(error: RuntimeException): Notification {
        val attempts = mutableListOf<Notification>()
        check(calls.postIncoming(context, "other-token", group) {
            attempts.add(it)
            if (attempts.size == 1) throw error
        })
        check(attempts.size == 2)
        check(attempts.first().fullScreenIntent != null)
        check(attempts.last().fullScreenIntent == null)
        return attempts.last()
    }
    checkFallback(SecurityException())
    val compact = checkFallback(IllegalArgumentException())
    var rejected = 0
    check(!calls.postIncoming(context, "blocked", invite) {
        rejected++
        throw SecurityException()
    })
    check(rejected == 2)
    check(normal.fullScreenIntent == normal.contentIntent && normal.contentIntent != null)
    check(normal.contentIntent != compact.contentIntent)
    check(compact.actions.map { it.title.toString() } == listOf("Decline", "Answer"))
    for ((ring, name) in listOf(normal to invite.name, compact to group.name)) {
        check(ring.category == Notification.CATEGORY_CALL && ring.channelId == channel.id)
        check(ring.flags and Notification.FLAG_INSISTENT != 0)
        check(ring.flags and Notification.FLAG_LOCAL_ONLY != 0)
        check(ring.timeoutAfter == 30_000L)
        check(!ring.extras.toString().contains(marker))
        check(ring.extras.getCharSequence(Notification.EXTRA_TITLE)?.toString() == name)
        check(ring.visibility == Notification.VISIBILITY_PRIVATE)
        check(!ring.publicVersion.extras.toString().contains(name))
        check(ring.actions.size == 2)
        if (Build.VERSION.SDK_INT >= 31) {
            check(ring.actions.all { it.actionIntent.isImmutable })
            check(ring.actions.count { it.actionIntent.isActivity } == 1)
            check(ring.actions.count { it.actionIntent.isService } == 1)
            check(ring.contentIntent.isImmutable)
        }
    }
    // A new token cannot replace the previous Answer intent.
    if (Build.VERSION.SDK_INT >= 31) {
        check(normal.extras.getString(Notification.EXTRA_TEMPLATE) == Notification.CallStyle::class.java.name)
        check(normal.actions.single { it.actionIntent.isActivity }.actionIntent !=
            compact.actions.single { it.actionIntent.isActivity }.actionIntent)
    }

    val idle = calls.ongoing(context)
    val active = calls.active(context, marker, group.copy(phase = Phase.Active), startedAt = 100)
    check(idle.visibility == Notification.VISIBILITY_SECRET)
    check(active.actions.size == 1)
    check(active.extras.getBoolean(Notification.EXTRA_SHOW_CHRONOMETER))
    if (Build.VERSION.SDK_INT >= 31) check(active.actions.single().actionIntent.isService)
    check(idle.channelId == calls.LISTENER_CHANNEL && idle.channelId != active.channelId && idle.channelId != channel.id)
    check(system.getNotificationChannel(idle.channelId).sound == null)
    for (status in listOf(idle, active)) {
        check(status.fullScreenIntent == null && status.flags and Notification.FLAG_INSISTENT == 0)
        check(status.flags and Notification.FLAG_ONGOING_EVENT != 0)
    }
}
