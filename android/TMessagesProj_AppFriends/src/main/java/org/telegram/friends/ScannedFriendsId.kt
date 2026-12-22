package org.telegram.friends

import java.io.IOException
import java.security.MessageDigest
import java.text.Normalizer
import java.util.Locale

// Source and digest are shared with szfriends-identity/src/friends_id.rs. Fail closed if
// Android packaging loses the resource, or the app and helper disagree on the v1 list.
private object FriendsWords {
    private const val SHA256 = "feb7e254b1a9668501e52a3277de505c9982d69af54fe0f2ac55c2a7f5de857e"

    private fun load(): Set<String> {
        val stream = javaClass.getResourceAsStream("/friends-id-words-v1.txt") ?: return emptySet()
        val words = stream.bufferedReader(Charsets.US_ASCII).useLines { lines ->
            lines.dropWhile { it.startsWith('#') }.toList()
        }
        if (words.size != 2048) return emptySet()
        val content = words.joinToString("\n", postfix = "\n").toByteArray(Charsets.US_ASCII)
        val digest = MessageDigest.getInstance("SHA-256").digest(content)
        if (digest.joinToString("") { "%02x".format(Locale.ROOT, it) } != SHA256) return emptySet()
        return words.toHashSet()
    }

    private val words = try { load() } catch (_: IOException) { emptySet() }
    private val byShape = words.groupBy(::shape)

    // Only common optical confusions. Never use nearest-word or prefix matching.
    private fun shape(word: String): String = word.replace("rn", "m").map {
        when (it) {
            '0' -> 'o'
            '1', '|', 'l' -> 'i'
            '5' -> 's'
            '8' -> 'b'
            else -> it
        }
    }.joinToString("")

    fun contains(word: String) = word in words

    fun matches(word: String): List<String> = when {
        word in words -> listOf(word)
        word.length !in 3..16 -> emptyList()
        else -> byShape[shape(word)].orEmpty()
    }
}

private val plainHandle = Regex("@[a-z]{3,8}(?:-[a-z]{3,8}){1,2}")
private val wrappedDash = Regex("""[-\u2010-\u2015\u2212] *[\r\n]+ *""")
private val idLabel = Regex("""^(?:(?:your|my|their|sz chat) +)?(?:friends? +)?[i1l]d\b *:? *""")
private val separator = Regex("""[-._\u2010-\u2015\u2212。・]+""")
private val gap = Regex(" +")
private val opticalWord = Regex("[a-z0158|]{3,16}")
private val buttonLabels = setOf("send request", "friend request", "camera gallery")
private val uriScheme = Regex("""^[a-z][a-z0-9+.-]*:""")

/**
 * Return a single candidate to review in the ID field. A scan is not proof of identity.
 * Only plain ID codes are supported. Never reinterpret a link, keyed invitation or contact card
 * as a request by ID, which would silently lose the stronger binding of a verified invitation.
 */
internal fun scannedFriendsId(value: String): String? {
    if (value.isEmpty() || value.length > 4096) return null
    // A standalone @ handle must be a complete ID, with no OCR repair or URL parsing.
    if ('@' in value) {
        val handle = value.trim { it in " \t\r\n" }.lowercase(Locale.ROOT)
        if (value.length > 256 || !plainHandle.matches(handle)) return null
        return handle.drop(1).takeIf { it.split('-').all(FriendsWords::contains) }
    }
    val text = Normalizer.normalize(value, Normalizer.Form.NFKC).lowercase(Locale.ROOT)
    if (text.any { it in "/\\@%=&?#{}<>" || it.category == CharCategory.FORMAT ||
            (it.isISOControl() && it !in "\t\n\r") }) return null

    val raw = wrappedDash.replace(text.replace('\t', ' '), "-")
        .lineSequence().filterNot { it.isBlank() }.toList()
    // An isolated ID may be split over the words. Never combine whole UI lines into one.
    val lines = if (raw.size in 2..3 && raw.all { opticalWord.matches(it.trim()) }) {
        listOf(raw.joinToString(" "))
    } else raw
    var labeled = false
    var result: String? = null
    for (line in lines) {
        if (line.length > 256) {
            labeled = false
            continue
        }
        val content = gap.replace(line.trim(), " ")
        val label = idLabel.find(content)
        val candidate = content.substring(label?.value?.length ?: 0)
        val hasLabel = labeled || label != null
        labeled = label != null && candidate.isEmpty()
        if (candidate.isEmpty()) continue
        if (uriScheme.containsMatchIn(candidate)) return null
        // Do not mine adjacent dictionary words from sentences, names or button labels.
        // Even "Send request" consists of two valid words from the official list.
        if (candidate.trimEnd('.') in buttonLabels) continue
        if (!hasLabel && lines.size > 1 && !separator.containsMatchIn(candidate)) continue

        val parts = gap.split(separator.replace(candidate, " ").trim())
        if (parts.size !in 2..3 || !parts.all(opticalWord::matches)) continue
        val alternatives = parts.map(FriendsWords::matches)
        if (alternatives.any { it.isEmpty() }) continue
        if (alternatives.any { it.size != 1 }) return null
        val id = alternatives.joinToString("-") { it.single() }
        if (result != null && result != id) return null
        result = id
    }
    return result
}
