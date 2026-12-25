package org.telegram.friends

import java.text.Normalizer
import java.util.Locale

// What may be done without a question only because the person asked for exactly it. A part of what they wrote is somebody
// or something else: of "launch-oink-tree" the first two words are the Friends ID of a stranger.

// Chinese, Japanese, Thai and its neighbours have no spaces between words.
private fun Char.joined() = isLetterOrDigit() && code < 0x2E80 && code !in 0x0E00..0x0EFF && code !in 0x1000..0x109F && code !in 0x1780..0x17FF

/** Whether [part] is in [text] as something of its own, not inside a longer word or name. Both come from [plain]. */
internal fun standsIn(text: String, part: String) = place(text, part, 0) >= 0

/** [text] without [part] wherever that stands by itself. */
internal fun without(text: String, part: String): String {
    var rest = text
    var at = place(rest, part, 0)
    while (at >= 0) {
        rest = rest.replaceRange(at, at + part.length, "\n")
        at = place(rest, part, at + 1)
    }
    return rest
}

private fun place(text: String, part: String, from: Int): Int {
    if (part.isEmpty()) return -1
    var at = text.indexOf(part, from)
    while (at >= 0) {
        val end = at + part.length
        fun runsOn(edge: Char, next: Char?, beyond: Char?) = edge.joined() && next != null &&
            (next.joined() || next in "-_@\u2010\u2011" && beyond?.joined() == true)
        if (!runsOn(part.first(), text.getOrNull(at - 1), text.getOrNull(at - 2)) && !runsOn(part.last(), text.getOrNull(end), text.getOrNull(end + 1))) return at
        at = text.indexOf(part, at + 1)
    }
    return -1
}

/** Pieces of [text] that could be an address or an ID, as they were written, without what ends a sentence. */
private fun pieces(text: String) = Regex("[^\\s,;\"“”„«»‘’<>()\\[\\]{}\\u2E80-\\uFFFF]+").findAll(text).map { it.value.trimEnd('.', ':', '!', '?') }.filter { it.isNotEmpty() }.toList()

/** Whether the person wrote this [address], as [WebFetch.address] gives it, and not one that only contains it. */
internal fun wroteAddress(words: String, address: String) = pieces(words).any { WebFetch.address(it)?.trimEnd('/') == address.trimEnd('/') }

private val idJoins = Regex("[-._\u2010-\u2015\u2212]+")
private fun folded(text: String) = Normalizer.normalize(text, Normalizer.Form.NFKC).lowercase(Locale.ROOT)
private fun idWords(piece: String) = piece.removePrefix("@").split(idJoins).filter { it.isNotEmpty() }
private fun isId(words: List<String>) = scannedFriendsId("@" + words.joinToString("-")) != null

/** [id] is for the friend request. [exact]: it stands in the person's message whole, so nobody else can be meant. */
internal class WrittenId(val id: String, val exact: Boolean)

/** The Friends ID the person means where the model gives [raw]. Null if they didn't write it. */
internal fun writtenId(words: String, raw: String): WrittenId? {
    val given = idWords(folded(raw).trim().replace(Regex("\\s+"), "-"))
    if (!isId(given)) return null
    val id = given.joinToString("-")
    fun List<String>.has(part: List<String>) = windowed(part.size).any { it == part }
    // One that goes on in the next line is one.
    val written = pieces(folded(words).replace(Regex("(?<=[a-z][-\u2010-\u2015\u2212])\\s+"), ""))
    // In a link or a mail address it isn't an ID by itself.
    val alone = written.filter { '/' !in it && '@' !in it.drop(1) }.flatMap { it.split(':', '=') }
        .filter { it.isNotEmpty() && (it.first() == '@' || it.first().isLetterOrDigit()) && it.last().isLetterOrDigit() }.map(::idWords)
    val all = written.flatMap { it.split(Regex("[^\\p{L}\\p{N}._\u2010-\u2015\u2212-]+")) }.map(::idWords).filter { it.isNotEmpty() }
    // What the person joined counts only as a whole, also with a slip in it: a part of it is somebody else.
    val longer = all.filter { it.size > given.size && it.has(given) }
    fun goesOn(first: Int, last: Int) = first > 0 && isId(all[first - 1] + given) || last < all.lastIndex && isId(given + all[last + 1])
    // With its hyphens. After two words the next one could be the third with a slip in it: "launch-oink treee".
    fun whole(): Boolean {
        val own = folded(words)
        val places = Regex("(?<![\\p{L}\\p{N}])" + given.joinToString("[-\u2010-\u2015\u2212]+") + "(?![\\p{L}\\p{N}])").findAll(own).toList()
        return places.isNotEmpty() && (given.size > 2 || places.none { Regex("[\\s\u2010-\u2015\u2212-]+[a-z]").matchesAt(own, it.range.last + 1) })
    }
    if (given in alone) return WrittenId(id, exact = longer.isEmpty() && whole() && all.indices.none { all[it] == given && goesOn(it, it) })
    if (longer.isNotEmpty()) return longer.firstOrNull(::isId)?.let { WrittenId(it.joinToString("-"), exact = false) }
    if (given in all) return WrittenId(id, exact = false)
    // Written with spaces: not if it could go on in the word beside it.
    for (first in all.indices) for (last in first + 1 until minOf(all.size, first + given.size)) if (all.subList(first, last + 1).flatten() == given) {
        if (goesOn(first, last)) return null
        return WrittenId(id, exact = false)
    }
    return null
}
