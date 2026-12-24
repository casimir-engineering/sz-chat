package org.telegram.friends

import android.app.Activity
import android.app.NotificationManager
import android.content.ActivityNotFoundException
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
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect

private fun preferences(context: Context) =
    context.getSharedPreferences("call_settings", Context.MODE_PRIVATE)

/** Android holds messages back while the phone sleeps, and no push from Google gets through to fetch them. */
@Composable
private fun heldWhileAsleep(context: Context): Boolean {
    val power = remember(context) { context.getSystemService(PowerManager::class.java) }
    fun restricted() = power?.isIgnoringBatteryOptimizations(context.packageName) == false
    var restricted by remember { mutableStateOf(restricted()) }
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) { restricted = restricted() }
    return restricted && PushWake.missing
}

private fun open(activity: Activity, intent: Intent, fallback: String) = try {
    activity.startActivity(intent)
} catch (_: ActivityNotFoundException) {
    val app = if (fallback == Settings.ACTION_APPLICATION_DETAILS_SETTINGS) Intent(fallback, packageUri(activity))
        else Intent(fallback).putExtra(Settings.EXTRA_APP_PACKAGE, activity.packageName)
    activity.startActivity(app)
}

private fun packageUri(context: Context) = ("package:" + context.packageName).toUri()

/** Android's own question. Only after a tap. */
private fun askToRunAsleep(activity: Activity) = open(activity,
    Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, packageUri(activity)), Settings.ACTION_APPLICATION_DETAILS_SETTINGS)

/** Above the chats, until it is answered once. Settings keeps the choice. */
@Composable
internal fun SleepOffer() {
    val activity = LocalActivity.current ?: return
    var open by remember { mutableStateOf(!preferences(activity).getBoolean("sleep_offered", false)) }
    if (!open || !heldWhileAsleep(activity)) return
    fun answered() {
        preferences(activity).edit { putBoolean("sleep_offered", true) }
        open = false
    }
    Card(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 8.dp)) {
        Column(Modifier.padding(start = 16.dp, end = 8.dp, top = 14.dp, bottom = 4.dp)) {
            Text("Get messages while the phone sleeps", fontSize = 17.sp, fontWeight = FontWeight.SemiBold)
            Text("Otherwise they may only arrive when you pick it up.", Modifier.padding(top = 4.dp, end = 8.dp),
                color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 15.sp)
            Row(Modifier.align(Alignment.End)) {
                TextButton(onClick = ::answered) { Text("Not now") }
                TextButton(onClick = { answered(); askToRunAsleep(activity) }) { Text("Allow") }
            }
        }
    }
}

@Composable
internal fun BackgroundSettings() {
    val activity = LocalActivity.current as? MainActivity ?: return
    var allowed by remember { mutableStateOf(IncomingNotifications.canNotify(activity)) }
    var fullScreen by remember { mutableStateOf(IncomingNotifications.canFullScreen(activity)) }
    val manager = requireNotNull(activity.getSystemService(NotificationManager::class.java))
    fun visible() = manager.areNotificationsEnabled() &&
        manager.getNotificationChannel(IncomingNotifications.LISTENER_CHANNEL)?.importance != NotificationManager.IMPORTANCE_NONE
    var showStatus by remember { mutableStateOf(visible()) }
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) {
        showStatus = visible()
        allowed = IncomingNotifications.canNotify(activity)
        fullScreen = IncomingNotifications.canFullScreen(activity)
    }
    if (heldWhileAsleep(activity)) Needed("Get messages while the phone sleeps") { askToRunAsleep(activity) }
    if (!allowed) Needed("Allow call notifications") {
        open(activity, if (!manager.areNotificationsEnabled())
            Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).putExtra(Settings.EXTRA_APP_PACKAGE, activity.packageName)
            else Intent(Settings.ACTION_CHANNEL_NOTIFICATION_SETTINGS)
                .putExtra(Settings.EXTRA_APP_PACKAGE, activity.packageName)
                .putExtra(Settings.EXTRA_CHANNEL_ID, IncomingNotifications.INCOMING_CHANNEL),
            Settings.ACTION_APPLICATION_DETAILS_SETTINGS)
    } else if (Build.VERSION.SDK_INT >= 34 && !fullScreen) Needed("Show calls on lock screen") {
        open(activity, Intent(Settings.ACTION_MANAGE_APP_USE_FULL_SCREEN_INTENT, packageUri(activity)),
            Settings.ACTION_APPLICATION_DETAILS_SETTINGS)
    }
    Column(Modifier.fillMaxWidth().clickable(role = Role.Button) {
        IncomingNotifications.ensureChannels(activity)
        open(activity, Intent(Settings.ACTION_CHANNEL_NOTIFICATION_SETTINGS)
            .putExtra(Settings.EXTRA_APP_PACKAGE, activity.packageName)
            .putExtra(Settings.EXTRA_CHANNEL_ID, IncomingNotifications.LISTENER_CHANNEL), Settings.ACTION_APP_NOTIFICATION_SETTINGS)
    }.padding(horizontal = 18.dp, vertical = 12.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text("Connection status", Modifier.weight(1f), fontSize = 17.sp)
            Text(if (showStatus) "Shown" else "Hidden", color = MaterialTheme.colorScheme.primary, fontSize = 15.sp)
        }
        Text("The notification “SZ Chat is running”. Messages and calls arrive with or without it.",
            Modifier.padding(top = 4.dp, end = 60.dp), color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 14.sp)
    }
    HorizontalDivider(Modifier.padding(start = 18.dp), thickness = 0.5.dp)
}

@Composable
private fun Needed(label: String, action: () -> Unit) {
    Text(label, Modifier.fillMaxWidth().clickable(role = Role.Button, onClick = action).heightIn(min = 48.dp)
        .padding(horizontal = 18.dp, vertical = 13.dp), color = MaterialTheme.colorScheme.primary, fontSize = 17.sp)
}
