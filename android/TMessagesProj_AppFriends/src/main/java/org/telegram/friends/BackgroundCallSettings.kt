package org.telegram.friends

import android.app.Activity
import android.app.NotificationManager
import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import androidx.core.net.toUri
import android.os.Build
import android.provider.Settings
import androidx.activity.compose.LocalActivity
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect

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

/** The page where the phone's maker has its switch for starting by itself, called Autostart on a Xiaomi. */
private fun openStart(activity: Activity) = open(activity,
    Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, packageUri(activity)), Settings.ACTION_APPLICATION_DETAILS_SETTINGS)

private fun startHint() = if (Quiet.maker == "Xiaomi") "Turn on Autostart on the next page."
    else "Look for Autostart or App launch in your phone’s settings, and turn it on for SZ Chat."

private fun showsConnection(context: Context) = context.getSystemService(NotificationManager::class.java)?.let {
    it.areNotificationsEnabled() &&
        it.getNotificationChannel(IncomingNotifications.LISTENER_CHANNEL)?.importance != NotificationManager.IMPORTANCE_NONE
} == true

private fun openConnection(activity: Activity) {
    IncomingNotifications.ensureChannels(activity)
    open(activity, Intent(Settings.ACTION_CHANNEL_NOTIFICATION_SETTINGS)
        .putExtra(Settings.EXTRA_APP_PACKAGE, activity.packageName)
        .putExtra(Settings.EXTRA_CHANNEL_ID, IncomingNotifications.LISTENER_CHANNEL), Settings.ACTION_APP_NOTIFICATION_SETTINGS)
}

/** Right after "Stay connected" was chosen. */
@Composable
private fun HideConnection(close: () -> Unit) {
    val activity = LocalActivity.current ?: return
    AlertDialog(onDismissRequest = close,
        title = { Text("SZ Chat stays connected") },
        text = { Text("Your phone shows a notification for this. You can hide it: turn off “Connection status” on the next page. " +
            "Messages and calls still reach you.") },
        confirmButton = { TextButton(onClick = { close(); openConnection(activity) }) { Text("Hide it") } },
        dismissButton = { TextButton(onClick = close) { Text("Keep it") } })
}

@Composable
internal fun BackgroundSettings() {
    val activity = LocalActivity.current as? MainActivity ?: return
    var allowed by remember { mutableStateOf(IncomingNotifications.canNotify(activity)) }
    var fullScreen by remember { mutableStateOf(IncomingNotifications.canFullScreen(activity)) }
    val manager = requireNotNull(activity.getSystemService(NotificationManager::class.java))
    var showStatus by remember { mutableStateOf(showsConnection(activity)) }
    var hide by rememberSaveable { mutableStateOf(false) }
    if (hide) HideConnection { hide = false }
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) {
        showStatus = showsConnection(activity)
        allowed = IncomingNotifications.canNotify(activity)
        fullScreen = IncomingNotifications.canFullScreen(activity)
    }
    var restricted by remember { mutableStateOf(!Quiet.exempt(activity)) }
    var autostart by remember { mutableStateOf(Quiet.autostart(activity)) }
    val possible = remember { Quiet.possible(activity) && Quiet.proven(activity) }
    var always by remember { mutableStateOf(Quiet.always(activity)) }
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) {
        restricted = !Quiet.exempt(activity)
        autostart = Quiet.autostart(activity)
    }
    // Only where messages did not come by themselves: nobody has to change anything on a phone where they do.
    val held = remember { Quiet.held(activity) }
    if (held && restricted) Needed("Let SZ Chat run in the background", if (possible)
        "Messages and calls then reach you more reliably while the phone sleeps."
        else "Otherwise messages may only arrive when you pick the phone up.") { askToRunAsleep(activity) }
    if (held && Quiet.maker != null && autostart != true) Needed("Allow SZ Chat to start by itself",
        "Your phone may otherwise hold messages and calls back until you open SZ Chat. " + startHint()) { openStart(activity) }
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
    Preference("Stay connected in the background", always,
        "Messages and calls then reach you right away even when your phone can’t reach Google. Uses more battery. " +
            "Your phone shows a notification for this, which you can hide.") {
        BackgroundCalls.stay(activity, it)
        always = it
        hide = it && showStatus
    }
    if (always) Column(Modifier.fillMaxWidth().clickable(role = Role.Button) { openConnection(activity) }.padding(horizontal = 18.dp, vertical = 12.dp)) {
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
private fun Needed(label: String, note: String = "", action: () -> Unit) {
    Column(Modifier.fillMaxWidth().clickable(role = Role.Button, onClick = action).heightIn(min = 48.dp)
        .padding(horizontal = 18.dp, vertical = 13.dp)) {
        Text(label, color = MaterialTheme.colorScheme.primary, fontSize = 17.sp)
        if (note.isNotBlank()) Text(note, Modifier.padding(top = 2.dp, end = 60.dp),
            color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 14.sp)
    }
}
