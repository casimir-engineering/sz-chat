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
import android.os.Build
import androidx.core.app.NotificationCompat
import androidx.core.app.Person

internal object IncomingNotifications {
    const val SERVICE_ID = 5378
    private const val RING_ID = 5379
    const val INCOMING_CHANNEL = "incoming-calls"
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
        val system = manager(context)
        return system.areNotificationsEnabled() &&
            system.getNotificationChannel(INCOMING_CHANNEL)?.importance != NotificationManager.IMPORTANCE_NONE
    }

    fun canFullScreen(context: Context) =
        Build.VERSION.SDK_INT < 34 || manager(context).canUseFullScreenIntent()

    // Never update the extras of an old Answer button to refer to a new call.
    // The receiving component also checks the token against the live call.
    private const val FLAGS = PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_CANCEL_CURRENT

    private fun open(context: Context, token: String, action: String) = PendingIntent.getActivity(
        context, RING_ID, Intent(context, IncomingCallActivity::class.java)
            .setAction(action).putExtra(TOKEN, token)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP), FLAGS
    )

    private fun stop(context: Context, token: String, action: String) = PendingIntent.getService(
        context, RING_ID, Intent(context, CallService::class.java).setAction(action).putExtra(TOKEN, token), FLAGS
    )

    // No contact, account, message or conference identifiers in system UI or on a wearable.
    private fun caller(group: Boolean) = Person.Builder().setName(if (group) "Group call" else "Voice call").build()

    private fun base(context: Context, channel: String) = NotificationCompat.Builder(context, channel)
        .setSmallIcon(R.drawable.msg_calls)
        .setOngoing(true)
        .setLocalOnly(true)
        .setAllowSystemGeneratedContextualActions(false)
        .setVisibility(NotificationCompat.VISIBILITY_PUBLIC)

    private fun incoming(context: Context, token: String, group: Boolean, fullScreen: Boolean): Notification {
        val view = open(context, token, VIEW)
        val answer = open(context, token, ANSWER)
        val decline = stop(context, token, DECLINE)
        val builder = base(context, INCOMING_CHANNEL)
            .setCategory(NotificationCompat.CATEGORY_CALL)
            .setPriority(NotificationCompat.PRIORITY_MAX)
            .setContentTitle(if (group) "Incoming group call" else "Incoming voice call")
            .setContentIntent(view)
            .setTimeoutAfter(30_000) // Fail closed if the listener process dies mid-ring.
        if (fullScreen) {
            builder.setFullScreenIntent(view, true)
                .setStyle(NotificationCompat.CallStyle.forIncomingCall(caller(group), decline, answer))
        } else {
            // Android rejects standalone CallStyle without a full-screen intent.
            builder.addAction(R.drawable.msg_endcall, "Decline", decline)
                .addAction(R.drawable.msg_calls, "Answer", answer)
        }
        // The system handles channel settings, ring volume, vibration and Do Not Disturb.
        // Removing this notification also stops the ringtone.
        return builder.build().apply { flags = flags or Notification.FLAG_INSISTENT }
    }

    @SuppressLint("MissingPermission") // Checked in canNotify. Revocation can race with notify.
    fun show(context: Context, token: String, group: Boolean): Boolean {
        ensureChannels(context)
        if (!canNotify(context)) return false
        val system = manager(context)
        return postIncoming(context, token, group) { system.notify(RING_ID, it) }
    }

    internal fun postIncoming(context: Context, token: String, group: Boolean, post: (Notification) -> Unit): Boolean {
        fun attempt(fullScreen: Boolean): Boolean = try {
            post(incoming(context, token, group, fullScreen))
            true
        } catch (_: SecurityException) {
            false
        } catch (_: IllegalArgumentException) {
            false
        }
        // Android 14+ turns a denied full-screen request into an extended heads-up
        // alert, including on a sleeping display. Let System UI make that choice.
        // Only retry with ordinary actions if the platform rejects the notification.
        return attempt(fullScreen = true) || attempt(fullScreen = false)
    }

    fun cancel(context: Context) = manager(context).cancel(RING_ID)

    private fun status(context: Context): NotificationCompat.Builder {
        ensureChannels(context)
        return base(context, SERVICE_CHANNEL)
            .setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE)
            .setSilent(true)
            .setOnlyAlertOnce(true)
    }

    fun ongoing(context: Context, connecting: Boolean = false): Notification = status(context)
        .setCategory(NotificationCompat.CATEGORY_SERVICE)
        .setContentTitle(if (connecting) "Connecting…" else "Ready for calls")
        .setContentIntent(PendingIntent.getActivity(context, SERVICE_ID,
            Intent(context, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE))
        .setVisibility(NotificationCompat.VISIBILITY_SECRET)
        .build()

    fun active(context: Context, token: String, group: Boolean): Notification = status(context)
        .setCategory(NotificationCompat.CATEGORY_CALL)
        .setContentIntent(open(context, token, VIEW))
        .setStyle(NotificationCompat.CallStyle.forOngoingCall(caller(group), stop(context, token, END)))
        .build()
}
