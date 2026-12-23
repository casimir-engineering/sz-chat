package org.telegram.friends

import android.app.NotificationManager
import android.content.Context
import android.content.Intent
import androidx.core.content.edit
import androidx.core.net.toUri
import android.os.Build
import android.os.PowerManager
import android.provider.Settings
import androidx.activity.compose.LocalActivity
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect

private fun preferences(context: Context) =
    context.getSharedPreferences("call_settings", Context.MODE_PRIVATE)

internal fun backgroundCallsEnabled(context: Context) =
    preferences(context).getBoolean("background", true)

@Composable
internal fun BackgroundCallSettings() {
    val activity = LocalActivity.current as? MainActivity ?: return
    var enabled by remember { mutableStateOf(backgroundCallsEnabled(activity)) }
    var allowed by remember { mutableStateOf(IncomingNotifications.canNotify(activity)) }
    var fullScreen by remember { mutableStateOf(IncomingNotifications.canFullScreen(activity)) }
    val power = remember(activity) { activity.getSystemService(PowerManager::class.java) }
    var restricted by remember { mutableStateOf(power?.isIgnoringBatteryOptimizations(activity.packageName) == false) }
    val manager = requireNotNull(activity.getSystemService(NotificationManager::class.java))
    fun visible() = manager.areNotificationsEnabled() &&
        manager.getNotificationChannel(IncomingNotifications.LISTENER_CHANNEL)?.importance != NotificationManager.IMPORTANCE_NONE
    var showStatus by remember { mutableStateOf(visible()) }
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) {
        showStatus = visible()
        restricted = power?.isIgnoringBatteryOptimizations(activity.packageName) == false
        allowed = IncomingNotifications.canNotify(activity)
        fullScreen = IncomingNotifications.canFullScreen(activity)
    }
    Row(Modifier.fillMaxWidth().toggleable(enabled, role = Role.Switch) {
        preferences(activity).edit { putBoolean("background", it) }
        enabled = it
        activity.updateCallService()
    }.heightIn(min = 58.dp).padding(horizontal = 18.dp), verticalAlignment = Alignment.CenterVertically) {
        Icon(painterResource(R.drawable.msg_calls), null, Modifier.size(26.dp), tint = MaterialTheme.colorScheme.primary)
        Text("Background calls", Modifier.weight(1f).padding(start = 20.dp), fontSize = 17.sp)
        Switch(checked = enabled, onCheckedChange = null)
    }
    if (enabled) {
        val uri = ("package:" + activity.packageName).toUri()
        val (label, action) = when {
            !allowed -> "Allow call notifications" to
                if (activity.getSystemService(android.app.NotificationManager::class.java)?.areNotificationsEnabled() != true)
                    Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).putExtra(Settings.EXTRA_APP_PACKAGE, activity.packageName)
                else Intent(Settings.ACTION_CHANNEL_NOTIFICATION_SETTINGS)
                    .putExtra(Settings.EXTRA_APP_PACKAGE, activity.packageName)
                    .putExtra(Settings.EXTRA_CHANNEL_ID, IncomingNotifications.INCOMING_CHANNEL)
            Build.VERSION.SDK_INT >= 34 && !fullScreen -> "Show calls on lock screen" to
                Intent(Settings.ACTION_MANAGE_APP_USE_FULL_SCREEN_INTENT, uri)
            // Google Play services wakes a sleeping phone for a call. Without it Android can suspend the
            // connection in Doze. Only ask for an exception on a deliberate tap here.
            restricted && !PushWake.active(activity) -> "Allow calls in deep sleep" to
                Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, uri)
            else -> "" to null
        }
        if (action != null) {
            Text(label, Modifier.fillMaxWidth().clickable {
                try {
                    activity.startActivity(action)
                } catch (_: android.content.ActivityNotFoundException) {
                    activity.startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, uri))
                }
            }.heightIn(min = 48.dp).padding(start = 64.dp, end = 18.dp, top = 10.dp, bottom = 10.dp),
                color = MaterialTheme.colorScheme.primary, fontSize = 15.sp)
        }
    }
    Column(Modifier.fillMaxWidth().clickable(role = Role.Button) {
        IncomingNotifications.ensureChannels(activity)
        val settings = Intent(Settings.ACTION_CHANNEL_NOTIFICATION_SETTINGS)
            .putExtra(Settings.EXTRA_APP_PACKAGE, activity.packageName)
            .putExtra(Settings.EXTRA_CHANNEL_ID, IncomingNotifications.LISTENER_CHANNEL)
        try {
            activity.startActivity(settings)
        } catch (_: android.content.ActivityNotFoundException) {
            activity.startActivity(Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS)
                .putExtra(Settings.EXTRA_APP_PACKAGE, activity.packageName))
        }
    }.padding(start = 64.dp, end = 18.dp, top = 12.dp, bottom = 12.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text("Connection status", Modifier.weight(1f), fontSize = 17.sp)
            Text(if (showStatus) "Shown" else "Hidden", color = MaterialTheme.colorScheme.primary, fontSize = 15.sp)
        }
        Text(if (showStatus) "Hide the “Listening…” notification without muting calls or messages."
            else "Show the “Listening…” notification in Android settings.",
            Modifier.padding(top = 4.dp), color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 14.sp)
    }
    HorizontalDivider(Modifier.padding(start = 64.dp), thickness = 0.5.dp)
}
