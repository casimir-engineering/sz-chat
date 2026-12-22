// The home's own transparent activity (ADR 0030 § 4): when the home's Kotlin half needs an activity (a permission
// dialog, a picker) and only a guest is in front, the guest starts this one, which the home's core then uses; it
// closes once nothing waits on it.

package app.shenzhen.friends.home

import android.os.Bundle
import androidx.activity.ComponentActivity

class HomeActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        FriendsHome.appContext = applicationContext
        val core = FriendsHome.core
        if (core == null) {
            finish()
            return
        }
        core.activity(this)
    }
}
