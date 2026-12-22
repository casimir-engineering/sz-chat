// A guest's connection to the phone's Friends home (ADR 0030 § 4): the socket HomeClient.connect gives, carrying
// newline-delimited client-protocol frames both ways, held until stop and opened again whenever it closes (the home
// restarted, Friends was reset), with onConnected each time, as an app's own connection behaves.

package app.shenzhen.friends.embed

import android.content.Context
import android.os.ParcelFileDescriptor
import android.system.Os
import android.system.OsConstants
import android.util.Log
import app.shenzhen.friends.home.FriendsHome
import app.shenzhen.friends.home.HomeClient
import org.json.JSONObject
import java.io.FileOutputStream
import java.io.IOException
import java.io.OutputStream

internal class GuestLink(
    private val context: Context,
    val homePackage: String,
    private val listener: () -> SZFriends.Listener?,
) {
    val client = HomeClient(context, homePackage)

    @Volatile private var stopped = false
    @Volatile private var inFront = false
    private val writeLock = Any()
    private var out: OutputStream? = null
    private var socket: ParcelFileDescriptor? = null

    fun start() {
        Thread({ run() }, "szfriends-guest").start()
    }

    private fun run() {
        var delay = 250L
        while (!stopped) {
            val pfd = client.connect()
            if (stopped) {
                pfd?.close()
                break
            }
            if (pfd == null) {
                // An app from another developer whose access was removed in the home: Friends is off here.
                if (FriendsHome.thirdParty(context)) {
                    val decision = client.status()?.getString("decision")
                    if (decision != null && decision != "allowed") {
                        SZFriends.accessEnded(homePackage)
                        return
                    }
                }
                // The home may have changed (installed, removed, moved): the facade decides again.
                if (FriendsHome.role(context) != FriendsHome.Role.Guest(homePackage)) {
                    SZFriends.reconsider()
                    return
                }
                Thread.sleep(delay)
                delay = minOf(delay * 2, 5_000L)
                continue
            }
            delay = 250L
            hold(pfd)
            if (!stopped) Thread.sleep(50)
        }
    }

    private fun hold(pfd: ParcelFileDescriptor) {
        val input = ParcelFileDescriptor.AutoCloseInputStream(pfd)
        synchronized(writeLock) {
            socket = pfd
            out = FileOutputStream(pfd.fileDescriptor)
        }
        try {
            client.foreground(inFront)
            listener()?.onConnected()
            input.bufferedReader(Charsets.UTF_8).use { reader ->
                while (!stopped) {
                    val line = reader.readLine() ?: break
                    if (line.isNotBlank()) listener()?.onFrame(line)
                }
            }
        } catch (e: IOException) {
            // Closed by either side.
        } finally {
            synchronized(writeLock) {
                out = null
                socket = null
            }
            try { input.close() } catch (e: IOException) {}
            if (!stopped) Log.i(TAG, "the connection to Friends in $homePackage closed: connecting again")
        }
    }

    /** One frame; false, and dropped, while no connection is open. */
    fun send(frame: String): Boolean {
        // One line per frame: a frame carrying its own newline would end early.
        val line = try {
            JSONObject(frame).toString() + "\n"
        } catch (e: Exception) {
            return false
        }
        synchronized(writeLock) {
            val stream = out ?: return false
            return try {
                stream.write(line.toByteArray(Charsets.UTF_8))
                stream.flush()
                true
            } catch (e: IOException) {
                false
            }
        }
    }

    fun foreground(inFront: Boolean) {
        this.inFront = inFront
        client.foreground(inFront)
    }

    fun stop() {
        stopped = true
        synchronized(writeLock) {
            socket?.let {
                try { Os.shutdown(it.fileDescriptor, OsConstants.SHUT_RDWR) } catch (e: Exception) {}
            }
        }
        client.close()
    }

    companion object {
        private const val TAG = "SZFriends.Guest"
    }
}
