package org.telegram.friends

import android.Manifest
import android.annotation.SuppressLint
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.media.AudioAttributes
import android.media.RingtoneManager
import android.net.Uri
import android.os.SystemClock
import android.os.Build
import android.service.notification.StatusBarNotification
import androidx.core.app.NotificationCompat
import androidx.core.app.Person

internal object IncomingNotifications {
    const val SERVICE_ID = 5378
    private const val RING_ID = 5379
    const val MISSED_ID = 5380
    private const val STOPPED_ID = 5381
    // From Android 16 on, the second of our notifications outside a group is made silent, whatever it is.
    // So each kind has a group, with a silent summary.
    private const val MISSED_GROUP_ID = 5382
    private const val RING_GROUP_ID = 5383
    private const val MISSED_GROUP = "szchat.missed"
    private const val RING_GROUP = "szchat.ring"
    private const val MISSED_CHANNEL = "missed-calls"
    const val INCOMING_CHANNEL = "incoming-calls"
    // Shows a call while CallRinger rings. How it rings is still set in INCOMING_CHANNEL.
    const val SHOWN_CHANNEL = "incoming-calls-shown"
    const val LISTENER_CHANNEL = "direct-listener"
    private const val SERVICE_CHANNEL = "call-service"
    const val VIEW = "app.shenzhen.messenger.VIEW_CALL"
    const val ANSWER = "app.shenzhen.messenger.ANSWER_CALL"
    const val DECLINE = "app.shenzhen.messenger.DECLINE_CALL"
    const val END = "app.shenzhen.messenger.END_CALL"
    const val TOKEN = "call_token"

    private fun manager(context: Context) = requireNotNull(context.getSystemService(NotificationManager::class.java))

