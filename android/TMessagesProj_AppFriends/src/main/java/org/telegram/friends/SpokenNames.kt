package org.telegram.friends

import app.shenzhen.friends.plugin.FriendsHost
import java.util.Arrays
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.withContext

/** Finds Chinese names by how they are spoken, the same as the library's `names.rs`: "zhangsan", "zs" and "zhangs" find 张三. */
internal object SpokenNames {
    /** Every character with its readings, in the order of the characters. */
    private class Table(val signs: IntArray, val said: Array<Array<String>>)
    @Volatile private var table: Table? = null
    private val loaded = MutableStateFlow(false)
    val ready = loaded.asStateFlow()

    /** Once per start. Until then, and with a library that doesn't know it, names are found as they are written. */
    suspend fun load() {
        if (table != null) return
        try {
            val lines = FriendsHost.call("name_readings").getString("readings")
            table = withContext(Dispatchers.Default) { read(lines) }
            loaded.value = true
        } catch (e: CancellationException) { throw e } catch (_: Exception) {}
    }

    /** Lines such as "zeng,ceng:曾". */
    private fun read(lines: String): Table {
        val all = ArrayList<Pair<Int, Array<String>>>(42_000)
        for (line in lines.lineSequence()) {
            val end = line.indexOf(':')
            if (end < 1) continue
            val said = line.substring(0, end).split(',').toTypedArray()
            var at = end + 1
            while (at < line.length) { val sign = line.codePointAt(at); all += sign to said; at += Character.charCount(sign) }
        }
        all.sortBy { it.first }
        return Table(IntArray(all.size) { all[it].first }, Array(all.size) { all[it].second })
    }

    /** Whether [word], one typed word after [plain], is how a part of [text] is spoken. */
    fun find(word: String, text: String): Boolean {
        val table = table ?: return false
        if (text.none { it >= '\u3007' }) return false
        val typed = word.replace("'", "").replace("’", "")
        if (typed.length !in 1..60 || typed.none { it in 'a'..'z' }) return false
        val signs = text.codePoints().toArray()
        val said = Array(signs.size) { n -> Arrays.binarySearch(table.signs, signs[n]).let { if (it < 0) null else table.said[it] } }
        if (said.all { it == null }) return false
        val written = Array(signs.size) { plain(String(Character.toChars(signs[it]))).replace("'", "").replace("’", "") }
        return signs.indices.any { from(it, typed, written, said) }
    }

    /** How far [typed] goes with [part] from [at] on: to the end of either. Nowhere: 0. */
    private fun step(typed: String, at: Int, part: String, length: Int, spoken: Boolean): Long {
        var to = at
        for (n in 0 until length) {
            if (to == typed.length) break
            if (typed[to] != part[n] && !(spoken && part[n] == 'v' && typed[to] == 'u')) return 0
            to++
        }
        return if (to > at) 1L shl to else 0
    }

    private fun from(first: Int, typed: String, written: Array<String>, said: Array<Array<String>?>): Boolean {
        // The places in the word up to which the characters so far may have come, as bits.
        var reached = 1L
        var chinese = false
        for (n in first until written.size) {
            var next = 0L
            for (at in typed.indices) if (reached ushr at and 1L == 1L) {
                next = next or step(typed, at, written[n], written[n].length, false)
                said[n]?.forEach {
                    next = next or step(typed, at, it, it.length, true) or step(typed, at, it, 1, true)
                    if (it.length > 1 && it[1] == 'h') next = next or step(typed, at, it, 2, true)
                }
            }
            if (next ushr typed.length and 1L == 1L) return true
            // What stands between two characters or beside one: 张 三, 李·John.
            val between = written[n].none(Char::isLetterOrDigit) && said[n] == null
            if (n > first && between && (written[n].isEmpty() || chinese || beside(n + 1, written, said))) next = next or reached
            else chinese = said[n] != null
            if (next == 0L) return false
            reached = next
        }
        return false
    }

    /** Whether the next letter from [at] on is a Chinese one. */
    private fun beside(at: Int, written: Array<String>, said: Array<Array<String>?>): Boolean {
        for (n in at until written.size) if (said[n] != null) return true else if (written[n].any(Char::isLetterOrDigit)) return false
        return false
    }
}
