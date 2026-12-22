// What every app with Friends answers for the others on the phone (ADR 0030 § 2–4): its account (describe, export,
// exported, retire) to the home, and, when it is the home, a guest's connection, its place in front, files it sends
// (stage) and files it opens (uri, open), and a way to show the home's own activity while the guest is in front.
//
// Exported, guarded by the signature permission app.shenzhen.friends.permission.HOME, and every call checks again
// that the calling app holds this app's signing certificate, whatever the manifest says.

package app.shenzhen.friends.home

import android.app.Service
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Binder
import android.os.Bundle
import android.os.IBinder
import android.os.Parcel
import android.os.ParcelFileDescriptor
import android.util.Log
import androidx.core.content.FileProvider
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.util.UUID

class HomeService : Service() {
    override fun onCreate() {
        super.onCreate()
        FriendsHome.appContext = applicationContext
    }

    override fun onBind(intent: Intent?): IBinder? =
        if (intent?.action == FriendsHome.ACTION_HOME) Calls(this) else null

    private class Calls(private val service: HomeService) : Binder() {
        private val context: Context get() = service.applicationContext

        override fun onTransact(code: Int, data: Parcel, reply: Parcel?, flags: Int): Boolean {
            if (code !in app.shenzhen.friends.home.Calls.DESCRIBE..app.shenzhen.friends.home.Calls.LAST) {
                return super.onTransact(code, data, reply, flags)
            }
            data.enforceInterface(app.shenzhen.friends.home.Calls.DESCRIPTOR)
            val caller = Binder.getCallingUid()
            if (!FriendsHome.trusted(context, caller)) {
                reply?.writeException(SecurityException("not an app of this phone's Friends"))
                return true
            }
            val out = reply ?: return true
            try {
                answer(code, data, out, caller)
            } catch (e: Exception) {
                Log.w(TAG, "call $code: $e")
                out.setDataPosition(0)
                out.setDataSize(0)
                out.writeException(e as? RuntimeException ?: IllegalStateException(e.message ?: e.toString()))
            }
            return true
        }

        private fun answer(code: Int, data: Parcel, reply: Parcel, caller: Int) {
            val c = app.shenzhen.friends.home.Calls
            when (code) {
                c.DESCRIBE -> {
                    val facts = Account.describe(context)
                    facts.putString(Account.ROLE, FriendsHome.role(context).toString())
                    facts.putParcelableArrayList(Account.RETIRED, Account.describeRetired(context))
                    reply.writeNoException()
                    reply.writeBundle(facts)
                }
                c.EXPORT -> {
                    reply.writeNoException()
                    export(reply)
                }
                c.EXPORTED -> {
                    val ok = data.readInt() != 0
                    if (ok) {
                        Log.i(TAG, "this app's Friends account moved to ${packages(caller)}: put aside")
                        Account.retire(context)
                    }
                    reply.writeNoException()
                }
                c.RETIRE -> {
                    halt()
                    Log.i(TAG, "${packages(caller)} keeps an older Friends account: this app's is put aside")
                    Account.retire(context)
                    reply.writeNoException()
                }
                c.CONNECT -> {
                    if (FriendsHome.role(context) != FriendsHome.Role.Home) throw IllegalStateException("not the home")
                    val core = FriendsHome.core ?: throw IllegalStateException("no core in this app")
                    val pair = ParcelFileDescriptor.createSocketPair()
                    if (!core.serve(pair[0])) {
                        pair[0].close()
                        pair[1].close()
                        throw IllegalStateException("Friends is not running here")
                    }
                    reply.writeNoException()
                    reply.writeDescriptor(pair[1])
                }
                c.FOREGROUND -> {
                    val token = data.readStrongBinder()
                    val inFront = data.readInt() != 0
                    Presence.guest(token, inFront)
                    reply.writeNoException()
                }
                c.STAGE -> {
                    val path = data.readString().orEmpty()
                    val name = data.readString().orEmpty()
                    val descriptor = data.readDescriptor()
                    val staged = descriptor.use { stage(path, name, it) }
                    reply.writeNoException()
                    reply.writeString(staged)
                }
                c.URI -> {
                    val uri = uri(data.readString().orEmpty(), caller)
                    reply.writeNoException()
                    reply.writeString(uri.toString())
                }
                c.ACTIVITY -> {
                    data.readStrongBinder()?.let { Presence.callback(it) }
                    reply.writeNoException()
                }
                c.FILES -> {
                    val slot = data.readString().orEmpty()
                    if (slot.isEmpty()) halt()
                    val secrets = Account.secrets(context, slot)
                    val keys = Bundle()
                    for ((name, secret) in secrets) keys.putByteArray(name, secret)
                    val listing = Account.files(context, slot)
                        .joinToString("") { (name, size) -> "$size\t$name\n" }.toByteArray()
                    val pipe = ParcelFileDescriptor.createPipe()
                    Thread({
                        try {
                            ParcelFileDescriptor.AutoCloseOutputStream(pipe[1]).use { it.write(listing) }
                        } catch (e: IOException) {
                            Log.w(TAG, "files: $e")
                        }
                    }, "szfriends-files").start()
                    reply.writeNoException()
                    reply.writeBundle(keys)
                    reply.writeDescriptor(pipe[0])
                    secrets.values.forEach { it.fill(0) }
                }
                c.FILE -> {
                    val slot = data.readString().orEmpty()
                    val file = Account.file(context, slot, data.readString().orEmpty())
                        ?: throw IOException("no such file")
                    reply.writeNoException()
                    reply.writeDescriptor(ParcelFileDescriptor.open(file, ParcelFileDescriptor.MODE_READ_ONLY))
                }
                c.OPEN -> {
                    val file = inFriends(data.readString().orEmpty())
                    val descriptor = file?.takeIf { it.isFile }
                        ?.let { ParcelFileDescriptor.open(it, ParcelFileDescriptor.MODE_READ_ONLY) }
                    reply.writeNoException()
                    reply.writeDescriptor(descriptor)
                }
            }
        }

