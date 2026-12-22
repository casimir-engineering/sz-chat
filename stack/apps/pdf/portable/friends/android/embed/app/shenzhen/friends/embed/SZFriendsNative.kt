// The JNI surface of libszfriends_android.so (core-rs/crates/szfriends-android/src/lib.rs), which SZFriends alone
// calls. None of these waits on the Kotlin half, so any thread may call them, the main thread included.

package app.shenzhen.friends.embed

internal object SZFriendsNative {
    /** Starts the core once per process (it answers at once, the core starts on a thread of its own). */
    @JvmStatic external fun start(config: String, bridge: Bridge): Boolean

    /** One client-protocol frame; false when no connection is open, and the frame is dropped. */
    @JvmStatic external fun send(frame: String): Boolean

    @JvmStatic external fun foreground(inFront: Boolean)

    @JvmStatic external fun stop()

    /** Locates Friends without opening this app's own connection: a home started for a guest (ADR 0030). */
    @JvmStatic external fun boot(config: String, bridge: Bridge): Boolean

    /** A guest's socket, detached (Rust owns and closes it): one more connection to the core. */
    @JvmStatic external fun serve(fd: Int): Boolean

    /** Stops the core for good in this process (its account moved or was put aside); blocks a few seconds at most. */
    @JvmStatic external fun halt()

    /**
     * The home takes another app's account while the core runs: `swap` (the import) runs on this thread with the
     * store closed, then the core opens the account now in the folder and every connection reconnects. Blocking.
     */
    @JvmStatic external fun reopen(swap: Runnable)

    /** What a Channel sent, for the Rust callback registered under `id`. */
    @JvmStatic external fun channel(id: Long, data: String)
}
