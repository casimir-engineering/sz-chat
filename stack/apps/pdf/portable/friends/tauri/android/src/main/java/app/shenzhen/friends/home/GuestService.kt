// What the phone's Friends home answers an app from another developer (ADR 0031). Exported without a permission:
// any app can bind, and every call checks the person's answer for the calling app (Access). Only the calls a guest
// needs exist here (no account moves, no keys), and each is narrower than HomeService's for the apps of ADR 0030:
//
// - status: the person's answer for this app, and which app is the home; asked before anything else;
// - connect: a connection to the core through a filter (Filter below): the account's own settings (joining
//   devices, removing them, Reset, deleting history everywhere, the received folder, shared folders) stay in the
//   home, and a file path the app names must be one it handed over (stage) or one the core showed it;
// - stage: always a copy of the file the app opened, never a path the home reads itself (the home may read far more
//   of the phone than the app);
// - uri, open: only files the core showed this app (received files), and pictures and the animal set;
// - foreground, activity: as for any guest; the home's activity comes as a PendingIntent of its own.
// Removing an app's access in Settings shuts its connections at once.

package app.shenzhen.friends.home

import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.os.Binder
import android.os.Bundle
import android.os.IBinder
import android.os.Parcel
import android.os.ParcelFileDescriptor
import android.system.Os
import android.system.OsConstants
import android.util.Log
import androidx.core.content.FileProvider
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.util.UUID

class GuestService : Service() {
    override fun onCreate() {
        super.onCreate()
        FriendsHome.appContext = applicationContext
    }

    override fun onBind(intent: Intent?): IBinder? =
        if (intent?.action == FriendsHome.ACTION_GUEST) GuestCalls(applicationContext) else null

    private class GuestCalls(private val context: Context) : Binder() {
        override fun onTransact(code: Int, data: Parcel, reply: Parcel?, flags: Int): Boolean {
            val c = Calls
            val known = code == c.STATUS || code == c.DESCRIBE || code == c.CONNECT || code == c.FOREGROUND ||
                code == c.STAGE || code == c.URI || code == c.ACTIVITY || code == c.OPEN
            if (!known) return super.onTransact(code, data, reply, flags)
            data.enforceInterface(c.DESCRIPTOR)
            val caller = Binder.getCallingUid()
            val out = reply ?: return true
            try {
                if (code == c.STATUS) {
                    out.writeNoException()
                    out.writeBundle(status(caller))
                    return true
                }
                val app = callerPackage(caller)
                if (app == null || Access.decision(context, caller) != Access.Decision.ALLOWED) {
                    out.writeException(SecurityException("not allowed to use Friends here"))
                    return true
                }
                answer(code, data, out, app)
            } catch (e: Exception) {
                Log.w(TAG, "call $code: $e")
                out.setDataPosition(0)
                out.setDataSize(0)
                out.writeException(e as? RuntimeException ?: IllegalStateException(e.message ?: e.toString()))
            }
            return true
        }

        private fun callerPackage(uid: Int): String? = context.packageManager.getPackagesForUid(uid)?.singleOrNull()

        private fun status(uid: Int): Bundle {
            val out = Bundle()
            out.putString("decision", Access.decision(context, uid).word)
            val home = when (val role = FriendsHome.role(context)) {
                FriendsHome.Role.Home -> context.packageName
                is FriendsHome.Role.Guest -> role.homePackage
                FriendsHome.Role.Standalone -> null
            }
            out.putString("home", home)
            out.putString("label", home?.let { FriendsHome.label(context, it) })
            return out
        }

