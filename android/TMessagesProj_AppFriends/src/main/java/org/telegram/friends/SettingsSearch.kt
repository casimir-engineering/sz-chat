package org.telegram.friends

import android.os.SystemClock
import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.json.JSONObject

// The search on the page Settings, as Telegram has it (ProfileActivity.SearchAdapter, SettingsSearchCell): results with the pages
// above them, and a tap opens the page at the row and marks it. What can be found is in SettingsTable.kt.

/** The words looked for. Kept while a result is open, so that Back leads to the results again. */
internal class SettingsSearch {
    var words by mutableStateOf("")
        private set
    /** A row of the page Settings itself is shown instead of the results. */
    var showing by mutableStateOf(false)
        private set
    val scroll = ScrollState(0)
    /** What could be found last. Shown until everything has been asked again, so that the results stay in their place. */
    var table: List<SettingsEntry>? = null
    val active get() = words.isNotBlank()

    fun edit(next: String) { words = next; showing = false }
    fun show(row: String) { FoundRow.look(SettingsPlace.MAIN, row); showing = true }
    fun back() { FoundRow.forget(); if (showing) showing = false else words = "" }
}

/** The row that a result leads to. */
internal object FoundRow {
    var title by mutableStateOf<String?>(null)
        private set
    private var place: SettingsPlace? = null
    private var since = 0L

    fun look(place: SettingsPlace, title: String?) {
        this.place = place
        this.title = title
        since = SystemClock.elapsedRealtime()
    }
    fun forget() { place = null; title = null }
    /** Whether a result leads to [there]. True only once. */
    fun leadsTo(there: SettingsPlace) = (place == there).also { if (it) place = null }
    /** A row that comes later than this is no longer what the person waits for. */
    val late get() = SystemClock.elapsedRealtime() - since > 5_000
}

/** Scrolls to this row and marks it for a moment when the search led to [title]. */
@Composable
internal fun Modifier.findable(title: String): Modifier {
    if (FoundRow.title != title) return this
    val requester = remember { BringIntoViewRequester() }
    val mark = remember { Animatable(0f) }
    val room = with(LocalDensity.current) { 140.dp.toPx() }
    val color = Tones.accent.now
    LaunchedEffect(Unit) {
        if (!FoundRow.late) {
            repeat(2) { withFrameNanos { } }
            // With some of what is around it, and never under the bar at the bottom.
            requester.bringIntoView(Rect(0f, -room, 1f, room * 1.5f))
            mark.animateTo(1f, tween(150))
            delay(1_100)
            mark.animateTo(0f, tween(400))
        }
        FoundRow.forget()
    }
    return bringIntoViewRequester(requester).drawWithContent {
        drawRect(color, alpha = .2f * mark.value)
        drawContent()
    }
}

private val gaps = Regex("[\\s/]+")
private val signs = Regex("[^\\p{L}\\p{N}]+")

/** The words of a text as they are compared. "Wi-Fi" is found as wifi, wi and fi. */
internal fun searchWords(text: String): Set<String> = plain(text).split(gaps).flatMap { it.split(signs) + it.replace(signs, "") }.filter(String::isNotEmpty).toSet()

/** Those where each word begins a word of the title and, after them, those with one of the other words, the likeliest first. */
internal fun findSettings(table: List<SettingsEntry>, words: String): List<SettingsEntry> {
    val wanted = plain(words).split(gaps).map { it.replace(signs, "") }.filter(String::isNotEmpty)
    if (wanted.isEmpty()) return emptyList()
    fun Set<String>.begin(word: String) = any { it.startsWith(word) }
    val (named, others) = table.filter { one -> wanted.all { one.inTitle.begin(it) || one.others.begin(it) } }
        .partition { one -> wanted.all { one.inTitle.begin(it) } }
    return named + others.sortedBy { one -> wanted.sumOf { word -> if (one.inTitle.begin(word)) 0 else one.others.indexOfFirst { it.startsWith(word) } } }
}

@Composable
internal fun SettingsSearchField(search: SettingsSearch, shown: Boolean) {
    val scope = rememberCoroutineScope()
    // While a result opens, Back belongs to its page already.
    BackHandler(shown && search.active) { search.back() }
    Box(Modifier.padding(start = Sizes.cardSide, end = Sizes.cardSide, bottom = 8.dp).background(Tones.card.now, CircleShape)) {
        ListSearch(search.words, SEARCH_FROM, hint = "Search settings") {
            search.edit(it)
            scope.launch { search.scroll.scrollTo(0) }
        }
    }
}

@Composable
internal fun SettingsResults(search: SettingsSearch, profile: JSONObject?, settings: JSONObject?, session: AssistantSession, open: (SettingsPlace, String?) -> Unit) {
    val found = findSettings(settingsTable(search, profile, settings, session), search.words)
    if (found.isEmpty()) return NothingFound(Modifier.padding(horizontal = Sizes.cardSide + Sizes.rowSide))
    val focus = LocalFocusManager.current
    val keyboard = LocalSoftwareKeyboardController.current
    SettingsCard {
        for (one in found) key(one.place, one.title, one.row == null) {
            Row(Modifier.fillMaxWidth().clickable(role = Role.Button) {
                if (one.place != SettingsPlace.MAIN) return@clickable open(one.place, one.row)
                focus.clearFocus()
                keyboard?.hide()
                search.show(one.title)
            }
                .heightIn(min = Sizes.rowTwoLines).padding(horizontal = Sizes.rowSide, vertical = 8.dp),
                Arrangement.spacedBy(Sizes.tileText), Alignment.CenterVertically) {
                SettingsTile(one.place.icon, one.place.tile)
                Column(Modifier.weight(1f), Arrangement.spacedBy(3.dp)) {
                    Text(marked(one.title, search.words), style = Texts.row, color = Tones.text.now, maxLines = 2, overflow = TextOverflow.Ellipsis)
                    if (one.path.isNotEmpty()) Text(one.path.joinToString(" › ").asLabel(), style = Texts.rowDetail, color = Tones.textGray.now,
                        maxLines = 2, overflow = TextOverflow.Ellipsis)
                }
            }
        }
    }
}

/** The title with the letters that were typed in the accent color. */
@Composable
private fun marked(title: String, words: String) = buildAnnotatedString {
    append(title)
    val color = Tones.accent.now
    for (word in plain(words).split(gaps).filter(String::isNotEmpty)) for (at in title.indices)
        if ((at == 0 || !title[at - 1].isLetterOrDigit()) && plain(title.substring(at)).startsWith(word))
            addStyle(SpanStyle(color = color), at, minOf(title.length, at + word.length))
}
