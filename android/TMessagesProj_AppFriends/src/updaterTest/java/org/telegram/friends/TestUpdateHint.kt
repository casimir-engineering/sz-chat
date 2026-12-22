package org.telegram.friends

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent

// QA only. Accept the same integer as an encrypted Friends status.
class TestUpdateHint : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        Updates.hint(intent.getIntExtra("build", 0))
    }
}
