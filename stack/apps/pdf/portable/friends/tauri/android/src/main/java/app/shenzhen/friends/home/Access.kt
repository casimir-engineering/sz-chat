// The home's record of which apps from other developers may use the phone's Friends account (ADR 0031), and their
// live connections. An answer belongs to a package and its signing certificate: an app reinstalled with another
// certificate is asked again. Apps signed like this one (the apps of ADR 0030) are always allowed and never listed.

package app.shenzhen.friends.home

import android.content.Context
import android.os.ParcelFileDescriptor
import android.system.Os
import android.system.OsConstants
import android.util.Log
import org.json.JSONObject
import java.util.concurrent.CopyOnWriteArrayList

object Access {
    private const val TAG = "SZFriends.Access"
    private const val PREFERENCES = "szfriends_access"

    enum class Decision(val word: String) {
        ALLOWED("allowed"), REFUSED("refused"), UNKNOWN("unknown");
    }

    /** One app's answer: its package, certificate (FriendsHome.signer), name when it was asked, and when. */
    data class Entry(val packageName: String, val signer: String, val label: String, val decision: Decision, val at: Long)

    private fun preferences(context: Context) =
        context.applicationContext.getSharedPreferences(PREFERENCES, Context.MODE_PRIVATE)

    /** Every recorded answer, newest first. */
    fun entries(context: Context): List<Entry> = preferences(context).all.mapNotNull { (name, value) ->
        val json = runCatching { JSONObject(value as? String ?: return@mapNotNull null) }.getOrNull() ?: return@mapNotNull null
        val decision = Decision.entries.firstOrNull { it.word == json.optString("decision") } ?: return@mapNotNull null
        Entry(name, json.optString("signer"), json.optString("label", name), decision, json.optLong("at"))
    }.sortedByDescending { it.at }

    /** The person's answer for `packageName` as it is signed now. */
    fun decision(context: Context, packageName: String): Decision {
        if (FriendsHome.sameSigner(context, packageName)) return Decision.ALLOWED
        val signer = FriendsHome.signer(context, packageName) ?: return Decision.UNKNOWN
        val entry = entries(context).firstOrNull { it.packageName == packageName } ?: return Decision.UNKNOWN
        return if (entry.signer == signer) entry.decision else Decision.UNKNOWN
    }

    /** The answer for the app calling over Binder: one package per uid, else refused. */
    fun decision(context: Context, uid: Int): Decision {
        if (uid == android.os.Process.myUid()) return Decision.ALLOWED
        val packages = context.packageManager.getPackagesForUid(uid).orEmpty()
        if (packages.size != 1) return if (packages.isNotEmpty() && FriendsHome.trusted(context, uid)) Decision.ALLOWED else Decision.REFUSED
        return decision(context, packages[0])
    }

    /** Records the person's answer for `packageName` as it is signed now. */
    fun set(context: Context, packageName: String, decision: Decision) {
        // From Settings this app may not see the other (Android shows an app only to those it came to): the
        // certificate and name it was asked with then stand.
        val known = entries(context).firstOrNull { it.packageName == packageName }
        val signer = FriendsHome.signer(context, packageName) ?: known?.signer ?: return
        val label = FriendsHome.label(context, packageName).takeIf { it != packageName } ?: known?.label ?: packageName
        val json = JSONObject().put("signer", signer).put("label", label)
            .put("decision", decision.word).put("at", System.currentTimeMillis())
        preferences(context).edit().putString(packageName, json.toString()).apply()
        Log.i(TAG, "$packageName ($signer): ${decision.word}")
        if (decision != Decision.ALLOWED) closeConnections(context, packageName)
        listeners.forEach { it() }
    }

    private val listeners = CopyOnWriteArrayList<() -> Unit>()

    /** Calls `changed` whenever an answer changes; the returned function stops it. */
    fun watch(changed: () -> Unit): () -> Unit {
        listeners += changed
        return { listeners -= changed }
    }

    // --- Live connections ----------------------------------------------------------------------------------------

    private class Live(val packageName: String, val socket: ParcelFileDescriptor)

    private val live = CopyOnWriteArrayList<Live>()

    /** A guest's connection from `packageName`: the home's end of it, shut when access is removed. */
    internal fun opened(packageName: String, socket: ParcelFileDescriptor) {
        live += Live(packageName, socket)
    }

    internal fun closed(socket: ParcelFileDescriptor) {
        live.removeAll { it.socket === socket }
    }

    private fun closeConnections(context: Context, packageName: String) {
        for (connection in live.filter { it.packageName == packageName }) {
            try {
                Os.shutdown(connection.socket.fileDescriptor, OsConstants.SHUT_RDWR)
            } catch (e: Exception) {
            }
            live.remove(connection)
        }
    }
}
