package org.telegram.friends

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import java.text.Normalizer
import java.util.Locale

/** From this many entries on, a list that a person picks from has a search field. */
internal const val SEARCH_FROM = 6

private val marks = Regex("\\p{Mn}+")

/** Without capitals and accents, so that "eric" finds "Éric". */
internal fun plain(text: String): String =
    Normalizer.normalize(text, Normalizer.Form.NFKD).replace(marks, "").lowercase(Locale.ROOT)

/** Each word of [query] is somewhere in [texts], as it is written or, for Chinese, as it is spoken. */
internal fun found(query: String, vararg texts: String): Boolean = found(query, texts) { word -> texts.any { SpokenNames.find(word, it) } }

/** Each word of [query] is written somewhere in [texts]. */
internal fun foundWritten(query: String, vararg texts: String): Boolean = found(query, texts) { false }

private inline fun found(query: String, texts: Array<out String>, spoken: (String) -> Boolean): Boolean {
    val words = plain(query).split(' ').filter(String::isNotEmpty)
    if (words.isEmpty()) return true
    val all = texts.joinToString(" ", transform = ::plain)
    return words.all { it in all || spoken(it) }
}

/** Match each distinct personal tag once per query, using the same rules as a name.
 * The input is the account's tag snapshot, never the chat history or address book. */
@Composable
internal fun matchingTags(query: String?, tags: Map<String, List<String>>): Map<String, String> =
    androidx.compose.runtime.remember(query, tags) {
        val words = query.orEmpty().trim()
        if (words.isEmpty() || tags.isEmpty()) return@remember emptyMap<String, String>()
        val matches = mutableMapOf<String, Boolean>()
        buildMap<String, String> {
            for ((ref, names) in tags) {
                val name = names.firstOrNull { matches.getOrPut(it) { found(words, it) } } ?: continue
                if (ref.isNotBlank()) put(ref, name)
            }
        }
    }

/** The search field above a list. [count] is the size of the whole list: a short one needs no search. */
@Composable
internal fun ListSearch(query: String, count: Int, modifier: Modifier = Modifier, hint: String = "Search",
                        enabled: Boolean = true, change: (String) -> Unit) {
    if (count < SEARCH_FROM && query.isEmpty()) return
    val text = Tones.text.now
    val keyboard = LocalSoftwareKeyboardController.current
    BasicTextField(query, { change(it.take(120)) }, modifier.fillMaxWidth(), enabled, Texts.search.copy(color = text),
        KeyboardOptions(imeAction = ImeAction.Search), KeyboardActions(onSearch = { keyboard?.hide() }), singleLine = true, cursorBrush = SolidColor(Tones.accent.now)) { field ->
        Row(Modifier.fillMaxWidth().heightIn(min = Sizes.search).background(text.copy(alpha = if (LocalAppearance.current.dark) .07f else .05f), CircleShape),
            verticalAlignment = Alignment.CenterVertically) {
            Icon(painterResource(R.drawable.outline_search_1_24), null, Modifier.padding(horizontal = 12.dp).size(24.dp), tint = text.copy(alpha = .5f))
            Box(Modifier.weight(1f).padding(vertical = 8.dp), Alignment.CenterStart) {
                if (query.isEmpty()) Text(hint.asLabel(), style = Texts.search, color = text.copy(alpha = .5f), maxLines = 1, overflow = TextOverflow.Ellipsis)
                field()
            }
            if (query.isEmpty()) Spacer(Modifier.width(12.dp))
            else Box(Modifier.size(48.dp, Sizes.search).clip(CircleShape).clickable(enabled, "Clear search", Role.Button) { change("") }, Alignment.Center) {
                Icon(painterResource(R.drawable.miniplayer_close), "Clear search", tint = text.copy(alpha = .5f))
            }
        }
    }
}

@Composable
internal fun NothingFound(modifier: Modifier = Modifier) =
    Text("Nothing found", modifier.padding(vertical = 12.dp), color = MaterialTheme.colorScheme.onSurfaceVariant)
