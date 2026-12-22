// A Tauri app's side of one Friends per phone (ADR 0030 § 5), for the plugin's Rust (src/link/guest.rs) through
// FriendsPlugin's home commands. Shenzhen 3D is guest-only: as a guest its link speaks to the home's core over the
// descriptor HomeClient.connect gives, handed to Rust, which owns it from then on; files cross through the home
// (stage, uri, open). As a standalone app it runs its own core, and registers it as this process's FriendsHome.core,
// so a home that takes its account stops it first (halt).
//
// Nothing here names Tauri: the commands that call it are in FriendsPlugin.kt.

package app.shenzhen.friends.home

import android.content.Context
import android.os.ParcelFileDescriptor
import android.provider.OpenableColumns
import java.io.File
import java.io.InputStream

object TauriGuest {
    private var client: HomeClient? = null

    /** The client for the current home, made again when the home changed (an app installed or removed). */
    @Synchronized
    private fun client(context: Context): HomeClient? {
        val home = (FriendsHome.role(context) as? FriendsHome.Role.Guest)?.homePackage
        val current = client
        if (current != null && current.homePackage == home) return current
        current?.close()
        client = if (home == null) null else HomeClient(context)
        return client
    }

    /** Where `home` keeps its Friends folder: its no-backup directory, as every app with Friends does. */
    private fun homeFriends(context: Context, home: String): String? = try {
        File(context.packageManager.getApplicationInfo(home, 0).dataDir, "no_backup/Friends").absolutePath
    } catch (e: Exception) {
        null
    }

    /** This app's role now: "guest" with the home's package and Friends folder, "standalone" or "home". */
    fun role(context: Context): Map<String, String> {
        return when (val role = FriendsHome.role(context)) {
            is FriendsHome.Role.Guest -> listOfNotNull(
                "role" to "guest",
                "home" to role.homePackage,
                homeFriends(context, role.homePackage)?.let { "homeFriends" to it },
            ).toMap()
            else -> mapOf("role" to role.toString())
        }
    }

    /**
     * A new connection to the home's core, its descriptor detached for Rust to own; the home's package and Friends
     * folder. Blocks on the home: never on the main thread.
     */
    fun connect(context: Context): Map<String, Any> {
        val client = client(context) ?: return mapOf("error" to "no Friends home on this phone")
        val home = client.homePackage ?: return mapOf("error" to "no Friends home on this phone")
        val answer = HashMap<String, Any>()
        answer["home"] = home
        // The home's own word for its no-backup folder (Account.BASE), else where every app keeps it.
        val described = try {
            client.describe().getString(Account.BASE)?.let { File(it, "Friends").absolutePath }
        } catch (e: Exception) {
            null
        }
        (described ?: homeFriends(context, home))?.let { answer["homeFriends"] = it }
        val socket: ParcelFileDescriptor? = try {
            client.connect()
        } catch (e: Exception) {
            null
        }
        if (socket == null) answer["error"] = "the home did not answer" else answer["fd"] = socket.detachFd()
        return answer
    }

    fun foreground(context: Context, inFront: Boolean) {
        client(context)?.foreground(inFront)
    }

    /** A path the home's core can send for `path`; null when it could not be staged. */
    fun stage(context: Context, path: String): String? = try {
        client(context)?.stage(path)
    } catch (e: Exception) {
        null
    }

    /**
     * A copy in `folder` of a file in the home's folder: a received file (through the URI the home grants) or, with
     * `inFriends`, a picture or a preview in its Friends folder (read only). Its path, or null.
     */
    fun fetch(context: Context, path: String, folder: String, inFriends: Boolean): String? {
        val client = client(context) ?: return null
        return try {
            var name = File(path).name
            val input: InputStream? = if (inFriends) {
                client.open(path)?.let { ParcelFileDescriptor.AutoCloseInputStream(it) }
            } else {
                val uri = client.uri(path)
                context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use {
                    if (it.moveToFirst() && !it.isNull(0)) name = it.getString(0)
                }
                context.contentResolver.openInputStream(uri)
            }
            input ?: return null
            name = name.replace('/', '_').trimStart('.').ifEmpty { "file" }
            val copy = File(folder, name)
            input.use { from -> copy.outputStream().use { from.copyTo(it) } }
            copy.absolutePath
        } catch (e: Exception) {
            null
        }
    }

    /** What stops this app's own core: Rust's channel, called synchronously (`install_stop_hook`). */
    @Volatile
    private var stopper: (() -> Unit)? = null

    @Volatile
    private var watching = false

    /**
     * This app's own core runs (standalone). It stops, and the app becomes a guest, as soon as a home is on the phone:
     * now (the role read before may have failed), when one is installed while this app runs, or when the home takes
     * its account ([FriendsHome.Core.halt]), whichever comes first. The home's settle then takes this app's account,
     * if it is the oldest, from its folder.
     */
    fun standalone(context: Context, stop: () -> Unit) {
        stopper = stop
        if (FriendsHome.core == null) FriendsHome.core = TauriCore
        val app = context.applicationContext
        if (!watching) {
            watching = true
            FriendsHome.watchPackages(app) { Thread({ guestIfHomed(app) }, "szfriends-home").start() }
        }
        Thread({ guestIfHomed(app) }, "szfriends-home").start()
    }

    private fun guestIfHomed(context: Context) {
        if (stopper == null) return
        val role = FriendsHome.role(context) as? FriendsHome.Role.Guest ?: return
        android.util.Log.i("SZFriends.Home", "the Friends home on this phone is ${role.homePackage}: Friends here is its guest from now on")
        stopCore()
    }

    /**
     * Stops this app's core for good in this process, if it runs; returns once its store is closed. HomeService calls
     * it (through FriendsHome.core.halt) before it exports or retires this app's Friends folder.
     */
    @Synchronized
    fun stopCore(): Boolean {
        val stop = stopper ?: return false
        stopper = null
        stop()
        return true
    }

    /** A Tauri app's core as HomeService sees it: never a home's, only stopped for a move or a retirement. */
    private object TauriCore : FriendsHome.Core {
        override fun serve(socket: ParcelFileDescriptor): Boolean {
            socket.close()
            return false
        }

        override fun foreground(inFront: Boolean) {}

        override fun running(): Boolean = stopper != null

        override fun halt() {
            stopCore()
        }
    }
}
