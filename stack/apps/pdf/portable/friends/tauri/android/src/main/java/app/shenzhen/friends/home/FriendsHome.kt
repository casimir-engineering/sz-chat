// One Friends per phone (ADR 0030): which app on this phone is the Friends home, which are its guests.
//
// Every app with Friends declares HomeService (AndroidManifest.xml) answering ACTION_HOME, with the meta-data
// `szfriends.home` = `home` (it can run the core from that service: an app with the embedded library) or `guest` (a
// Tauri app, whose core starts only with its activity). The candidates are the installed packages answering the
// action that hold this app's signing certificate and share its test suffix. The home is the first home-capable
// candidate in the order SZ Files, ShenzhenPDF, then any other by package name; every app computes the same answer
// from the same facts, so nothing is elected. With no capable candidate a guest-only app runs its own core:
// standalone.
//
// Apps from other developers (ADR 0031) carry the published library, which has no HomeService: they are never a
// home or a candidate. Each finds the home among the apps answering ACTION_GUEST that hold one of SIGNERS, and uses
// its account only once the person allowed it there (Access, AccessActivity); with no such app on the phone it runs
// its own core, standalone.

package app.shenzhen.friends.home

import android.content.Context
import android.content.Intent
import android.content.pm.ApplicationInfo
import android.content.pm.PackageManager
import android.os.Build
import android.os.ParcelFileDescriptor

object FriendsHome {
    /** What a guest binds to, and what the apps find each other by (`<queries>`). */
    const val ACTION_HOME = "app.shenzhen.friends.action.HOME"

    /** The signature permission guarding HomeService and HomeActivity. */
    const val PERMISSION = "app.shenzhen.friends.permission.HOME"

    /**
     * What an app from another developer binds to (GuestService, ADR 0031): exported without a permission, every call
     * checked against the person's answer for that app and its signing certificate.
     */
    const val ACTION_GUEST = "app.shenzhen.friends.action.GUEST"

    /** The home's prompt for an app from another developer (AccessActivity), started for a result. */
    const val ACTION_ALLOW = "app.shenzhen.friends.action.ALLOW"

    /**
     * The SHA-256 of the certificates the apps that can be a Friends home are signed with (ADR 0030): an app from
     * another developer trusts only these with its Friends.
     */
    val SIGNERS = setOf("3CBA6BD5760EED14AE08B4C911B49AEA18A8AE17D61722554B67F9C2C12E04AD")

    /** HomeService's meta-data: `home` or `guest`. */
    const val META_ROLE = "szfriends.home"

    /**
     * Test and debuggable builds only: the base package (`com.intuition.shenzhenpdf`) put first in the order, so a
     * home can be moved between apps on a test phone without new identities. `adb shell setprop debug.szfriends.home
     * com.intuition.shenzhenpdf`; an empty value restores the order.
     */
    const val DEBUG_ORDER_PROPERTY = "debug.szfriends.home"

    /** The release packages in home order; a test build adds `.<suffix>` to one of these. */
    val ORDER = listOf("com.intuition.szfiles", "com.intuition.shenzhenpdf")

    /** Other release packages known to carry Friends, for their test suffix. */
    private val KNOWN = ORDER + listOf("com.shenzhen3d.viewer")

    sealed class Role {
        /** This app runs the core for every app with Friends on the phone. */
        object Home : Role() {
            override fun toString() = "home"
        }

        /** Another app runs it; this one speaks to it through HomeService. */
        data class Guest(val homePackage: String) : Role() {
            override fun toString() = "guest"
        }

        /** No app here can be a home: this guest-only app runs its own core, as before ADR 0030. */
        object Standalone : Role() {
            override fun toString() = "standalone"
        }
    }

    /** One app answering ACTION_HOME with this app's certificate and suffix. */
    data class Candidate(val packageName: String, val homeCapable: Boolean)

    /**
     * What an app needs from its own core, when it has one in this process (an embedded app registers it, a Tauri app
     * may): HomeService serves guests and answers a move through it.
     */
    interface Core {
        /** Starts the core if it is not running (blocking; never on the main thread) and gives it a connection. */
        fun serve(socket: ParcelFileDescriptor): Boolean

        /** In front when the app itself or any guest is. */
        fun foreground(inFront: Boolean)

        /** Whether the core runs in this process now. */
        fun running(): Boolean

        /** Stops the core for good in this process (a move or a retirement), so its folder can be read or renamed. */
        fun halt()

        /** HomeActivity was created: permissions and pickers the core asked for while no activity was there run on it. */
        fun activity(activity: androidx.activity.ComponentActivity) {}

