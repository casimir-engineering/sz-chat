// The calls HomeService answers (ADR 0030 § 2–4), over plain Binder transactions so no AIDL step is needed in the
// apps' builds. HomeLink is the calling side, bound to one package's HomeService; every call blocks, so none runs on
// the main thread.

package app.shenzhen.friends.home

import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.ServiceConnection
import android.os.Bundle
import android.os.IBinder
import android.os.Looper
import android.os.Parcel
import android.os.ParcelFileDescriptor
import java.io.IOException
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

internal object Calls {
    const val DESCRIPTOR = "app.shenzhen.friends.home.HomeService"
    const val DESCRIBE = IBinder.FIRST_CALL_TRANSACTION
    const val EXPORT = IBinder.FIRST_CALL_TRANSACTION + 1
    const val EXPORTED = IBinder.FIRST_CALL_TRANSACTION + 2
    const val RETIRE = IBinder.FIRST_CALL_TRANSACTION + 3
    const val CONNECT = IBinder.FIRST_CALL_TRANSACTION + 4
    const val FOREGROUND = IBinder.FIRST_CALL_TRANSACTION + 5
    const val STAGE = IBinder.FIRST_CALL_TRANSACTION + 6
    const val URI = IBinder.FIRST_CALL_TRANSACTION + 7
    const val ACTIVITY = IBinder.FIRST_CALL_TRANSACTION + 8
    const val OPEN = IBinder.FIRST_CALL_TRANSACTION + 9
    /**
     * The account's secrets and a list of its files (a pipe of `size<TAB>path` lines), for a move file by file;
     * the source's core stops first when it is the account in use. Slot: "" or one put aside (Account.SLOT).
     */
    const val FILES = IBinder.FIRST_CALL_TRANSACTION + 10
    /** One file of that list, opened read-only. */
    const val FILE = IBinder.FIRST_CALL_TRANSACTION + 11
    const val LAST = FILE

    /**
     * GuestService only (ADR 0031): what the home answers an app from another developer about itself, before
     * anything else: `decision` (`allowed`, `refused` or `unknown`), `home` (the package that is the home now) and
     * `label` (its name).
     */
    const val STATUS = IBinder.FIRST_CALL_TRANSACTION + 12

    /** The guest's callback: the home asks it to start HomeActivity (a one-way call). */
    const val CALLBACK_DESCRIPTOR = "app.shenzhen.friends.home.Guest"
    const val START_ACTIVITY = IBinder.FIRST_CALL_TRANSACTION
}

internal fun Parcel.writeDescriptor(pfd: ParcelFileDescriptor?) {
    if (pfd == null) {
        writeInt(0)
    } else {
        writeInt(1)
        pfd.writeToParcel(this, android.os.Parcelable.PARCELABLE_WRITE_RETURN_VALUE)
    }
}

internal fun Parcel.readDescriptor(): ParcelFileDescriptor? =
    if (readInt() == 0) null else ParcelFileDescriptor.CREATOR.createFromParcel(this)

/** The app answered that it does not know the call: a version from before it. */
internal class Refused(code: Int) : IOException("call $code refused")

/** A binding to `packageName`'s HomeService, or its GuestService with `action` ACTION_GUEST (ADR 0031). */
internal class HomeLink(context: Context, val packageName: String, private val action: String = FriendsHome.ACTION_HOME) {
    private val context = context.applicationContext
    private val lock = Object()
    private var binder: IBinder? = null
    private var bound = false
    private var connected = CountDownLatch(1)

    private val connection = object : ServiceConnection {
        override fun onServiceConnected(name: ComponentName?, service: IBinder?) {
            synchronized(lock) { binder = service }
            connected.countDown()
        }

        override fun onServiceDisconnected(name: ComponentName?) {
            // The home's process ended; the system binds again when it can (BIND_AUTO_CREATE).
            synchronized(lock) {
                binder = null
                connected = CountDownLatch(1)
            }
        }

        override fun onBindingDied(name: ComponentName?) {
            synchronized(lock) {
                binder = null
                if (bound) {
                    try { this@HomeLink.context.unbindService(this) } catch (e: Exception) {}
                }
                bound = false
                connected = CountDownLatch(1)
            }
        }

        override fun onNullBinding(name: ComponentName?) {
            connected.countDown()
        }
    }

    /** The home's binder, binding first if needed; null after `timeoutMs` or when it refuses. */
    fun binder(timeoutMs: Long = 15_000): IBinder? {
        check(Looper.myLooper() != Looper.getMainLooper()) { "HomeLink calls block: not on the main thread" }
        val latch: CountDownLatch
        synchronized(lock) {
            binder?.takeIf { it.isBinderAlive }?.let { return it }
            if (!bound) {
                val intent = Intent(action).setPackage(packageName)
                bound = try {
                    context.bindService(intent, connection, Context.BIND_AUTO_CREATE)
                } catch (e: SecurityException) {
                    false
                }
                if (!bound) return null
            }
            latch = connected
        }
        latch.await(timeoutMs, TimeUnit.MILLISECONDS)
        synchronized(lock) { return binder?.takeIf { it.isBinderAlive } }
    }

    /** One call: `write` fills the request after the descriptor, `read` reads the reply. */
    fun <T> call(code: Int, write: (Parcel) -> Unit = {}, read: (Parcel) -> T): T {
        val target = binder() ?: throw IOException("Friends home $packageName is not answering")
        val data = Parcel.obtain()
        val reply = Parcel.obtain()
        try {
            data.writeInterfaceToken(Calls.DESCRIPTOR)
            write(data)
            if (!target.transact(code, data, reply, 0)) throw Refused(code)
            reply.readException()
            return read(reply)
        } catch (e: Refused) {
            throw e
        } catch (e: android.os.RemoteException) {
            throw IOException("Friends home $packageName went away", e)
        } catch (e: RuntimeException) {
            // readException rethrows the service's own exception (SecurityException, IllegalStateException…).
            throw IOException(e.message ?: e.toString(), e)
        } finally {
            data.recycle()
            reply.recycle()
        }
    }

    fun describe(): Bundle = call(Calls.DESCRIBE) { it.readBundle(javaClass.classLoader) ?: Bundle() }

    fun close() {
        synchronized(lock) {
            if (bound) {
                try { context.unbindService(connection) } catch (e: Exception) {}
            }
            bound = false
            binder = null
            connected = CountDownLatch(1)
        }
    }
}
