// One account for the phone (ADR 0030 § 2, § 3), settled by the home before its core starts, and again while it
// runs whenever an app with Friends is installed, updated or removed (or a guest connects after a settle some app did
// not answer): every candidate, guest-only apps (Shenzhen 3D) included, says what account it holds. The account in
// use (a chosen name, friends, conversations, linked devices) is kept over an empty one whatever their ages; between
// two in use, the one with more friends and conversations; age only breaks ties. When another app holds it, it moves
// into the home: its files are copied beside the home's folder while everything runs, and only the swap itself
// (renames) happens with the home's core closed. Every other identity is retired (put aside, never deleted). When
// every account in use was put aside earlier and the account kept now is empty (an older rule chose it), the one in
// use comes back. Nothing runs when the candidates did not change since the last complete settle, so an ordinary
// start costs one look at the package manager.

package app.shenzhen.friends.home

import android.content.Context
import android.os.Bundle
import android.os.ParcelFileDescriptor
import android.util.Log
import java.io.File
import java.io.FileOutputStream
import java.io.IOException

object Settle {
    private const val TAG = "SZFriends.Home"
    private const val PREFERENCES = "szfriends_home"
    private const val SETTLED = "settled"

    /** What the candidates looked like when the account was last settled: who, in which order, updated when. */
    private fun fingerprint(context: Context, candidates: List<FriendsHome.Candidate>): String {
        val pm = context.packageManager
        return candidates.map { it.packageName }.joinToString(";") { name ->
            val updated = try {
                pm.getPackageInfo(name, 0).lastUpdateTime
            } catch (e: Exception) {
                0L
            }
            "$name:$updated"
        }
    }

    /** The identity the last settle kept here (its Friends ID, else its key). */
    private const val KEPT = "kept"

    /** An account on the phone: `slot` "" for the one an app uses, else one it put aside. */
    private class Holder(val packageName: String, val facts: Bundle, val link: HomeLink?, val slot: String = "") {
        val createdAt: Double get() = facts.getDouble(Account.CREATED_AT, Double.MAX_VALUE)
        val used: Boolean get() = Account.used(facts)
        val activity: Int get() = facts.getInt(Account.FRIENDS, 0) + facts.getInt(Account.CONVERSATIONS, 0)
        val identity: String? get() = facts.getString(Account.FRIENDS_ID) ?: facts.getString(Account.IDENTITY)
        val lastUsed: Long get() = facts.getLong(Account.LAST_USED, 0L)
        override fun toString() =
            "${facts.getString(Account.FRIENDS_ID)} from $packageName" + (if (slot.isEmpty()) "" else " (put aside, $slot)") +
                " [${if (used) "in use" else "empty"}, $activity friends and conversations, created ${createdAt.toLong()}]"
    }

    /** Whether the account was settled, completely, for the apps installed now. */
    @JvmStatic
    fun current(context: Context): Boolean {
        val preferences = context.getSharedPreferences(PREFERENCES, Context.MODE_PRIVATE)
        return preferences.getString(SETTLED, null) == fingerprint(context, FriendsHome.candidates(context)) &&
            Account.hasIdentity(context)
    }

