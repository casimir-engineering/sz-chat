// This app's core as the phone's Friends home sees it (ADR 0030): HomeService finds this object by name
// (FriendsHome.core), so a home started by a guest's bind, with no activity and before the app's own code ran,
// still starts its core and serves the guest. The app's own start (SZFriends.start) comes through here too, so the
// account is settled before the core first opens it; and while the core runs, an app with Friends installed, updated
// or removed settles it again (or, when another app is the home now, stops this core), as does a guest connecting
// after a settle some app did not answer.

package app.shenzhen.friends.embed

import android.content.Context
import android.util.Log
import androidx.activity.ComponentActivity
import app.shenzhen.friends.home.Account
import app.shenzhen.friends.home.FriendsHome
import app.shenzhen.friends.home.HomeService
import app.shenzhen.friends.home.Settle
import org.json.JSONObject
import java.util.concurrent.Executors

object HomeCore : FriendsHome.Core {
    private const val TAG = "SZFriends.Home"
    private const val PREFERENCES = "szfriends_home"
    private const val CONFIG = "config"

    private val lock = Any()
    private var settled = false
    private var watching = false

    /** Where an app change's settle runs: one at a time, off the main thread. */
    private val worker = Executors.newSingleThreadExecutor { Thread(it, "szfriends-settle") }

    /** The core was started (the app's start, or a boot for a guest) in this process. */
    @Volatile
    private var located = false

    /** The core was stopped for good in this process: its account moved to another app or was put aside. */
    @Volatile
    var halted = false
        private set

    internal fun context(): Context =
        FriendsHome.appContext ?: throw IllegalStateException("Friends has no context in this process yet")

    /** What the app last said about itself (SZFriends.Config), for a start without it. */
    internal fun saveConfig(context: Context, json: String) {
        context.getSharedPreferences(PREFERENCES, Context.MODE_PRIVATE).edit().putString(CONFIG, json).apply()
    }

    private fun savedConfig(context: Context): String =
        context.getSharedPreferences(PREFERENCES, Context.MODE_PRIVATE).getString(CONFIG, null)
            ?: JSONObject().put("appName", FriendsHome.label(context, context.packageName)).put("linkScheme", "")
                .toString()

    private fun loadLibrary() {
        if (!SZFriends.loaded) {
            System.loadLibrary("szfriends_android")
            SZFriends.loaded = true
        }
    }

    /** Before this process's core first opens the account: the phone's one account, settled here when home. */
    private fun settle(context: Context) {
        if (settled) return
        settled = true
        if (FriendsHome.role(context) == FriendsHome.Role.Home) {
            PluginManagerHooks.install()
            Settle.run(context)
        }
    }

    private const val START_ANYWAY = "startWithoutOutdated"

    /**
     * Whether this home must wait before its core starts: it holds no account, and an app with Friends on the phone
     * is a version that cannot hand its account over (from before ADR 0030), so it may hold the person's account; a
     * core started now would make a new, empty one beside it. The panel says which app to update
     * (FriendsHome.Notice.Outdated), and the person may start here anyway ([startAnyway]). Settled again next time.
     */
    private fun held(context: Context): Boolean {
        if (Account.hasIdentity(context)) return false
        if (context.getSharedPreferences(PREFERENCES, Context.MODE_PRIVATE).getBoolean(START_ANYWAY, false)) return false
        val outdated = FriendsHome.outdated(context)
        if (outdated.isEmpty()) return false
        Log.i(TAG, "Friends waits: no account here, and ${outdated.joinToString()} cannot share theirs yet")
        FriendsHome.notice = FriendsHome.Notice.Outdated(outdated)
        settled = false
        return true
    }

    /** The person chose to start Friends here without waiting for the apps the panel named. */
    internal fun startAnyway(context: Context) {
        context.getSharedPreferences(PREFERENCES, Context.MODE_PRIVATE).edit().putBoolean(START_ANYWAY, true).apply()
    }

    /** The app's own start, in this process (home or standalone). Blocking: on a worker thread. */
    internal fun startOwn(config: String, bridge: Bridge): Boolean = synchronized(lock) {
        if (halted) return false
        val context = context()
        settle(context)
        if (held(context)) return false
        if (FriendsHome.notice is FriendsHome.Notice.Outdated) FriendsHome.notice = null
        loadLibrary()
        val started = SZFriendsNative.start(config, bridge)
        if (started) {
            located = true
            watch(context)
        }
        started
    }

    /** From the core's start on: apps installed, updated or removed are looked at while it runs. */
    private fun watch(context: Context) {
        // An isolated host is always standalone. Other package updates must not halt its core.
        if (watching || FriendsHome.isolated(context)) return
        watching = true
        FriendsHome.watchPackages(context) { worker.execute { packagesChanged() } }
    }

    /**
     * An app with Friends may have come, changed or gone: still the home, the account is settled again (an app
     * updated to one that answers may hold an older account, or one to put aside); no longer the home, this core
     * stops and the new home takes the account at its start.
     */
    private fun packagesChanged() {
        val context = FriendsHome.appContext ?: return
        if (halted || !located) return
        if (FriendsHome.role(context) == FriendsHome.Role.Home) {
            resettle(context)
        } else {
            Log.i(TAG, "another app on this phone is the Friends home now: Friends stops here")
            halt()
        }
    }

    private fun resettle(context: Context) {
        synchronized(lock) {
            if (halted || FriendsHome.role(context) != FriendsHome.Role.Home) return
            Settle.run(context, this)
        }
    }

    override fun serve(socket: android.os.ParcelFileDescriptor): Boolean {
        synchronized(lock) {
            if (halted) return false
            if (!located) {
                val context = context()
                settle(context)
                if (held(context)) return false
                loadLibrary()
                if (!SZFriendsNative.boot(savedConfig(context), SZFriends.bridge(context))) return false
                located = true
                SZFriendsNative.foreground(HomeService.Presence.inFront())
                Log.i(TAG, "Friends started for another app on this phone")
                watch(context)
            } else if (!Settle.current(context())) {
                // The last settle missed an app (it did not answer, or was not running where the system blocks
                // starting it): a guest connecting is a chance it answers now.
                worker.execute { resettle(context()) }
            }
        }
        return SZFriendsNative.serve(socket.detachFd())
    }

    override fun foreground(inFront: Boolean) {
        if (located && !halted) SZFriendsNative.foreground(inFront)
    }

    override fun running(): Boolean = located && !halted

    override fun reopen(swap: () -> Unit) {
        synchronized(lock) {
            if (!located || halted) return swap()
            SZFriendsNative.reopen(Runnable { swap() })
        }
    }

    override fun halt() {
        synchronized(lock) {
            if (halted) return
            halted = true
            if (located) SZFriendsNative.halt()
        }
        SZFriends.halted()
    }

    override fun activity(activity: ComponentActivity) {
        SZFriends.attachHomeActivity(activity)
    }
}

/** The shim's launches, when no activity of this home is there: the guest in front opens HomeActivity. */
internal object PluginManagerHooks {
    fun install() {
        app.tauri.plugin.PluginManager.needActivity = { HomeService.Presence.askForActivity() }
    }
}
