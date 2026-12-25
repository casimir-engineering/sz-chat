package org.telegram.friends

import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.media.MediaPlayer
import android.media.RingtoneManager
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.VibrationEffect
import android.os.Vibrator
import android.util.Log
import androidx.core.content.ContextCompat

/**
 * Rings for a call, the way VoIPService does. Android makes a notification silent that comes soon after others,
 * so a call right after a message must not depend on the sound of its notification.
 */
internal object CallRinger {
    const val MOST_MS = 30_000L
    private const val DISMISSED = "org.telegram.friends.CALL_DISMISSED"
    private val attributes = AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_NOTIFICATION_RINGTONE)
        .setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION).build()
    private val main = Handler(Looper.getMainLooper())
    private val late = Runnable { stop() }
    private var app: Context? = null
    private var player: MediaPlayer? = null
    private var vibrator: Vibrator? = null
    private var focus: AudioFocusRequest? = null

    private fun audio(context: Context) = context.getSystemService(AudioManager::class.java)
    private fun notices(context: Context) = context.getSystemService(NotificationManager::class.java)
    private fun undisturbed(context: Context) =
        notices(context).currentInterruptionFilter == NotificationManager.INTERRUPTION_FILTER_ALL

    private val changes = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            when (intent.action) {
                DISMISSED -> stop()
                NotificationManager.ACTION_INTERRUPTION_FILTER_CHANGED -> if (!undisturbed(context)) stop()
                // Comes once at the start too, with what already is.
                AudioManager.RINGER_MODE_CHANGED_ACTION -> if (!isInitialStickyBroadcast) app?.let { silence(); sound(it) }
            }
        }
    }

    /**
     * Do not disturb has exceptions that only Android knows, a call on the phone has its own quiet sign, and who made
     * incoming calls silent wants no ringing. In these cases the notification does it all.
     */
    fun canRing(context: Context): Boolean {
        val high = NotificationManager.IMPORTANCE_HIGH
        val manager = notices(context)
        // From Android 17 on, an app without a window or a service in front is not heard, and isn't told.
        val heard = Build.VERSION.SDK_INT < 37 || BackgroundCalls.visible || BackgroundCalls.serving
        return heard && undisturbed(context) && audio(context).mode == AudioManager.MODE_NORMAL &&
            (manager.getNotificationChannel(IncomingNotifications.INCOMING_CHANNEL)?.importance ?: 0) >= high &&
            (manager.getNotificationChannel(IncomingNotifications.SHOWN_CHANNEL)?.importance ?: 0) >= high
    }

    /** Whoever wipes the notification away wants quiet. */
    fun dismissed(context: Context): PendingIntent = PendingIntent.getBroadcast(context, 0,
        Intent(DISMISSED).setPackage(context.packageName), PendingIntent.FLAG_IMMUTABLE)

    fun start(context: Context) {
        stop()
        val app = context.applicationContext
        this.app = app
        ContextCompat.registerReceiver(app, changes, IntentFilter(DISMISSED).apply {
            addAction(AudioManager.RINGER_MODE_CHANGED_ACTION)
            addAction(NotificationManager.ACTION_INTERRUPTION_FILTER_CHANGED)
        }, ContextCompat.RECEIVER_NOT_EXPORTED)
        main.postDelayed(late, MOST_MS)
        sound(app)
    }

    fun stop() {
        val app = app ?: return
        silence()
        this.app = null
        main.removeCallbacks(late)
        runCatching { app.unregisterReceiver(changes) }
    }

    private fun sound(context: Context) {
        val mode = audio(context).ringerMode
        if (mode == AudioManager.RINGER_MODE_SILENT) return
        val channel = notices(context).getNotificationChannel(IncomingNotifications.INCOMING_CHANNEL) ?: return
        val tone = channel.sound
        if (mode == AudioManager.RINGER_MODE_NORMAL && tone != null) {
            // It rings without it too. This only pauses what else is playing.
            focus = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT).setAudioAttributes(attributes).build()
                .also { runCatching { audio(context).requestAudioFocus(it) } }
            play(context, tone)
        }
        if (channel.shouldVibrate() || mode == AudioManager.RINGER_MODE_VIBRATE && tone != null) runCatching {
            vibrator = context.getSystemService(Vibrator::class.java)?.also {
                @Suppress("DEPRECATION")
                it.vibrate(VibrationEffect.createWaveform(longArrayOf(0, 700, 500), 0), attributes)
            }
        }
    }

    private fun play(context: Context, tone: Uri) {
        val usual = RingtoneManager.getDefaultUri(RingtoneManager.TYPE_RINGTONE)
        val next = MediaPlayer()
        player = next
        fun failed(error: Any?) {
            Log.w("CallRinger", "This ringtone can't be played: $error")
            next.release()
            if (player !== next) return
            player = null
            // A sound file that was chosen once and is gone.
            if (tone != usual) play(context, usual)
        }
        try {
            next.setAudioAttributes(attributes)
            next.isLooping = true
            next.setOnPreparedListener { if (player === it) it.start() }
            next.setOnErrorListener { _, what, extra -> failed("$what $extra"); true }
            next.setDataSource(context, tone)
            next.prepareAsync()
        } catch (error: Exception) { failed(error) }
    }

    private fun silence() {
        player?.let { player = null; runCatching { it.stop() }; it.release() }
        vibrator?.cancel()
        vibrator = null
        focus?.let { request -> app?.let { audio(it).abandonAudioFocusRequest(request) } }
        focus = null
    }
}