        private fun packages(uid: Int): String =
            context.packageManager.getPackagesForUid(uid)?.joinToString() ?: uid.toString()

        /** Stops this process's core, if it runs, before its folder is read or put aside. */
        private fun halt() {
            val core = FriendsHome.core ?: return
            if (core.running()) core.halt()
        }

        /** The key in the clear (opened with this app's Keystore key) and the folder, as a zip stream on a pipe. */
        private fun export(reply: Parcel) {
            halt()
            val secrets = Account.secrets(context)
            val keys = Bundle()
            for ((name, secret) in secrets) keys.putByteArray(name, secret)
            val pipe = ParcelFileDescriptor.createPipe()
            Thread({
                try {
                    ParcelFileDescriptor.AutoCloseOutputStream(pipe[1]).use { Account.writeFolder(context, it) }
                } catch (e: IOException) {
                    Log.w(TAG, "export: $e")
                }
            }, "szfriends-export").start()
            reply.writeBundle(keys)
            reply.writeDescriptor(pipe[0])
            secrets.values.forEach { it.fill(0) }
        }

        /** A path this home can send: `path` itself when it reads it, else a copy of the guest's open file. */
        private fun stage(path: String, name: String, descriptor: ParcelFileDescriptor?): String {
            val file = File(path)
            if (path.startsWith("/") && file.isFile && file.canRead()) return file.absolutePath
            descriptor ?: throw IOException("nothing to copy")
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

        /** A file this home's Friends keeps or received, as a content URI the calling app may read. */
        private fun uri(path: String, caller: Int): Uri {
            val name: String
            val open: () -> java.io.InputStream?
            if (path.startsWith("content://")) {
                val source = Uri.parse(path)
                name = context.contentResolver.query(source, arrayOf(android.provider.OpenableColumns.DISPLAY_NAME), null, null, null)
                    ?.use { if (it.moveToFirst()) it.getString(0) else null } ?: source.lastPathSegment ?: "File"
                open = { context.contentResolver.openInputStream(source) }
            } else {
                val file = File(path)
                if (!path.startsWith("/") || !file.isFile || !file.canRead()) throw IOException("no such file")
                name = file.name
                open = { file.inputStream() }
            }
            // A copy in the cache, as the share sheet gets (FriendsPlugin.send): never a path into Friends' folder.
            val folder = File(context.cacheDir, "szfriends-share/" + UUID.randomUUID().toString().replace("-", ""))
            folder.mkdirs()
            val copy = File(folder, name.replace('/', '-').ifEmpty { "File" })
            val copied = copy.outputStream().use { out -> open()?.use { it.copyTo(out, 256 * 1024) } != null }
            if (!copied) throw IOException("not readable")
            val uri = FileProvider.getUriForFile(context, "${context.packageName}.szfriends.share", copy)
            context.packageManager.getPackagesForUid(caller)?.forEach {
                context.grantUriPermission(it, uri, Intent.FLAG_GRANT_READ_URI_PERMISSION)
            }
            return uri
        }

        /** `path` when it is inside this app's Friends folders (the store's files, the animal set). */
        private fun inFriends(path: String): File? {
            val base = Account.base(context).canonicalFile
            val file = File(path).canonicalFile
            val inside = file.path.startsWith(File(base, "Friends").path + File.separator) ||
                file.path.startsWith(File(base, "FriendsAnimals").path + File.separator)
            return file.takeIf { inside && !it.path.contains("/Friends/friends.sqlite") }
        }
    }