        /**
         * The home takes another app's account while its core runs (ADR 0030 § 3): `swap` (the import) runs with the
         * store closed, then the core opens what is in the folder now and every connection reconnects. Blocking.
         */
        fun reopen(swap: () -> Unit) {
            swap()
        }
    }

    private val watchers = java.util.concurrent.CopyOnWriteArrayList<() -> Unit>()
    private var watching = false

    /**
     * Calls `changed` (on the main thread) whenever an app is installed, updated or removed while this process runs:
     * the role and the account are decided again then (ADR 0030 § 1, § 2), not only at the next start.
     */
    @Synchronized
    fun watchPackages(context: Context, changed: () -> Unit) {
        watchers += changed
        if (watching) return
        watching = true
        val filter = android.content.IntentFilter().apply {
            addAction(Intent.ACTION_PACKAGE_ADDED)
            addAction(Intent.ACTION_PACKAGE_REMOVED)
            addAction(Intent.ACTION_PACKAGE_REPLACED)
            addDataScheme("package")
        }
        val receiver = object : android.content.BroadcastReceiver() {
            override fun onReceive(context: Context?, intent: Intent?) {
                // An update sends REMOVED, ADDED and REPLACED: REPLACED alone stands for it.
                if (intent?.action != Intent.ACTION_PACKAGE_REPLACED &&
                    intent?.getBooleanExtra(Intent.EXTRA_REPLACING, false) == true
                ) return
                watchers.forEach { it() }
            }
        }
        androidx.core.content.ContextCompat.registerReceiver(
            context.applicationContext, receiver, filter, androidx.core.content.ContextCompat.RECEIVER_EXPORTED
        )
    }

    /** The application, once HomeService or the app's own Friends code has run in this process. */
    @Volatile
    var appContext: Context? = null

    /**
     * This process's core, if it has one. An embedded app's is found by name (the class is in the facade, which a
     * Tauri app does not compile), so a home started by a guest's bind finds it before anything else ran.
     */
    @Volatile
    var core: Core? = null
        get() {
            field?.let { return it }
            val found = try {
                Class.forName("app.shenzhen.friends.embed.HomeCore").getField("INSTANCE").get(null) as? Core
            } catch (e: Throwable) {
                null
            }
            if (found != null) field = found
            return found
        }

    /** The suffix a test build adds to its release package ("" for a release build or an unknown package). */
    fun suffixOf(packageName: String): String {
        for (base in KNOWN) {
            if (packageName == base) return ""
            if (packageName.startsWith("$base.")) return packageName.substring(base.length + 1)
        }
        return ""
    }

    /** The release package `packageName` is a build of (itself when unknown). */
    fun baseOf(packageName: String): String {
        val suffix = suffixOf(packageName)
        return if (suffix.isEmpty()) packageName else packageName.removeSuffix(".$suffix")
    }

    private fun debugFirst(context: Context): String? {
        val debuggable = context.applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE != 0
        if (!debuggable && suffixOf(context.packageName).isEmpty()) return null
        return try {
            val process = Runtime.getRuntime().exec(arrayOf("getprop", DEBUG_ORDER_PROPERTY))
            process.inputStream.bufferedReader().use { it.readText() }.trim().ifEmpty { null }
        } catch (e: Exception) {
            null
        }
    }

    /** Whether `other` holds this app's signing certificate. */
    internal fun sameSigner(context: Context, other: String): Boolean =
        other == context.packageName ||
            context.packageManager.checkSignatures(context.packageName, other) == PackageManager.SIGNATURE_MATCH

    /** Whether the app calling over Binder (`uid`) holds this app's signing certificate. */
    internal fun trusted(context: Context, uid: Int): Boolean {
        if (uid == android.os.Process.myUid()) return true
        val pm = context.packageManager
        if (Build.VERSION.SDK_INT >= 28) {
            val mine = try {
                pm.getPackageInfo(context.packageName, PackageManager.GET_SIGNING_CERTIFICATES).signingInfo
                    ?.apkContentsSigners?.map { it.toByteArray() }.orEmpty()
            } catch (e: Exception) {
                emptyList()
            }
            if (mine.isEmpty()) return false
            val packages = pm.getPackagesForUid(uid) ?: return false
            return packages.isNotEmpty() && packages.all { name ->
                mine.all { cert -> pm.hasSigningCertificate(name, cert, PackageManager.CERT_INPUT_RAW_X509) }
            }
        }
        return pm.checkSignatures(android.os.Process.myUid(), uid) == PackageManager.SIGNATURE_MATCH
    }

