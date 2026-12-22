package org.telegram.friends

// Tune the track's restart threshold using real underruns. A long interval
// without packets may be a muted sender, so it does not increase latency.
internal class AudioPlayout {
    var prefill = 2
        private set
    private var lastArrival = -1L
    private var quietSince = -1L
    private var underruns = 0

    fun observe(arrival: Long, count: Int): Boolean {
        val previous = prefill
        val gap = arrival - lastArrival
        if (lastArrival < 0 || gap >= MAX_DELAY || count < underruns) {
            quietSince = arrival
        } else if (count > underruns) {
            prefill = (prefill + 1).coerceAtMost(5)
            quietSince = arrival
        } else if (arrival - quietSince >= 4000) {
            prefill = (prefill - 1).coerceAtLeast(2)
            quietSince = arrival
        }
        lastArrival = arrival
        underruns = count
        return prefill != previous
    }

    fun tooLate(ageMs: Long, queuedSamples: Long): Boolean =
        ageMs + queuedSamples.coerceAtLeast(0) * 1000 / SAMPLE_HZ + FRAME_MS > MAX_DELAY

    private companion object { const val MAX_DELAY = 160L }
}