        private fun answer(code: Int, data: Parcel, reply: Parcel, app: String) {
            val c = Calls
            when (code) {
                c.DESCRIBE -> {
                    // Only where the home keeps Friends' files (for pictures and the animal set) and its name.
                    val facts = Bundle()
                    facts.putString(Account.PACKAGE, context.packageName)
                    facts.putString(Account.LABEL, FriendsHome.label(context, context.packageName))
                    facts.putString(Account.BASE, Account.base(context).absolutePath)
                    reply.writeNoException()
                    reply.writeBundle(facts)
                }
                c.CONNECT -> {
                    if (FriendsHome.role(context) != FriendsHome.Role.Home) throw IllegalStateException("not the home")
                    val core = FriendsHome.core ?: throw IllegalStateException("no core in this app")
                    val toCore = ParcelFileDescriptor.createSocketPair()
                    if (!core.serve(toCore[0])) {
                        toCore[0].close()
                        toCore[1].close()
                        throw IllegalStateException("Friends is not running here")
                    }
                    val toGuest = ParcelFileDescriptor.createSocketPair()
                    Filter(context, app, toGuest[0], toCore[1]).start()
                    reply.writeNoException()
                    reply.writeDescriptor(toGuest[1])
                }
                c.FOREGROUND -> {
                    val token = data.readStrongBinder()
                    val inFront = data.readInt() != 0
                    HomeService.Presence.guest(token, inFront)
                    reply.writeNoException()
                }
                c.STAGE -> {
                    data.readString() // the app's own path: never used here
                    val name = data.readString().orEmpty()
                    val descriptor = data.readDescriptor() ?: throw IOException("nothing to copy")
                    val staged = descriptor.use { copy(name, it) }
                    Shown.add(app, staged)
                    reply.writeNoException()
                    reply.writeString(staged)
                }
                c.URI -> {
                    val path = data.readString().orEmpty()
                    if (!Shown.has(app, path)) throw SecurityException("not a file Friends showed this app")
                    reply.writeNoException()
                    reply.writeString(uri(path, app).toString())
                }
                c.ACTIVITY -> {
                    data.readStrongBinder()?.let { HomeService.Presence.callback(it, pendingActivity()) }
                    reply.writeNoException()
                }
                c.OPEN -> {
                    val file = picture(data.readString().orEmpty())
                    val descriptor = file?.takeIf { it.isFile }
                        ?.let { ParcelFileDescriptor.open(it, ParcelFileDescriptor.MODE_READ_ONLY) }
                    reply.writeNoException()
                    reply.writeDescriptor(descriptor)
                }
            }
        }

        /** The home's own HomeActivity, which the app in front may start for it (it cannot start it itself). */
        private fun pendingActivity(): PendingIntent = PendingIntent.getActivity(
            context, 0, Intent(context, HomeActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )

        /** A copy of the app's open file in the home's staging folder: the path send_files then carries. */
        private fun copy(name: String, descriptor: ParcelFileDescriptor): String {
            val clean = name.replace('/', '-').replace('\\', '-').replace("\u0000", "").trim().trimStart('.')
                .ifEmpty { "File" }.take(200)
            val folder = File(Account.friends(context), "Outgoing/" + UUID.randomUUID().toString().replace("-", ""))
            if (!folder.mkdirs()) throw IOException("no staging folder")
            val target = File(folder, clean)
            try {
                ParcelFileDescriptor.AutoCloseInputStream(ParcelFileDescriptor.dup(descriptor.fileDescriptor)).use { input ->
                    FileOutputStream(target).use { out ->
                        input.copyTo(out, 256 * 1024)
                        out.fd.sync()
                    }
                }
            } catch (e: IOException) {
                folder.deleteRecursively()
                throw e
            }
            return target.absolutePath
        }

        /** A received file as a content URI granted to the app: a copy in the cache, as HomeService.uri makes. */
        private fun uri(path: String, app: String): android.net.Uri {
            val name: String
            val open: () -> java.io.InputStream?
            if (path.startsWith("content://")) {
                val source = android.net.Uri.parse(path)
                name = context.contentResolver.query(source, arrayOf(android.provider.OpenableColumns.DISPLAY_NAME), null, null, null)
                    ?.use { if (it.moveToFirst()) it.getString(0) else null } ?: source.lastPathSegment ?: "File"
                open = { context.contentResolver.openInputStream(source) }
            } else {
                val file = File(path)
                if (!path.startsWith("/") || !file.isFile || !file.canRead()) throw IOException("no such file")
                name = file.name
                open = { file.inputStream() }
            }
            val folder = File(context.cacheDir, "szfriends-share/" + UUID.randomUUID().toString().replace("-", ""))
            folder.mkdirs()
            val copy = File(folder, name.replace('/', '-').ifEmpty { "File" })
            val copied = copy.outputStream().use { out -> open()?.use { it.copyTo(out, 256 * 1024) } != null }
            if (!copied) throw IOException("not readable")
            val uri = FileProvider.getUriForFile(context, "${context.packageName}.szfriends.share", copy)
            context.grantUriPermission(app, uri, Intent.FLAG_GRANT_READ_URI_PERMISSION)
            return uri
        }

        /** `path` when it is a picture or thumbnail in Friends' folder, or part of the animal set. */
        private fun picture(path: String): File? {
            val base = Account.base(context).canonicalFile
            val file = File(path).canonicalFile
            val friends = File(base, "Friends").path + File.separator
            val animals = File(base, "FriendsAnimals").path + File.separator
            val image = file.extension.lowercase() in setOf("png", "jpg", "jpeg", "webp", "gif", "heic", "svg")
            return when {
                file.path.startsWith(animals) && (image || file.name == "manifest.json") -> file
                file.path.startsWith(friends) && image && !file.path.startsWith(friends + "Outgoing/") -> file
                else -> null
            }
        }
    }