    private fun ownCapable(context: Context): Boolean = try {
        val info = context.packageManager.getServiceInfo(
            android.content.ComponentName(context, HomeService::class.java), PackageManager.GET_META_DATA
        )
        info.metaData?.getString(META_ROLE) != "guest"
    } catch (e: Exception) {
        false
    }

    /** Every candidate on the phone, this app included, in home order. */
    fun candidates(context: Context): List<Candidate> {
        val pm = context.packageManager
        val suffix = suffixOf(context.packageName)
        val found = LinkedHashMap<String, Candidate>()
        found[context.packageName] = Candidate(context.packageName, ownCapable(context))
        val services = try {
            @Suppress("DEPRECATION")
            pm.queryIntentServices(Intent(ACTION_HOME), PackageManager.GET_META_DATA)
        } catch (e: Exception) {
            emptyList()
        }
        for (resolved in services) {
            val info = resolved.serviceInfo ?: continue
            val name = info.packageName
            if (name == context.packageName || name in found) continue
            if (suffixOf(name) != suffix || !sameSigner(context, name)) continue
            found[name] = Candidate(name, info.metaData?.getString(META_ROLE) != "guest")
        }
        val first = debugFirst(context)
        fun rank(name: String): Int {
            val base = baseOf(name)
            if (first != null && base == first) return -1
            val i = ORDER.indexOf(base)
            return if (i >= 0) i else ORDER.size
        }
        return found.values.sortedWith(compareBy<Candidate>({ rank(it.packageName) }, { it.packageName }))
    }

    /**
     * Whether this app is from another developer (ADR 0031): it carries the published library, which declares no
     * HomeService, so it is never a home and joins one only with the person's leave.
     */
    fun thirdParty(context: Context): Boolean {
        thirdParty?.let { return it }
        val found = try {
            context.packageManager.getServiceInfo(android.content.ComponentName(context, HomeService::class.java), 0)
            false
        } catch (e: PackageManager.NameNotFoundException) {
            true
        }
        thirdParty = found
        return found
    }

    @Volatile
    private var thirdParty: Boolean? = null

    /** The SHA-256 of `packageName`'s signing certificates, upper-case hex, sorted and joined by `,`; null if unknown. */
    fun signer(context: Context, packageName: String): String? = try {
        val info = context.packageManager.getPackageInfo(packageName, PackageManager.GET_SIGNING_CERTIFICATES)
        val current = info.signingInfo?.apkContentsSigners.orEmpty()
        if (current.isEmpty()) null else current.map { sha256(it.toByteArray()) }.sorted().joinToString(",")
    } catch (e: Exception) {
        null
    }

    private fun sha256(bytes: ByteArray): String =
        java.security.MessageDigest.getInstance("SHA-256").digest(bytes).joinToString("") { "%02X".format(it) }

    /**
     * For an app from another developer: the homes it may ask, in home order. Apps answering ACTION_GUEST, signed
     * with one of SIGNERS and able to be a home; the one each names as the home (GuestService's status) is the one
     * used.
     */
    fun guestHomes(context: Context): List<String> {
        val pm = context.packageManager
        val services = try {
            @Suppress("DEPRECATION")
            pm.queryIntentServices(Intent(ACTION_GUEST), PackageManager.GET_META_DATA)
        } catch (e: Exception) {
            emptyList()
        }
        val found = services.mapNotNull { it.serviceInfo }
            .filter { it.packageName != context.packageName && it.metaData?.getString(META_ROLE) != "guest" }
            .map { it.packageName }.distinct()
            .filter { name -> signer(context, name)?.split(",")?.all { it in SIGNERS } == true }
        val first = debugFirst(context)
        fun rank(name: String): Int {
            val base = baseOf(name)
            if (first != null && base == first) return -2
            if (name != base) return ORDER.size + 1 // test builds after release builds
            val i = ORDER.indexOf(base)
            return if (i >= 0) i else ORDER.size
        }
        return found.sortedWith(compareBy<String>({ rank(it) }, { it }))
    }

    /** Opt-in for an app with a strictly local identity. No account import, guest
     * IPC, external logging, public Downloads, or notification content in this mode.
     * The embedding app must omit home services, as in the published AAR. */
    @Volatile private var isolatedMode: Boolean? = null

    fun isolated(context: Context): Boolean {
        isolatedMode?.let { return it }
        val value = try {
            @Suppress("DEPRECATION")
            context.packageManager.getApplicationInfo(context.packageName, PackageManager.GET_META_DATA)
                .metaData?.getBoolean("app.shenzhen.friends.ISOLATED", false) == true
        } catch (_: Exception) {
            true // Never use a different app's account if the embedding policy cannot be read.
        }
        isolatedMode = value
        return value
    }

