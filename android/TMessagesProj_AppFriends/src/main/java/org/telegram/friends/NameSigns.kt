package org.telegram.friends

import android.graphics.Paint
import android.icu.text.BreakIterator
import android.util.LruCache
import org.json.JSONObject

private val pen = Paint()
private val known = LruCache<String, String>(1000)
private val gaps = Regex(" {2,}")

/** Signs that can be missing in the phone's fonts: symbols, emoji and what only some makers' own fonts have. */
private fun doubtful(c: Char) = c in '\u2190'..'\u2BFF' || c in '\uD800'..'\uF8FF'

/**
 * As it is drawn: without the signs that this phone could only show as an empty box, such as an emoji newer than its fonts
 * or a sign that exists only in another maker's font. For the screen alone, never for what is kept, sent or looked up.
 * Letters always stay, and so does a text that would have nothing left.
 */
internal fun String.legible(): String {
    if (none(::doubtful)) return this
    known[this]?.let { return it }
    return without().also { known.put(this, it) }
}

/** The letters of a round picture without a photo, drawn as the name is. */
internal fun legibleFace(avatar: JSONObject?): JSONObject? {
    val letters = avatar?.string("initials").orEmpty()
    val drawn = letters.legible()
    return if (drawn == letters) avatar else JSONObject(avatar.toString()).put("initials", drawn)
}

private fun String.without(): String {
    val kept = StringBuilder()
    var gone = false
    val signs = BreakIterator.getCharacterInstance().also { it.setText(this) }
    var from = signs.first()
    var to = signs.next()
    while (to != BreakIterator.DONE) {
        val sign = substring(from, to)
        if (sign.none(::doubtful) || pen.hasGlyph(sign)) kept.append(sign)
        else {
            val parts = sign.codePoints().toArray()
            if (parts.none(::missing)) kept.append(sign)
            else {
                gone = true
                // Joined of several: without its first part the rest, such as a skin tone, means nothing.
                if (!missing(parts[0])) parts.filterNot { joins(it) || missing(it) }.forEach(kept::appendCodePoint)
            }
        }
        from = to
        to = signs.next()
    }
    return if (!gone) this else kept.toString().replace(gaps, " ").trim().ifEmpty { this }
}

private fun joins(sign: Int) = sign == 0x200D || sign == 0xFE0E || sign == 0xFE0F

private fun missing(sign: Int) = !joins(sign) && sign !in 0x20000..0x3FFFF && when (Character.getType(sign).toByte()) {
    Character.PRIVATE_USE, Character.UNASSIGNED, Character.OTHER_SYMBOL, Character.MODIFIER_SYMBOL -> !pen.hasGlyph(String(Character.toChars(sign)))
    else -> false
}
