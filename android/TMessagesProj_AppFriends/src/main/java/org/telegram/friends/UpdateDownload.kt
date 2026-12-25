package org.telegram.friends

import kotlinx.coroutines.*
import java.io.File
import java.io.IOException
import java.io.RandomAccessFile
import java.net.HttpURLConnection
import java.nio.ByteBuffer
import kotlin.coroutines.cancellation.CancellationException

// The package comes from all sources at once, in pieces at fixed places, as aria2 splits a file. A source takes the next
// piece as soon as it has finished one, so that a fast one does more. Whatever arrives, the whole file is checked against
// the signed manifest afterwards.

private const val PIECE = 4L * 1024 * 1024
private const val CONNECTIONS = 2
private const val FAILURES = 2
internal const val MARGIN = 8L * 1024 * 1024

internal class NoSpaceLeft : IOException("Storage")
/** Every source is out, and one of them doesn't answer ranges as it should. */
internal class WrongAnswer : IOException("Range")

/** How far a download is. [speed] in bytes a second, once it is known. [still]: nothing has come for a while. */
internal data class Pace(val got: Long, val speed: Long? = null, val still: Boolean = false)

internal class Meter {
    private val began = now()
    private val seen = ArrayDeque<Pair<Long, Long>>()
    private var newest = began
    fun at(got: Long): Pace {
        val time = now()
        if (seen.isNotEmpty() && got > seen.last().second) newest = time
        if (seen.isEmpty() || time - seen.last().first >= 250 || got > seen.last().second) seen += time to got
        while (seen.size > 2 && time - seen[1].first >= 5_000) seen.removeFirst()
        val (since, before) = seen.first()
        val still = time - newest >= 5_000
        return Pace(got, if (time - since < 3_000 || time - newest >= 1_500 || got <= before) null else (got - before) * 1000 / (time - since), still)
    }
    companion object { fun now() = System.nanoTime() / 1_000_000 }
}

/** Fetches [parcel] into [part]. [list] holds how much of every piece is there, so that a break costs nothing. */
internal class PieceDownload(private val parcel: Parcel, private val part: File, private val list: File) {
    private class Lane(val source: GitHubRelease) {
        var failures = 0
        var failed = Long.MIN_VALUE
        var out = false
        var wrong = false
        var second = false
        /** Bytes a second of one connection, as last measured. */
        var speed: Double? = null
    }
    private class Fetch(val lane: Lane, val piece: Int, val from: Long) {
        val began = Meter.now()
        var at = from
        var ended = false
        var http: HttpURLConnection? = null
        fun speed() = (at - from) * 1000.0 / (Meter.now() - began).coerceAtLeast(1)
    }

    private val got = LongArray(((parcel.size + PIECE - 1) / PIECE).toInt())
    private val fetches = mutableListOf<Fetch>()
    private val file by lazy { RandomAccessFile(part, "rw") }
    /** Something has arrived in this run. */
    @Volatile var came = false
        private set
    private var broken: IOException? = null
    private var over = false

    private fun length(piece: Int) = minOf(PIECE, parcel.size - piece * PIECE)
    private fun complete() = got.indices.all { got[it] == length(it) }

    private fun load() {
        val saved = runCatching {
            val (name, sizes) = list.readLines()
            sizes.split(' ').map(String::toLong).takeIf { row ->
                name == "${parcel.sha256} $PIECE" && part.length() == parcel.size && row.size == got.size &&
                    row.indices.all { row[it] in 0..length(it) }
            }
        }.getOrNull()
        if (saved != null) saved.forEachIndexed { i, bytes -> got[i] = bytes }
        else if (part.exists() && !part.delete()) throw IOException("Cannot reset partial download")
    }

    /** How much of it is here from before. */
    fun here(): Long = runCatching { load(); got.sum() }.getOrDefault(0)

    private fun save() {
        val row = synchronized(this) { got.joinToString(" ") }
        // The bytes first: the list must never name some that aren't there.
        file.channel.force(false)
        val next = File(list.path + ".new")
        next.writeText("${parcel.sha256} $PIECE\n$row")
        if (!next.renameTo(list)) throw IOException()
    }