    /**
     * Who is in front: the home app itself and each guest by its token. The core's grace period and Wake count them
     * all: in front when any is. A guest that dies leaves the count.
     */
    object Presence {
        private val guests = HashMap<IBinder, Boolean>()
        private val callbacks = LinkedHashSet<IBinder>()
        /** The callbacks of apps from another developer (ADR 0031): they start HomeActivity through this. */
        private val pending = HashMap<IBinder, android.app.PendingIntent>()
        private var self = false
        private var callService = false
        private var reported: Boolean? = null

        /** A foreground call service needs live transports past the phone core's idle grace period.
         * It does not make an activity visible or allow a guest to open a dialog. */
        fun callService(running: Boolean) {
            synchronized(this) { callService = running }
            report()
        }

        /** The home app's own activity came to the front or left. */
        @JvmStatic
        fun self(inFront: Boolean) {
            synchronized(this) { self = inFront }
            report()
        }

        internal fun guest(token: IBinder?, inFront: Boolean) {
            token ?: return
            synchronized(this) {
                if (token !in guests) {
                    try {
                        token.linkToDeath({ guest(token, false); synchronized(this) { guests.remove(token) } }, 0)
                    } catch (e: Exception) {
                        return
                    }
                }
                guests[token] = inFront
            }
            report()
        }

        internal fun callback(token: IBinder, activity: android.app.PendingIntent? = null) {
            synchronized(this) {
                if (activity != null) pending[token] = activity
                if (!callbacks.add(token)) return
                try {
                    token.linkToDeath({ synchronized(this) { callbacks.remove(token); pending.remove(token) } }, 0)
                } catch (e: Exception) {
                    callbacks.remove(token)
                    pending.remove(token)
                }
            }
        }

        /** Whether the home itself or any guest is in front. */
        @JvmStatic
        fun inFront(): Boolean = synchronized(this) { self || guests.values.any { it } }

        /** A guest is in front now, and was asked to open HomeActivity. */
        @JvmStatic
        fun askForActivity(): Boolean {
            val targets = synchronized(this) {
                if (guests.values.any { it }) callbacks.map { it to pending[it] } else emptyList()
            }
            var asked = false
            for ((target, activity) in targets) {
                val data = Parcel.obtain()
                try {
                    data.writeInterfaceToken(app.shenzhen.friends.home.Calls.CALLBACK_DESCRIPTOR)
                    if (activity != null) {
                        data.writeInt(1)
                        android.app.PendingIntent.writePendingIntentOrNullToParcel(activity, data)
                    }
                    target.transact(app.shenzhen.friends.home.Calls.START_ACTIVITY, data, null, IBinder.FLAG_ONEWAY)
                    asked = true
                } catch (e: Exception) {
                } finally {
                    data.recycle()
                }
            }
            return asked
        }

        private fun report() {
            val now = synchronized(this) { callService || inFront() }
            synchronized(this) {
                if (reported == now) return
                reported = now
            }
            FriendsHome.core?.foreground(now)
        }
    }

    companion object {
        private const val TAG = "SZFriends.Home"
    }
}
