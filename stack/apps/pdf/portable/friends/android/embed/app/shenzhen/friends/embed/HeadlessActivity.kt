// A stand-in for an activity, for a Friends home whose core starts before any of its activities exists: a guest's
// bind started the process (ADR 0030 § 4). Friends' Kotlin half takes an Activity for its context (directories, the
// Keystore, notifications, Nearby's system services), which this gives from the application; what needs a real
// window (dialogs, pickers) goes to the activity in front instead (FriendsPlugin.uiActivity, PluginManager).
// Made on the main thread: an Activity's handler belongs to the thread that makes it.

package app.shenzhen.friends.embed

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.os.Bundle

internal class HeadlessActivity(base: Context) : Activity() {
    init {
        attachBaseContext(base.applicationContext)
    }

    override fun startActivity(intent: Intent) {
        applicationContext.startActivity(Intent(intent).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
    }

    override fun startActivity(intent: Intent, options: Bundle?) {
        applicationContext.startActivity(Intent(intent).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK), options)
    }
}
