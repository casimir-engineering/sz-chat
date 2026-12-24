package org.telegram.friends

import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import java.text.Normalizer
import java.util.Locale

/** From this many entries on, a list that a person picks from has a search field. */
internal const val SEARCH_FROM = 6

private val marks = Regex("\\p{Mn}+")

/** Without capitals and accents, so that "eric" finds "Éric". */
internal fun plain(text: String): String =
    Normalizer.normalize(text, Normalizer.Form.NFKD).replace(marks, "").lowercase(Locale.ROOT)

/** Each word of [query] is somewhere in [texts]. */
internal fun found(query: String, vararg texts: String): Boolean {
    val words = plain(query).split(' ').filter(String::isNotEmpty)
    if (words.isEmpty()) return true
    val all = texts.joinToString(" ", transform = ::plain)
    return words.all { it in all }
}

/** The search field above a list. [count] is the size of the whole list: a short one needs no search. */
@Composable
internal fun ListSearch(query: String, count: Int, modifier: Modifier = Modifier, hint: String = "Search",
                        enabled: Boolean = true, change: (String) -> Unit) {
    if (count < SEARCH_FROM && query.isEmpty()) return
    OutlinedTextField(query, { change(it.take(120)) }, modifier.fillMaxWidth(), enabled, placeholder = { Text(hint.asLabel()) },
        singleLine = true, shape = CircleShape)
}

@Composable
internal fun NothingFound(modifier: Modifier = Modifier) =
    Text("Nothing found", modifier.padding(vertical = 12.dp), color = MaterialTheme.colorScheme.onSurfaceVariant)
