package app.shenzhen.friends.nearby

/**
 * Android permits one ATT operation at a time. Multiple apps on one Mac
 * can publish the same service UUID. Keep the characteristics in pairs
 * by service instance, even when a read fails or one value is absent.
 */
internal class BleGattReads<T : Any>(
    private val read: (T) -> Boolean,
    private val finished: (List<Values>) -> Unit,
) {
    class Values(var hidden: ByteArray? = null, var publicValue: ByteArray? = null)

    private val values = mutableListOf<Values>()
    private val steps = mutableListOf<T?>()
    private var started = false
    private var done = false
    private var index = 0

    @Synchronized
    fun start(services: Sequence<Pair<T?, T?>>) {
        if (done || started) return
        started = true
        for ((hidden, publicValue) in services.take(16)) {
            values.add(Values())
            steps.add(hidden)
            steps.add(publicValue)
        }
        advance()
    }

    @Synchronized
    fun received(characteristic: T, bytes: ByteArray?) {
        if (done || steps.getOrNull(index) !== characteristic) return
        val entry = values[index / 2]
        if (index % 2 == 0) entry.hidden = bytes else entry.publicValue = bytes
        index++
        advance()
    }

    private fun advance() {
        while (index < steps.size) {
            val next = steps[index]
            if (next != null && read(next)) return
            index++
        }
        finish()
    }

    // A Service Changed notification makes even completed fields from
    // this connection unsafe to pair with the new attribute table.
    @Synchronized
    fun invalidated() {
        if (done) return
        values.clear()
        finish()
    }

    @Synchronized
    fun finish() {
        if (done) return
        done = true
        finished(values)
    }
}

/** Keep the core's one read slot for both attempts, with one shared deadline. */
internal class BleReadBudget(start: Long) {
    private val deadline = start + 10_000L
    private var retried = false

    fun remaining(now: Long) = (deadline - now).coerceAtLeast(0L)

    fun retryEmpty(values: List<BleGattReads.Values>, now: Long): Boolean {
        if (retried || remaining(now) < 3_000L || values.any { it.hidden?.isNotEmpty() == true }) return false
        retried = true
        return true
    }
}