    /**
     * The files each app from another developer may name: those it handed over (stage) and those the core showed it
     * in its snapshots (received files, files sent before). Kept for the process's life, the newest 4096 per app.
     */
    internal object Shown {
        private val paths = HashMap<String, LinkedHashSet<String>>()

        @Synchronized
        fun add(app: String, path: String) {
            val set = paths.getOrPut(app) { LinkedHashSet() }
            set.remove(path)
            set.add(path)
            if (set.size > 4096) set.remove(set.first())
        }

        @Synchronized
        fun has(app: String, path: String): Boolean = paths[app]?.contains(path) == true
    }

    /**
     * Between an app from another developer and the core: frames from the core go to the app as they are (their
     * file paths noted in Shown); frames from the app go to the core only when their intent is one a guest may send
     * and every path in them is one Shown has for it. Anything else is answered `not_allowed` here. Removing the app's
     * access shuts the app's side (Access), which ends both.
     */
    private class Filter(
        private val context: Context,
        private val app: String,
        private val guest: ParcelFileDescriptor,
        private val core: ParcelFileDescriptor,
    ) {
        private val toGuest = FileOutputStream(guest.fileDescriptor)
        private val toCore = FileOutputStream(core.fileDescriptor)
        private val guestLock = Any()

        fun start() {
            Access.opened(app, guest)
            Thread({ fromGuest() }, "szfriends-guest-in").start()
            Thread({ fromCore() }, "szfriends-guest-out").start()
        }

        private fun fromGuest() {
            try {
                ParcelFileDescriptor.AutoCloseInputStream(ParcelFileDescriptor.dup(guest.fileDescriptor))
                    .bufferedReader(Charsets.UTF_8).use { reader ->
                        while (true) {
                            val line = reader.readLine() ?: break
                            if (line.isBlank()) continue
                            val frame = runCatching { JSONObject(line) }.getOrNull()
                            val refusal = frame?.let { refused(it) }
                            if (frame == null || refusal == null) {
                                // Not JSON: the core answers bad_frame and closes, as for anyone.
                                toCore.write((line + "\n").toByteArray(Charsets.UTF_8))
                                toCore.flush()
                            } else {
                                Log.i(TAG, "$app: ${frame.optString("type")} refused ($refusal)")
                                toGuest(notAllowed(frame.opt("id")))
                            }
                        }
                    }
            } catch (e: IOException) {
            } finally {
                end()
            }
        }

        private fun fromCore() {
            try {
                ParcelFileDescriptor.AutoCloseInputStream(ParcelFileDescriptor.dup(core.fileDescriptor))
                    .bufferedReader(Charsets.UTF_8).use { reader ->
                        while (true) {
                            val line = reader.readLine() ?: break
                            if (line.isBlank()) continue
                            if (line.contains("\"path\"")) runCatching { note(JSONObject(line), 0) }
                            toGuest(line)
                        }
                    }
            } catch (e: IOException) {
            } finally {
                end()
            }
        }

        private fun toGuest(line: String) {
            synchronized(guestLock) {
                toGuest.write((line + "\n").toByteArray(Charsets.UTF_8))
                toGuest.flush()
            }
        }

        @Volatile private var ended = false

        private fun end() {
            if (ended) return
            ended = true
            Access.closed(guest)
            for (pfd in listOf(guest, core)) {
                try { Os.shutdown(pfd.fileDescriptor, OsConstants.SHUT_RDWR) } catch (e: Exception) {}
            }
            // Both threads hold their own descriptors (dup): these close once both are past their reads.
            Thread({
                Thread.sleep(500)
                try { guest.close() } catch (e: IOException) {}
                try { core.close() } catch (e: IOException) {}
            }, "szfriends-guest-close").start()
        }

        /** Notes every file path a frame from the core shows (received files, transfers). */
        private fun note(value: Any?, depth: Int) {
            if (depth > 16) return
            when (value) {
                is JSONObject -> for (key in value.keys()) {
                    val v = value.opt(key)
                    if (key == "path" && v is String && (v.startsWith("/") || v.startsWith("content://"))) Shown.add(app, v)
                    else note(v, depth + 1)
                }
                is JSONArray -> for (i in 0 until value.length()) note(value.opt(i), depth + 1)
            }
        }

        /** Why this frame from the app may not reach the core, or null when it may. */
        private fun refused(frame: JSONObject): String? {
            val type = frame.optString("type")
            if (type !in ALLOWED) return "intent"
            // A friend's shared folders: `path` is inside the friend's folder, not on this phone; copies go only where
            // received files go.
            if (type in REMOTE) return if (frame.isNull("destination")) null else "destination"
            val bad = paths(frame, 0).firstOrNull { !Shown.has(app, it) }
            return if (bad != null) "path" else null
        }

        /** Every value in the frame that names a file (a `path`, a `file` or `destination` given as a path). */
        private fun paths(value: Any?, depth: Int): List<String> {
            if (depth > 16) return emptyList()
            return when (value) {
                is JSONObject -> value.keys().asSequence().flatMap { key ->
                    val v = value.opt(key)
                    if (key in PATH_KEYS && v is String) sequenceOf(v) else paths(v, depth + 1).asSequence()
                }.toList()
                is JSONArray -> (0 until value.length()).flatMap { paths(value.opt(it), depth + 1) }
                else -> emptyList()
            }
        }

        private fun notAllowed(id: Any?): String {
            val home = FriendsHome.label(context, context.packageName)
            return JSONObject().put("type", "reply").put("re", id ?: JSONObject.NULL).put("ok", false)
                .put(
                    "error",
                    JSONObject().put("code", "not_allowed").put("message", "You can do this in $home.")
                        .put("retryable", false).put("details", JSONObject()),
                ).toString()
        }
    }