    /**
     * Settles the phone's account into this app, the home. `core`: this process's core, when it may be running (a
     * move then goes through [FriendsHome.Core.reopen]). Blocking (it binds to the other apps): never on the main
     * thread. Whatever fails leaves every app's account as it was, and the next start, app change or guest tries
     * again.
     */
    @JvmStatic
    @Synchronized
    fun run(context: Context, core: FriendsHome.Core? = null) {
        val candidates = FriendsHome.candidates(context)
        val others = candidates.filter { it.packageName != context.packageName }
        val preferences = context.getSharedPreferences(PREFERENCES, Context.MODE_PRIVATE)
        val fingerprint = fingerprint(context, candidates)
        val running = core?.running() == true
        // What describe answers while the core runs: read now, before it starts, never from the live store later.
        if (!running && !Account.described(context)) Account.describe(context)
        // With no identity here, another app's may be waiting to move in (the home moved away and back): always look,
        // so the core never makes a new identity while the phone holds one.
        if (preferences.getString(SETTLED, null) == fingerprint && Account.hasIdentity(context)) return
        val links = ArrayList<HomeLink>()
        try {
            val holders = ArrayList<Holder>()
            val own = Account.describe(context)
            if (own.getBoolean(Account.HAS_IDENTITY)) holders += Holder(context.packageName, own, null)
            Account.describeRetired(context).forEach { holders += Holder(context.packageName, it, null, it.getString(Account.SLOT).orEmpty()) }
            var complete = true
            for (other in others) {
                val link = HomeLink(context, other.packageName).also { links += it }
                val facts = try {
                    link.describe()
                } catch (e: IOException) {
                    Log.w(TAG, "${other.packageName} did not say what Friends account it holds: $e")
                    complete = false
                    continue
                }
                if (facts.getBoolean(Account.HAS_IDENTITY)) holders += Holder(other.packageName, facts, link)
                @Suppress("DEPRECATION")
                facts.getParcelableArrayList<Bundle>(Account.RETIRED)?.forEach {
                    holders += Holder(other.packageName, it, link, it.getString(Account.SLOT).orEmpty())
                }
            }
            val kept = choose(candidates.map { it.packageName }, holders, own, preferences.getString(KEPT, null))
            if (kept != null) {
                Log.i(TAG, "Friends account kept: $kept")
                if (kept.link != null || kept.slot.isNotEmpty()) {
                    // The person sees the account arriving, not the one it replaces.
                    if (kept.link != null) {
                        FriendsHome.notice = FriendsHome.Notice.Moving(FriendsHome.label(context, kept.packageName))
                    }
                    if (kept.link != null && running) FriendsHome.expectReconnect()
                    var moved = false
                    try {
                        take(context, kept, if (running) core else null)
                        moved = true
                    } finally {
                        if (kept.link != null) FriendsHome.moveEnded(moved)
                    }
                    Account.remember(context, kept.facts)
                }
                kept.identity?.let { preferences.edit().putString(KEPT, it).apply() }
                for (holder in holders) {
                    if (holder === kept || holder.link == null || holder.slot.isNotEmpty()) continue
                    if (kept.link === holder.link && kept.slot.isEmpty()) continue
                    try {
                        holder.link.call(Calls.RETIRE) {}
                    } catch (e: IOException) {
                        Log.w(TAG, "${holder.packageName} did not put its Friends account aside: $e")
                        complete = false
                    }
                }
            }
            if (complete) preferences.edit().putString(SETTLED, fingerprint).apply()
        } catch (e: Exception) {
            Log.w(TAG, "Friends account not settled: $e")
        } finally {
            links.forEach { it.close() }
        }
    }

    /**
     * The account the phone keeps. In use beats empty; then more friends and conversations; then the oldest; then the
     * home order. Accounts put aside come back only when every account in use now is none (the one kept would be
     * empty) and the home's account is still the one the last settle kept here (a person's Reset Friends makes a new
     * one on purpose: what was put aside before stays aside); of one identity put aside in several places, the copy
     * last written.
     */
    private fun choose(order: List<String>, holders: List<Holder>, own: Bundle, lastKept: String?): Holder? {
        val byChoice = compareBy<Holder>(
            { if (it.used) 0 else 1 }, { -it.activity }, { it.createdAt }, { order.indexOf(it.packageName) },
        )
        val current = holders.filter { it.slot.isEmpty() }
        val best = current.minWithOrNull(byChoice)
        if (best != null && best.used) return best
        val ownIdentity = if (own.getBoolean(Account.HAS_IDENTITY)) {
            own.getString(Account.FRIENDS_ID) ?: own.getString(Account.IDENTITY)
        } else {
            null
        }
        if (lastKept != null && ownIdentity != null && lastKept != ownIdentity) return best
        val inUse = current.mapNotNull { it.identity }.toSet()
        val aside = holders.filter { it.slot.isNotEmpty() && it.used && it.identity !in inUse }
            .minWithOrNull(byChoice.thenByDescending { it.lastUsed })
        return aside ?: best
    }