    suspend fun run(sources: List<GitHubRelease>, active: () -> Boolean, report: (Pace) -> Unit) {
        load()
        val had = got.sum()
        if (part.parentFile!!.usableSpace < parcel.size - had + MARGIN) throw NoSpaceLeft()
        val lanes = sources.map(::Lane)
        val meter = Meter()
        // Nobody waits for these: one can hang in a name lookup when all the pieces are long there.
        val work = CoroutineScope(SupervisorJob() + Dispatchers.IO)
        try {
            if (file.length() != parcel.size) file.setLength(parcel.size)
            lanes.forEach { lane -> work.launch { work(lane, work) } }
            var saved = Meter.now()
            while (true) {
                currentCoroutineContext().ensureActive()
                if (!active()) throw CancellationException()
                val sum = synchronized(this) {
                    broken?.let { throw it }
                    if (complete()) return
                    if (lanes.all { it.out }) throw if (!came && lanes.any { it.wrong }) WrongAnswer() else IOException("Interrupted")
                    got.sum()
                }
                report(meter.at(sum))
                if (Meter.now() - saved >= 2_000) {
                    save()
                    saved = Meter.now()
                }
                delay(100)
            }
        } finally {
            val left = synchronized(this) { over = true; fetches.mapNotNull { it.http } }
            work.cancel()
            left.forEach { runCatching { it.disconnect() } }
            runCatching { save() }
            runCatching { file.close() }
        }
    }

    private suspend fun work(lane: Lane, scope: CoroutineScope) {
        while (true) {
            val fetch = synchronized(this) {
                if (over || lane.out) return
                next(lane)?.also { fetches += it }
            }
            if (fetch == null) {
                delay(250)
                continue
            }
            // An error of the system's own HTTP code must not end the app either.
            val problem = try { receive(fetch); null } catch (e: CancellationException) { throw e } catch (e: Throwable) { e }
            val more = synchronized(this) {
                fetches -= fetch
                if (over) return
                if (problem == null || fetch.ended) {
                    lane.failures = 0
                    // Only for a source that has shown that it answers well.
                    val first = problem == null && !lane.second && CONNECTIONS > 1
                    if (first) lane.second = true
                    first
                } else {
                    // Two connections that break together are one failure.
                    if (fetch.began >= lane.failed) {
                        lane.failures++
                        lane.failed = Meter.now()
                    }
                    if (problem is WrongAnswer || problem is UntrustedUpdate) lane.wrong = true
                    if (lane.wrong || problem is java.io.FileNotFoundException || lane.failures >= FAILURES) lane.out = true
                    false
                }
            }
            if (more) scope.launch { work(lane, scope) }
            if (problem != null && !fetch.ended) {
                runCatching { fetch.http?.disconnect() }
                delay(1_000)
            }
        }
    }

    /** A piece that nobody fetches; at the end one that is slow elsewhere, if this source promises to be faster. */
    private fun next(lane: Lane): Fetch? {
        val missing = got.indices.filter { got[it] < length(it) }
        missing.firstOrNull { piece -> fetches.none { it.piece == piece } }?.let { return Fetch(lane, it, got[it]) }
        fun seconds(piece: Int, speed: Double) = (length(piece) - got[piece]) / speed.coerceAtLeast(1.0)
        return missing.mapNotNull { piece ->
            val here = fetches.filter { it.piece == piece }
            if (here.any { it.lane === lane }) return@mapNotNull null
            // One that has only just begun is judged by what its source did before.
            val wait = here.minOf { seconds(piece, if (Meter.now() - it.began >= 3_000) it.speed() else it.lane.speed ?: Double.MAX_VALUE) }
            if (wait > 3 && lane.speed?.let { seconds(piece, it) < wait } != false) piece to wait else null
        }.maxByOrNull { it.second }?.first?.let { Fetch(lane, it, got[it]) }
    }

    private fun receive(fetch: Fetch) {
        val start = fetch.piece * PIECE
        val last = start + length(fetch.piece) - 1
        val http = fetch.lane.source.piece(start + fetch.from, last, parcel) { http ->
            synchronized(this) {
                if (over || fetch.ended) throw IOException("Ended")
                fetch.http = http
            }
        }
        http.inputStream.use { input ->
            val bytes = ByteArray(64 * 1024)
            while (true) {
                val n = input.read(bytes, 0, minOf(bytes.size.toLong(), length(fetch.piece) - fetch.at + 1).toInt())
                if (n < 0) break
                if (fetch.at + n > length(fetch.piece)) throw WrongAnswer()
                val others = synchronized(this) {
                    if (over || fetch.ended) throw IOException("Ended")
                    try {
                        val data = ByteBuffer.wrap(bytes, 0, n)
                        while (data.hasRemaining()) file.channel.write(data, start + fetch.at + data.position())
                    } catch (e: IOException) {
                        broken = if (part.parentFile!!.usableSpace < MARGIN) NoSpaceLeft() else e
                        throw e
                    }
                    fetch.at += n
                    came = true
                    got[fetch.piece] = maxOf(got[fetch.piece], fetch.at)
                    if (fetch.at < length(fetch.piece)) emptyList()
                    else fetches.filter { it !== fetch && it.piece == fetch.piece }.onEach { it.ended = true }.mapNotNull { it.http }
                }
                others.forEach { runCatching { it.disconnect() } }
            }
        }
        if (fetch.at != length(fetch.piece)) throw IOException("Interrupted")
        synchronized(this) { fetch.lane.speed = fetch.speed() }
    }
}