    companion object {
        private const val TAG = "SZFriends.Guest"

        private val PATH_KEYS = setOf("path", "destination")

        /** Intents whose `path` is in a friend's shared folder. */
        private val REMOTE = setOf("browse_shared", "stat_shared", "copy_shared")

        /**
         * The intents an app from another developer may send (PROTOCOL.md § Intents): chatting, files, friends, the
         * person's name and picture, Nearby, links, search. Not: joining or removing devices, renaming this one,
         * Reset Friends, deleting history on every device, the received folder, shared folders, a friend's new key,
         * turning Friends off, test-only intents, or any intent added later until it is listed here.
         */
        private val ALLOWED = setOf(
            "hello", "ping", "activate", "subscribe", "unsubscribe", "set_filter", "open_conversation",
            "load_earlier", "send_message", "send_files", "cancel_transfer", "accept_offer", "decline_offer",
            "retry_item", "cancel_message", "accept_request", "decline_request", "cancel_request", "send_request",
            "add_by_id", "add_from_mention", "open_link", "add_from_link", "receive_link", "make_download_link",
            "reset_friend_link", "revoke_link", "fetch_from_device", "fetch_from_friend", "boost_transfer",
            "skip_boost", "list_shared_folders", "browse_shared", "stat_shared", "copy_shared", "set_focus",
            "allow_notifications", "set_notifications", "block", "unblock", "remove_friend", "set_name",
            "set_picture", "set_auto_accept", "dismiss_banner", "start_visibility", "stop_visibility",
            "search_messages", "assistant_open_scope", "assistant_search", "assistant_read", "assistant_close_scope",
        )
    }
}