    fun ensureChannels(context: Context) {
        val system = manager(context)
        if (system.getNotificationChannel(INCOMING_CHANNEL) == null) {
            val ringtone = RingtoneManager.getDefaultUri(RingtoneManager.TYPE_RINGTONE)
            val audio = AudioAttributes.Builder()
                .setUsage(AudioAttributes.USAGE_NOTIFICATION_RINGTONE)
                .setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION)
                .build()
            system.createNotificationChannel(NotificationChannel(
                INCOMING_CHANNEL, "Incoming calls", NotificationManager.IMPORTANCE_HIGH
            ).apply {
                setSound(ringtone, audio)
                enableVibration(true)
                setShowBadge(false)
            })
        }
        if (system.getNotificationChannel(SHOWN_CHANNEL) == null) {
            system.createNotificationChannel(NotificationChannel(
                SHOWN_CHANNEL, "Incoming call screen", NotificationManager.IMPORTANCE_HIGH
            ).apply {
                description = "The ringtone is set in Incoming calls."
                setSound(null, null)
                enableVibration(false)
                setShowBadge(false)
            })
        }
        if (system.getNotificationChannel(MISSED_CHANNEL) == null) {
            system.createNotificationChannel(NotificationChannel(
                MISSED_CHANNEL, "Missed calls", NotificationManager.IMPORTANCE_DEFAULT
            ))
        }
        if (system.getNotificationChannel(LISTENER_CHANNEL) == null) {
            system.createNotificationChannel(NotificationChannel(
                LISTENER_CHANNEL, "Connection status", NotificationManager.IMPORTANCE_LOW
            ).apply {
                description = "You can hide this without muting messages or calls."
                setSound(null, null)
                enableVibration(false)
                setShowBadge(false)
                lockscreenVisibility = Notification.VISIBILITY_SECRET
            })
        }
        if (system.getNotificationChannel(SERVICE_CHANNEL) == null) {
            system.createNotificationChannel(NotificationChannel(
                SERVICE_CHANNEL, "Call status", NotificationManager.IMPORTANCE_LOW
            ).apply {
                setSound(null, null)
                enableVibration(false)
                setShowBadge(false)
            })
        }
    }

    fun canNotify(context: Context): Boolean {
        if (Build.VERSION.SDK_INT >= 33 &&
            context.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
        ) return false
        return manager(context).areNotificationsEnabled() &&
            manager(context).getNotificationChannel(INCOMING_CHANNEL)?.importance != NotificationManager.IMPORTANCE_NONE
    }

    fun canFullScreen(context: Context) =
        Build.VERSION.SDK_INT < 34 || manager(context).canUseFullScreenIntent()

    private const val FLAGS = PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT

    private fun actionIntent(intent: Intent, token: String, action: String) = intent.setAction(action)
        // Intent identity includes the call, so updating a new notification cannot rebind an old button.
        .setData(Uri.fromParts("szchat-call", token, null)).putExtra(TOKEN, token)

    private fun open(context: Context, token: String, action: String) = PendingIntent.getActivity(
        context, RING_ID, actionIntent(Intent(context, IncomingCallActivity::class.java), token, action)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP), FLAGS
    )

    private fun stop(context: Context, token: String, action: String) = PendingIntent.getService(
        context, RING_ID, actionIntent(Intent(context, CallService::class.java), token, action), FLAGS
    )

    private fun openInbox(context: Context) = PendingIntent.getActivity(context, SERVICE_ID,
        Intent(context, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE)

    private fun callType(call: DirectCall) = if (call.key.conference) "group call" else "voice call"

    private fun caller(call: DirectCall): String =
        sequenceOf(call.name, call.hostName).map { it.filterNot(Char::isISOControl).trim() }
            .firstOrNull { it.isNotEmpty() }?.legible() ?: if (call.key.conference) "Group call" else "Unknown caller"

    private fun base(context: Context, channel: String) = NotificationCompat.Builder(context, channel)
        .setSmallIcon(R.drawable.msg_calls)
        .setLocalOnly(true)
        .setAllowSystemGeneratedContextualActions(false)
        .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)

    private fun NotificationCompat.Builder.inGroup(name: String) =
        setGroup(name).setGroupAlertBehavior(NotificationCompat.GROUP_ALERT_CHILDREN)

    /** Goes before the first of its group. */
    private fun summary(context: Context, channel: String, group: String) = base(context, channel)
        .inGroup(group).setGroupSummary(true).setSilent(true)
        .setContentTitle("SZ Chat").setContentIntent(openInbox(context)).setAutoCancel(true)

    private fun redacted(
        context: Context, channel: String, title: String, intent: PendingIntent, ongoing: Boolean,
    ): NotificationCompat.Builder = base(context, channel)
        .setVisibility(NotificationCompat.VISIBILITY_PUBLIC)
        .setCategory(NotificationCompat.CATEGORY_CALL)
        .setContentTitle(title)
        .setContentIntent(intent)
        .setOngoing(ongoing)
        .setShowWhen(!ongoing)

    private fun incoming(
        context: Context, token: String, call: DirectCall, fullScreen: Boolean, callStyle: Boolean, rings: Boolean,
    ): Notification {
        val channel = if (rings) INCOMING_CHANNEL else SHOWN_CHANNEL
        val view = open(context, token, VIEW)
        val answer = open(context, token, ANSWER)
        val decline = stop(context, token, DECLINE)
        val label = "Incoming ${callType(call)}"
        val public = redacted(context, channel, label, view, ongoing = true)
            .addAction(R.drawable.msg_endcall, "Decline", decline)
            .addAction(R.drawable.msg_calls, "Answer", answer).build()
        val builder = base(context, channel)
            .setCategory(NotificationCompat.CATEGORY_CALL)
            .setPriority(NotificationCompat.PRIORITY_MAX)
            .setContentTitle(caller(call))
            .setContentText(label)
            .setContentIntent(view)
            .setPublicVersion(public)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setShowWhen(false)
            .setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE)
            .setTimeoutAfter(CallRinger.MOST_MS)
        if (!rings) builder.setDeleteIntent(CallRinger.dismissed(context))
        if (fullScreen) builder.setFullScreenIntent(view, true)
        if (callStyle && Build.VERSION.SDK_INT >= 31) {
            builder.setStyle(NotificationCompat.CallStyle.forIncomingCall(
                Person.Builder().setName(caller(call)).build(), decline, answer
            ))
        } else {
            builder.addAction(R.drawable.msg_endcall, "Decline", decline)
                .addAction(R.drawable.msg_calls, "Answer", answer).inGroup(RING_GROUP)
        }
        // Use Android's ringtone, vibration, channel settings and Do Not Disturb policy.
        return builder.build().apply { if (rings) flags = flags or Notification.FLAG_INSISTENT }
    }

    @SuppressLint("MissingPermission")
    fun show(context: Context, token: String, call: DirectCall, fullScreen: Boolean): Boolean {
        ensureChannels(context)
        if (!canNotify(context)) return false
        val ringer = CallRinger.canRing(context)
        val shown = postIncoming(context, token, call, fullScreen, rings = !ringer) {
            if (it.group == RING_GROUP) manager(context).notify(RING_GROUP_ID,
                summary(context, it.channelId, RING_GROUP).setTimeoutAfter(CallRinger.MOST_MS).build())
            manager(context).notify(RING_ID, it)
        }
        if (shown && ringer) CallRinger.start(context)
        return shown
    }

    internal fun postIncoming(
        context: Context, token: String, call: DirectCall, fullScreen: Boolean = true, rings: Boolean = true,
        post: (Notification) -> Unit,
    ): Boolean {
        fun attempt(wake: Boolean, callStyle: Boolean): Boolean = try {
            post(incoming(context, token, call, wake, callStyle, rings))
            true
        } catch (_: SecurityException) {
            false
        } catch (_: IllegalArgumentException) {
            false
        }
        // A device without full-screen access can show Android's heads-up fallback.
        return attempt(fullScreen, callStyle = fullScreen) ||
            (fullScreen && attempt(wake = false, callStyle = false))
    }

    fun cancel(context: Context) {
        CallRinger.stop()
        manager(context).cancel(RING_ID)
        manager(context).cancel(RING_GROUP_ID)
    }

    /** Android ended the app in the background, or would not let it start: nothing arrives until it is opened. */
    @SuppressLint("MissingPermission")
    fun stopped(context: Context) {
        ensureChannels(context)
        if (!canNotify(context)) return
        manager(context).notify(MISSED_GROUP_ID, summary(context, MISSED_CHANNEL, MISSED_GROUP).build())
        manager(context).notify(STOPPED_ID, NotificationCompat.Builder(context, MISSED_CHANNEL).inGroup(MISSED_GROUP)
            .setSmallIcon(R.drawable.msg_calls)
            .setContentTitle("You may miss messages")
            .setContentText("SZ Chat stopped. Open it to receive messages and calls again.")
            .setContentIntent(openInbox(context))
            .setAutoCancel(true)
            .setOnlyAlertOnce(true)
            .setLocalOnly(true)
            .build())
    }

    fun cancelMissed(context: Context, call: DirectCall) = cancelMissed(context, MessageNotifications.callTag(call))

    /** Without a [tag] all of them. */
    fun cancelMissed(context: Context, tag: String? = null) {
        val manager = manager(context)
        if (tag != null) manager.cancel(tag, MISSED_ID)
        else manager.activeNotifications.filter { it.id == MISSED_ID }.forEach { manager.cancel(it.tag, it.id) }
        dropSummary(manager) { it.id == MISSED_ID && (tag == null || it.tag == tag) }
    }

    fun cancelStopped(context: Context) {
        manager(context).cancel(STOPPED_ID)
        dropSummary(manager(context)) { it.id == STOPPED_ID }
    }

    /** The summary goes with the last one, or it would stay behind alone. Android may still name what is [gone]. */
    private fun dropSummary(manager: NotificationManager, gone: (StatusBarNotification) -> Boolean) {
        val shown = manager.activeNotifications
        if (shown.any { it.id == MISSED_GROUP_ID } && shown.none { (it.id == MISSED_ID || it.id == STOPPED_ID) && !gone(it) })
            manager.cancel(MISSED_GROUP_ID)
    }

    @SuppressLint("MissingPermission")
    fun updateStatus(context: Context, notification: Notification) {
        manager(context).notify(SERVICE_ID, notification)
    }

    fun showsStatus(context: Context) = manager(context).activeNotifications.any { it.id == SERVICE_ID }

    private fun status(context: Context, channel: String = SERVICE_CHANNEL): NotificationCompat.Builder {
        ensureChannels(context)
        return base(context, channel)
            .setOngoing(true)
            .setSilent(true)
            .setOnlyAlertOnce(true)
            .setShowWhen(false)
    }

    fun ongoing(context: Context, connecting: Boolean = false, calls: Boolean = true, transfer: Boolean = false): Notification = status(context, LISTENER_CHANNEL)
        // Android takes back that a person hid it, if it was never shown before.
        .setForegroundServiceBehavior(if (transfer) NotificationCompat.FOREGROUND_SERVICE_DEFERRED
            else NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE)
        .setPriority(NotificationCompat.PRIORITY_LOW)
        .setCategory(NotificationCompat.CATEGORY_SERVICE)
        .setContentTitle(when {
            connecting -> "Connecting…"
            transfer -> "Still sending or receiving"
            else -> "SZ Chat is running"
        })
        .setContentText(when {
            connecting -> null
            transfer -> "This goes away when it’s done."
            calls -> "So messages and calls reach you."
            else -> "So messages reach you."
        })
        .setContentIntent(openInbox(context))
        .setVisibility(NotificationCompat.VISIBILITY_SECRET)
        .build()

    fun active(context: Context, token: String, call: DirectCall, startedAt: Long?): Notification {
        val view = open(context, token, VIEW)
        val end = stop(context, token, END)
        val label = if (call.phase == Phase.Outgoing) "Calling…" else "Ongoing ${callType(call)}"
        val builder = status(context)
            .setCategory(NotificationCompat.CATEGORY_CALL)
            .setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE)
            .setContentTitle(caller(call))
            .setContentText(label)
            .setContentIntent(view)
            .setPublicVersion(redacted(context, SERVICE_CHANNEL, label, view, ongoing = true)
                .addAction(R.drawable.msg_endcall, "End call", end).build())
        if (startedAt != null) {
            builder.setWhen(System.currentTimeMillis() - (SystemClock.elapsedRealtime() - startedAt))
                .setShowWhen(true)
                .setUsesChronometer(true)
        }
        if (Build.VERSION.SDK_INT >= 31) {
            builder.setStyle(NotificationCompat.CallStyle.forOngoingCall(
                Person.Builder().setName(caller(call)).build(), end
            ))
        } else builder.addAction(R.drawable.msg_endcall, "End call", end)
        return builder.build()
    }

    fun missed(context: Context, call: DirectCall) =
        missed(context, MessageNotifications.callTag(call), "Missed ${callType(call)}", caller(call))

    /** One for each chat. */
    @SuppressLint("MissingPermission")
    fun missed(context: Context, tag: String, title: String, who: String) {
        ensureChannels(context)
        if (!manager(context).areNotificationsEnabled()) return
        val inbox = MessageNotifications.openChat(context, tag)
        val notification = base(context, MISSED_CHANNEL)
            .setCategory(Notification.CATEGORY_MISSED_CALL)
            .setContentTitle(title.legible())
            .setContentText(if (AppLock.check()) null else who.legible())
            .setContentIntent(inbox)
            .setAutoCancel(true)
            .inGroup(MISSED_GROUP)
            .setPublicVersion(redacted(context, MISSED_CHANNEL, title, inbox, ongoing = false).build())
            .build()
        try {
            manager(context).notify(MISSED_GROUP_ID, summary(context, MISSED_CHANNEL, MISSED_GROUP).build())
            manager(context).notify(tag, MISSED_ID, notification)
        } catch (_: SecurityException) {
            // Permission may have been revoked as the call ended.
        }
    }
}
