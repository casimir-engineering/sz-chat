package app.shenzhen.friends.nearby

/**
 * A server may service reads and advertise only after both additions succeed.
 * The radio serializes calls (including timers) on its monitor. An attempt has
 * a unique owner so a late binder callback cannot affect its replacement.
 */
internal class BleGattRegistration<T : Any>(
    private val open: (Any) -> Unit,
    private val add: (T, Entry) -> Boolean,
    private val close: (T) -> Unit,
    private val later: (Long, () -> Unit) -> Unit,
    private val advertise: () -> Unit,
) {
    enum class Entry { SPACER, FRIENDS }

    private var owner: Any? = null
    private var server: T? = null
    private var pending: Entry? = null
    private var wanted = false
    private var broadcastRetry: Any? = null
    private var retryMs = 1_000L

    fun start() {
        if (owner != null) return
        val attempt = Any()
        owner = attempt
        open(attempt)
    }

    fun stop() {
        owner = null
        pending = null
        stopAdvertising()
        retryMs = 1_000L
        server?.let(close)
        server = null
    }

    fun opened(attempt: Any, opened: T?) {
        if (attempt !== owner) {
            opened?.let(close)
            return
        }
        if (opened == null) return retry()
        server = opened
        register(attempt, Entry.SPACER)
    }

    private fun register(attempt: Any, entry: Entry) {
        pending = entry
        if (!add(checkNotNull(server), entry)) return retry()
        later(5_000L) {
            if (attempt === owner && pending == entry) retry()
        }
    }

    fun added(attempt: Any, entry: Entry, success: Boolean) {
        if (attempt !== owner || pending != entry) return
        if (!success) return retry()
        if (entry == Entry.SPACER) return register(attempt, Entry.FRIENDS)
        pending = null
        retryMs = 1_000L
        if (wanted) advertise()
    }

    private fun retry() {
        val ticket = Any()
        owner = ticket
        pending = null
        server?.let(close)
        server = null
        later(retryMs) {
            if (owner === ticket) {
                owner = null
                start()
            }
        }
        retryMs = (retryMs * 2).coerceAtMost(30_000L)
    }

    fun forRead(attempt: Any): T? = server.takeIf { owner === attempt && pending == null }

    fun requestAdvertising() {
        broadcastRetry = null
        wanted = true
        if (server != null && pending == null) advertise()
    }

    fun advertisingFailed() {
        if (!wanted || broadcastRetry != null || server == null || pending != null) return
        val ticket = Any()
        broadcastRetry = ticket
        later(10_000L) {
            if (broadcastRetry === ticket) requestAdvertising()
        }
    }

    fun stopAdvertising() {
        broadcastRetry = null
        wanted = false
    }
}