    /**
     * Puts `kept` in this app's folder: one this app put aside comes back by renames; another app's is copied beside
     * this app's folder first, then swapped in. `core`: this process's running core, closed only for the swap.
     */
    private fun take(context: Context, kept: Holder, core: FriendsHome.Core?) {
        fun swap(action: () -> Unit) {
            if (core == null) return action()
            var failure: Throwable? = null
            core.reopen {
                try {
                    action()
                } catch (e: Throwable) {
                    failure = e
                }
            }
            failure?.let { throw it }
        }
        val source = kept.link
        if (source == null) {
            swap { Account.restore(context, kept.slot) }
            Log.i(TAG, "Friends account put aside here earlier is back")
            return
        }
        val started = System.currentTimeMillis()
        val incoming = fetch(context, source, kept.slot)
        var ok = false
        try {
            swap { Account.place(context, incoming) }
            ok = true
            Log.i(TAG, "Friends account moved here from ${source.packageName} in ${System.currentTimeMillis() - started} ms")
        } finally {
            if (!ok) Account.discard(incoming)
            // Only the account in use is put aside at the source once it is here; one it had put aside stays so.
            if (kept.slot.isEmpty()) {
                try {
                    source.call(Calls.EXPORTED, { it.writeInt(if (ok) 1 else 0) }) {}
                } catch (e: IOException) {
                    // The source keeps its folder; it is never opened again once this home runs (it is a guest
                    // now), and the next settle finds the same identity here: nothing moves twice.
                    Log.w(TAG, "${source.packageName} did not hear the move finished: $e")
                }
            }
        }
    }

    /**
     * Copies the account `source` holds (`slot`) beside this app's folder: file by file, each one opened by the source
     * and copied by the kernel; from an app that does not know that call, its zip stream.
     */
    private fun fetch(context: Context, source: HomeLink, slot: String): Account.Incoming {
        var secrets: Map<String, ByteArray> = emptyMap()
        try {
            val listing = try {
                source.call(Calls.FILES, { it.writeString(slot) }) { reply ->
                    secrets = keys(reply)
                    val pipe = reply.readDescriptor() ?: throw IOException("no list of files")
                    ParcelFileDescriptor.AutoCloseInputStream(pipe).bufferedReader().readLines()
                }
            } catch (e: Refused) {
                if (slot.isNotEmpty()) throw e
                return source.call(Calls.EXPORT) { reply ->
                    secrets = keys(reply)
                    val folder = reply.readDescriptor() ?: throw IOException("no folder")
                    ParcelFileDescriptor.AutoCloseInputStream(folder).use { input ->
                        Account.receive(context, secrets) { Account.readFolder(input, it) }
                    }
                }
            }
            val files = listing.filter { it.isNotEmpty() }.map {
                val tab = it.indexOf('\t')
                if (tab <= 0) throw IOException("bad list of files")
                it.substring(tab + 1) to it.substring(0, tab).toLong()
            }
            return Account.receive(context, secrets) { target -> copy(source, slot, files, target) }
        } finally {
            secrets.values.forEach { it.fill(0) }
        }
    }

    private fun keys(reply: android.os.Parcel): Map<String, ByteArray> {
        val keys = reply.readBundle(Settle::class.java.classLoader) ?: Bundle()
        return keys.keySet().associateWith { keys.getByteArray(it) ?: ByteArray(0) }
    }

    /** Each file of `files` from `source` into `target`, checked against its size. */
    private fun copy(source: HomeLink, slot: String, files: List<Pair<String, Long>>, target: File) {
        val root = target.canonicalFile
        for ((name, size) in files) {
            val file = File(root, name).canonicalFile
            if (!file.path.startsWith(root.path + File.separator)) throw IOException("bad entry $name")
            file.parentFile?.mkdirs()
            val descriptor = source.call(Calls.FILE, { it.writeString(slot); it.writeString(name) }) { it.readDescriptor() }
                ?: throw IOException("$name could not be read")
            ParcelFileDescriptor.AutoCloseInputStream(descriptor).use { input ->
                FileOutputStream(file).use { output ->
                    val from = input.channel
                    val to = output.channel
                    var done = 0L
                    while (done < size) {
                        val n = to.transferFrom(from, done, size - done)
                        if (n <= 0) break
                        done += n
                    }
                    if (done != size) throw IOException("$name came short")
                    output.fd.sync()
                }
            }
        }
    }
}
