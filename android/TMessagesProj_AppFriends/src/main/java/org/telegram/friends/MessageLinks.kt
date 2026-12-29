package org.telegram.friends

import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.widget.Toast

/** With a [place] it leads to a map, and [address] is only what the place is asked for. */
internal data class MessageLink(val start: Int, val end: Int, val address: String, val place: MessagePlace? = null)

// Chinese text often follows a link without a space, so a link ends at the first Chinese character or mark.
private const val PART = """[^\s<>"“”‘’«»\p{IsHan}\u3000-\u303f\uff00-\uffef]"""
// Long messages of only such signs must not take seconds: a mail address is tried once from its first sign, not again from
// each one in it, and a website has 20 parts at most.
private val linkForm = Regex(
    // Written out in full, it is one wherever it stands. With www. and for mail it begins a word or follows a Chinese
    // character. A bare name only begins a word: after Chinese it is as often a file (v2.ai) or the rest of an address.
    """https?://$PART+|(?:(?<=\p{IsHan})|(?<![\p{L}\p{N}@./_-]))(?:www\.$PART+|""" +
        """(?<![%+])[a-z0-9._%+-]+@(?:[a-z0-9-]+\.)+[a-z]{2,})|""" +
        """(?<![\p{L}\p{N}@./_-])(?:[a-z0-9](?:[a-z0-9-]*[a-z0-9])?\.){1,20}(?:com|cn|org|net|io|dev|app|ai|inc|co|me|hk|fr|de|eu|uk|us)(?![a-z0-9.-]*[a-z0-9@])(?:[/?#]$PART*)?""",
    RegexOption.IGNORE_CASE)

/** The web and mail addresses in a message, without the marks that end a sentence. */
internal fun messageLinks(text: String): List<MessageLink> {
    if ('.' !in text && "://" !in text) return emptyList()
    return linkForm.findAll(text).mapNotNull { match ->
        val whole = match.value
        val left = "()[]{}".associateWithTo(HashMap()) { sign -> whole.count { it == sign } }
        var end = whole.length
        while (end > 0) {
            val last = whole[end - 1]
            val opens = when (last) { ')' -> '('; ']' -> '['; '}' -> '{'; else -> null }
            if (last !in ".,;:!?'*…" && (opens == null || left.getValue(last) <= left.getValue(opens))) break
            left.computeIfPresent(last) { _, count -> count - 1 }
            end--
        }
        val shown = whole.substring(0, end)
        val address = when {
            shown.startsWith("http://", true) || shown.startsWith("https://", true) -> shown
            '@' in shown && '/' !in shown -> "mailto:$shown"
            else -> "https://$shown"
        }
        if (shown.length < 4 || Uri.parse(address).let { it.scheme != "mailto" && it.host.isNullOrBlank() }) null
        else MessageLink(match.range.first, match.range.first + shown.length, address)
    }.toList()
}

internal fun openLink(context: Context, address: String) {
    // The phone's own app shows the number. Only a tap there calls it.
    val number = address.startsWith("tel:")
    try {
        context.startActivity(if (number) Intent(Intent.ACTION_DIAL, Uri.parse(address))
            else Intent(Intent.ACTION_VIEW, Uri.parse(address).normalizeScheme()).addCategory(Intent.CATEGORY_BROWSABLE))
    } catch (_: ActivityNotFoundException) {
        Toast.makeText(context, if (number) "No app on this phone can call this number." else "No app can open this link.", Toast.LENGTH_SHORT).show()
    }
}
