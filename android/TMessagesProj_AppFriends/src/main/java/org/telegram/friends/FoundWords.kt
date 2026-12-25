package org.telegram.friends

import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import java.text.Normalizer

/** The words somebody searches a chat for, and the message of the match they are at. */
internal class Found(val terms: List<String>, val item: String) {
    fun within(text: String): Boolean {
        if (text.isEmpty()) return false
        val plain = simple(text)
        return terms.all { it in plain }
    }

    fun places(text: String): List<IntRange> {
        val plain = simple(text)
        return terms.flatMap { term -> generateSequence(plain.indexOf(term).takeIf { it >= 0 }) { last ->
            plain.indexOf(term, last + term.length).takeIf { it >= 0 }
        }.map { it until it + term.length } }
    }
}

/** While the next answer is on its way, the words of the last one stay marked: messages must not change with every letter typed. */
@Composable
internal fun rememberFound(search: HistorySearch): Found? {
    val last = remember(search) { arrayOfNulls<Found>(1) }
    val input = search.input.orEmpty()
    val item = search.hits.getOrNull(search.index)?.string("message_id")
    if (item == null || search.loading) return last[0].takeIf { search.loading && input.isNotBlank() }
    return remember(input, item) { Found(terms(input), item).takeIf { it.terms.isNotEmpty() } }
        .also { last[0] = it }
}

private fun terms(input: String) = simple(input).split(Regex("\\s+")).filter { it.isNotEmpty() }.distinct()

/** A line of the search over all chats, with the words of [input] marked in it, but not in its first [name] letters: who wrote it. */
internal fun withFound(line: String, input: String, name: Int, color: Color): AnnotatedString = buildAnnotatedString {
    append(line)
    if (input.isNotBlank()) for (place in Found(terms(input), "").places(line)) {
        if (place.first >= name) addStyle(SpanStyle(color, fontWeight = FontWeight.Medium), place.first, place.last + 1)
    }
}

/** Letters without their accents, all small, each in its own place, so that a place here is one in [text] as well. */
private fun simple(text: String): String = buildString(text.length) {
    for (letter in text) append(when (letter) {
        in '\u00c0'..'\u052f', in '\u1e00'..'\u1fff' -> Normalizer.normalize(letter.toString(), Normalizer.Form.NFD)[0].lowercaseChar()
        in '\uff01'..'\uff5e' -> (letter - 0xfee0).lowercaseChar()
        else -> letter.lowercaseChar()
    })
}
