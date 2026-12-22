// A guest's side of ADR 0030 § 4: the connection to the home's core and the calls a guest makes while it runs.
// Every call but foreground and close blocks on the home: never on the main thread.
//
//   val client = HomeClient(context)
//   val socket = client.connect()            // newline-delimited protocol frames both ways; say hello first
//   client.foreground(true)                  // from the activity's onStart / onStop
//   val path = client.stage("/data/…/a.pdf") // a path the home can send with send_files
//   val uri = client.uri(receivedPath)       // a content:// URI this app may open or pass on
//   client.close()

package app.shenzhen.friends.home

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Binder
import android.os.Bundle
import android.os.Parcel
import android.os.ParcelFileDescriptor
import java.io.File
import java.io.IOException
import java.util.concurrent.Executors

class HomeClient(context: Context, home: String? = null) {
    private val context = context.applicationContext

    /** An app from another developer speaks to the home's GuestService, with the person's leave (ADR 0031). */
    private val thirdParty = FriendsHome.thirdParty(this.context)

    /** The home this client speaks to (`home`, else this app's home now), or null when this app is not a guest. */
    val homePackage: String? = home ?: (FriendsHome.role(this.context) as? FriendsHome.Role.Guest)?.homePackage

    private val link: HomeLink? = homePackage?.let {
        HomeLink(this.context, it, if (thirdParty) FriendsHome.ACTION_GUEST else FriendsHome.ACTION_HOME)
    }

    /** Who this client is to the home: its in-front state is counted under this token until the guest goes. */
    private val token = Binder()

    /** What the home calls back: start its HomeActivity while this app is in front. */
    private val callback = object : Binder() {
        override fun onTransact(code: Int, data: Parcel, reply: Parcel?, flags: Int): Boolean {
            if (code != Calls.START_ACTIVITY) return super.onTransact(code, data, reply, flags)
            data.enforceInterface(Calls.CALLBACK_DESCRIPTOR)
            val home = homePackage ?: return true
            // An app from another developer may not start the home's activity itself: the home sends its own
            // PendingIntent for it (ADR 0031), which this app, in front, lets start.
            val pending = if (data.dataAvail() > 0 && data.readInt() == 1) {
                android.app.PendingIntent.readPendingIntentOrNullFromParcel(data)
            } else {
                null
            }
            if (pending != null) {
                try {
                    val options = android.app.ActivityOptions.makeBasic()
                    if (android.os.Build.VERSION.SDK_INT >= 34) {
                        options.setPendingIntentBackgroundActivityStartMode(
                            android.app.ActivityOptions.MODE_BACKGROUND_ACTIVITY_START_ALLOWED
                        )
                    }
                    pending.send(this@HomeClient.context, 0, null, null, null, null, options.toBundle())
                } catch (e: Exception) {
                    // Not in front any more, or the home went: the home's request answers as refused.
                }
                return true
            }
            val intent = Intent().setClassName(home, HomeActivity::class.java.name)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_NO_ANIMATION)
            try {
                this@HomeClient.context.startActivity(intent)
            } catch (e: Exception) {
                // Not in front any more, or the home went: the home's request answers as refused.
            }
            return true
        }
    }

    private val background = Executors.newSingleThreadExecutor { Thread(it, "szfriends-home-client").apply { isDaemon = true } }

    /** The home's facts (FriendsHome Account keys): its Friends folder (`base`), its name (`label`). */
    fun describe(): Bundle = link?.describe() ?: Bundle()

    /**
     * An app from another developer (ADR 0031): the person's answer for this app at the home (`decision`: `allowed`,
     * `refused`, `unknown`), the package that is the home now (`home`) and its name (`label`). Null when the home
     * cannot be reached. Blocking.
     */
    fun status(): Bundle? {
        val link = link ?: return null
        return try {
            link.call(Calls.STATUS) { it.readBundle(javaClass.classLoader) }
        } catch (e: IOException) {
            null
        }
    }

    /**
     * A new connection to the home's core: newline-delimited client-protocol frames both ways, closed when either
     * side closes it. The guest says hello on it. Null when there is no home or it cannot be reached.
     */
    fun connect(): ParcelFileDescriptor? {
        val link = link ?: return null
        return try {
            val socket = link.call(Calls.CONNECT) { it.readDescriptor() }
            // The home may need an activity for a permission or a picker while this app is in front.
            link.call(Calls.ACTIVITY, { it.writeStrongBinder(callback) }) {}
            socket
        } catch (e: IOException) {
            null
        }
    }

    /** This app came to the front or left it; the home's core counts it with the others. Never blocks. */
    fun foreground(inFront: Boolean) {
        val link = link ?: return
        try {
            background.execute {
                try {
                    link.call(Calls.FOREGROUND, {
                        it.writeStrongBinder(token)
                        it.writeInt(if (inFront) 1 else 0)
                    }) {}
                } catch (e: IOException) {
                    // The home is gone; the next connect says in front again.
                }
            }
        } catch (e: java.util.concurrent.RejectedExecutionException) {
            // Closed.
        }
    }

    /**
     * A path the home can send for `path` (a file this app can read): the same path when the home reads it itself,
     * else a copy in the home's own staging folder. Throws IOException when the file cannot be read or copied.
     */
    fun stage(path: String): String {
        val link = link ?: return path
        val file = File(path)
        val descriptor = ParcelFileDescriptor.open(file, ParcelFileDescriptor.MODE_READ_ONLY)
        return descriptor.use { fd ->
            link.call(Calls.STAGE, {
                it.writeString(file.absolutePath)
                it.writeString(file.name)
                it.writeInt(1)
                fd.writeToParcel(it, 0)
            }) { it.readString() } ?: throw IOException("not staged")
        }
    }

    /** A content:// URI this app may read (and pass on) for a file the home's Friends received or keeps. */
    fun uri(path: String): Uri {
        val link = link ?: return Uri.fromFile(File(path))
        val text = link.call(Calls.URI, { it.writeString(path) }) { it.readString() }
        return Uri.parse(text ?: throw IOException("no URI for that file"))
    }

    /** A file in the home's Friends folder (a picture, a thumbnail, the animal set), read only; null when refused. */
    fun open(path: String): ParcelFileDescriptor? {
        val link = link ?: return null
        return try {
            link.call(Calls.OPEN, { it.writeString(path) }) { it.readDescriptor() }
        } catch (e: IOException) {
            null
        }
    }

    /** Ends the binding; the home's core stops counting this app as in front. */
    fun close() {
        val link = link ?: return
        try {
            background.execute {
                try {
                    link.call(Calls.FOREGROUND, {
                        it.writeStrongBinder(token)
                        it.writeInt(0)
                    }) {}
                } catch (e: IOException) {
                }
                link.close()
            }
            background.shutdown()
        } catch (e: java.util.concurrent.RejectedExecutionException) {
            // Already closed.
        }
    }
}
