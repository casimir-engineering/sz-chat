package org.telegram.friends

import android.app.*
import android.content.*
import android.content.pm.ServiceInfo
import android.media.projection.MediaProjection
import android.media.projection.MediaProjectionManager
import android.os.*
import java.util.UUID

// A one-use, process-local handoff. No projection token in a service intent,
// saved state, PendingIntent or notification. This service is never restarted.
class ProjectionService : Service() {
    internal class Grant(val data: Intent, val ready: (MediaProjection) -> Unit, val stopped: () -> Unit,
                         /** For a call. Otherwise for the one picture of a feedback. */
                         val call: Boolean = true) {
        val ticket = UUID.randomUUID().toString()
    }

    companion object {
        private const val CHANNEL = "screen-sharing"
        private const val ID = 5377
        private const val STOP = "app.shenzhen.messenger.STOP_SCREEN_SHARE"
        private var pending: Grant? = null
        private var running: ProjectionService? = null

        internal val busy get() = pending != null || running != null

        internal fun start(context: Context, grant: Grant) {
            require(pending == null && running == null)
            pending = grant
            try {
                context.startForegroundService(Intent(context, ProjectionService::class.java).putExtra("ticket", grant.ticket))
            } catch (error: Exception) {
                pending = null
                throw error
            }
        }

        internal fun cancel(grant: Grant) {
            if (pending === grant) pending = null
            running?.takeIf { it.grant === grant }?.finish()
        }
    }

    private var grant: Grant? = null
    private var projection: MediaProjection? = null
    private val callback = object : MediaProjection.Callback() {
        override fun onStop() { finish() }
    }
    private val lock = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            if (intent.action == Intent.ACTION_SCREEN_OFF) finish()
        }
    }

    override fun onBind(intent: Intent?) = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == STOP) {
            if (grant?.ticket == intent.getStringExtra("ticket")) finish()
            else if (grant == null) stopSelf(startId)
            return START_NOT_STICKY
        }
        val token = pending?.takeIf { it.ticket == intent?.getStringExtra("ticket") }
        if (token == null || running != null) {
            if (running == null) stopSelf(startId)
            return START_NOT_STICKY
        }
        pending = null
        running = this
        grant = token
        try {
            val manager = requireNotNull(getSystemService(NotificationManager::class.java))
            manager.createNotificationChannel(NotificationChannel(CHANNEL, "Screen sharing", NotificationManager.IMPORTANCE_LOW))
            val stop = PendingIntent.getService(this, ID, Intent(this, ProjectionService::class.java)
                .setAction(STOP).putExtra("ticket", token.ticket), PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
            val open = PendingIntent.getActivity(this, ID, Intent(this, MainActivity::class.java),
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
            val status = Notification.Builder(this, CHANNEL).setSmallIcon(R.drawable.msg_screencast)
                .setContentTitle(if (token.call) "Screen sharing enabled" else "Taking a picture for your feedback")
                .setContentText(if (token.call) "Return to SZ Chat to manage the call." else null)
                .setOngoing(true).setLocalOnly(true).setVisibility(Notification.VISIBILITY_SECRET)
                .setContentIntent(open).setOnlyAlertOnce(true)
                .addAction(Notification.Action.Builder(null, "Stop sharing", stop).build())
                .apply { if (Build.VERSION.SDK_INT >= 31 && token.call) setForegroundServiceBehavior(Notification.FOREGROUND_SERVICE_IMMEDIATE) }
                .build()
            val microphone = if (token.call && Build.VERSION.SDK_INT >= 30) ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE else 0
            startForeground(ID, status, ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION or microphone)
            val filter = IntentFilter(Intent.ACTION_SCREEN_OFF)
            if (Build.VERSION.SDK_INT >= 33) registerReceiver(lock, filter, RECEIVER_NOT_EXPORTED)
            else registerReceiver(lock, filter)
            check(getSystemService(PowerManager::class.java)?.isInteractive == true)
            check(getSystemService(KeyguardManager::class.java)?.isDeviceLocked == false)
            val screen = requireNotNull(getSystemService(MediaProjectionManager::class.java)
                ?.getMediaProjection(Activity.RESULT_OK, token.data))
            projection = screen
            screen.registerCallback(callback, Handler(Looper.getMainLooper()))
            token.ready(screen)
        } catch (_: Exception) {
            finish()
        }
        return START_NOT_STICKY
    }

    private fun finish() {
        val old = grant ?: return
        grant = null
        running = null
        runCatching { unregisterReceiver(lock) }
        runCatching { projection?.unregisterCallback(callback) }
        runCatching { projection?.stop() }
        projection = null
        stopForeground(STOP_FOREGROUND_REMOVE)
        stopSelf()
        old.stopped()
    }

    override fun onDestroy() {
        finish()
        super.onDestroy()
    }
}