    /** This app's role now (ADR 0030 § 1). Reads the package manager: not for every frame. */
    fun role(context: Context): Role {
        if (isolated(context)) return Role.Standalone
        if (thirdParty(context)) {
            val home = guestHomes(context).firstOrNull() ?: return Role.Standalone
            return Role.Guest(home)
        }
        val home = candidates(context).firstOrNull { it.homeCapable } ?: return Role.Standalone
        return if (home.packageName == context.packageName) Role.Home else Role.Guest(home.packageName)
    }

    /**
     * The release apps with Friends installed here (enabled), signed like this one, that cannot share this phone's
     * account yet (a version from before ADR 0030: no HomeService). One of them may hold the person's account, which the home
     * cannot see until it is updated. Their names, as people see them.
     */
    fun outdated(context: Context): List<String> {
        if (thirdParty(context)) return emptyList()
        val suffix = suffixOf(context.packageName)
        val answering = candidates(context).map { it.packageName }.toSet()
        return KNOWN.map { if (suffix.isEmpty()) it else "$it.$suffix" }
            .filter { it != context.packageName && it !in answering }
            .filter { name ->
                try {
                    @Suppress("DEPRECATION")
                    val info = context.packageManager.getPackageInfo(name, PackageManager.GET_SERVICES)
                    info.applicationInfo?.enabled != false && sameSigner(context, name) &&
                        info.services.orEmpty().none { it.name == HomeService::class.java.name }
                } catch (e: Exception) {
                    false
                }
            }
            .map { label(context, it) }
    }

    /** What the Friends panel shows over itself while the account cannot be used here. */
    sealed class Notice {
        /** The account is being brought over from the app named `from`. */
        data class Moving(val from: String) : Notice()

        /** No account here, and the apps named `apps` need an update before theirs can be used here. */
        data class Outdated(val apps: List<String>) : Notice()

        /** An app from another developer: the home (`home`) is asking the person whether this app may use Friends. */
        data class Asking(val home: String) : Notice()

        /**
         * An app from another developer may not use the account the home (`home`) keeps: the person refused
         * (`refused`), or closed the question without answering. Friends is off in this app until they allow it.
         */
        data class NotAllowed(val home: String, val refused: Boolean) : Notice()
    }

    private val noticeListeners = java.util.concurrent.CopyOnWriteArrayList<(Notice?) -> Unit>()

    @Volatile
    var notice: Notice? = null
        set(value) {
            if (field == value) return
            field = value
            noticeListeners.forEach { it(value) }
        }

    @Volatile
    private var clearOnReconnect = false

    /**
     * An account moves in while the home's core runs: the panel's page shows the old account until its connection is
     * back with the new one, so a Moving notice set now stays until then ([reconnected]), not only until the move
     * ends. Call before the move.
     */
    fun expectReconnect() {
        welcomedSince = false
        clearOnReconnect = true
    }

    /** The move is over: the notice goes now (it failed: `moved` false), or on reconnection, ten seconds at most. */
    fun moveEnded(moved: Boolean) {
        if (!moved || !clearOnReconnect) {
            clearOnReconnect = false
            notice = null
            return
        }
        android.os.Handler(android.os.Looper.getMainLooper()).postDelayed({
            if (clearOnReconnect) {
                clearOnReconnect = false
                notice = null
            }
        }, 10_000)
    }

    @Volatile
    private var welcomedSince = false

    /** The app's own Friends connection said hello again (to the core with the moved account). */
    fun welcomed() {
        if (clearOnReconnect) welcomedSince = true
    }

    /** The app's own Friends connection has the account's state again (its first snapshot after a welcome). */
    fun reconnected() {
        if (!clearOnReconnect || !welcomedSince) return
        clearOnReconnect = false
        // Time for the page to draw what it was just sent.
        android.os.Handler(android.os.Looper.getMainLooper()).postDelayed({ notice = null }, 400)
    }

    /** Calls `listener` with the notice now and whenever it changes (on any thread); the returned function stops it. */
    fun watchNotice(listener: (Notice?) -> Unit): () -> Unit {
        noticeListeners += listener
        listener(notice)
        return { noticeListeners -= listener }
    }

    /** The name people see for `packageName` (its launcher label). */
    fun label(context: Context, packageName: String): String = try {
        val pm = context.packageManager
        pm.getApplicationLabel(pm.getApplicationInfo(packageName, 0)).toString()
    } catch (e: Exception) {
        packageName
    }
}
