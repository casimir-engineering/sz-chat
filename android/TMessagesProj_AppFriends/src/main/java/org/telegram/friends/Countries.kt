package org.telegram.friends

import android.content.Context
import android.telephony.TelephonyManager
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.util.Locale

/** A country and what its phone numbers begin with, from Telegram's list. */
internal data class Country(val code: String, val iso: String, val name: String) {
    val flag: String get() = iso.map { String(Character.toChars(0x1F1E6 + (it - 'A'))) }.joinToString("")
    /** Country code and what comes before the number. Of +1 876, the 876 already belongs to the number. */
    fun dialled() = if (code.length > 3) "1" to code.drop(1) else code to ""
}

/** Telegram sells these itself. They belong to no country and work in no other app. */
private const val ANONYMOUS = "888"

internal object Countries {
    @Volatile private var known: List<Country> = emptyList()

    private fun load(context: Context): List<Country> = known.ifEmpty {
        context.assets.open("countries.txt").bufferedReader().useLines { lines ->
            lines.map { it.split(';') }.filter { it.size >= 3 && it[1].length == 2 && it[0] != ANONYMOUS }.map { Country(it[0], it[1], it[2]) }.toList()
        }.also { known = it }
    }

    suspend fun all(context: Context) = withContext(Dispatchers.IO) { load(context) }

    /** Where the phone's number is from, else where it is, else what its language says. */
    suspend fun here(context: Context): Country? {
        val phone = context.getSystemService(TelephonyManager::class.java)
        val places = listOf(phone?.simCountryIso, phone?.networkCountryIso, Locale.getDefault().country)
        val all = all(context)
        return places.firstNotNullOfOrNull { place -> all.firstOrNull { it.iso.equals(place, true) } }
    }

    /**
     * What was typed or pasted as a number. One with + says its country itself: that is chosen, and the number stays without it.
     * Where several countries share a code, the one that is chosen stays, else the largest, which is the last in the list.
     */
    fun read(entered: String, now: Country?): Pair<Country?, String> {
        val text = entered.map { if (it.isDigit()) Character.digit(it, 10).digitToChar() else it }.filter { it in "0123456789 +-()./" }.joinToString("")
        if (!text.trimStart().startsWith("+")) return now to text.replace("+", "")
        val digits = text.filter(Char::isDigit)
        val country = (4 downTo 1).filter { it <= digits.length }.firstNotNullOfOrNull { length ->
            val code = digits.take(length)
            now?.takeIf { it.code == code } ?: known.lastOrNull { it.code == code }
        } ?: return now to text
        var left = country.code.length
        val rest = text.dropWhile { if (left > 0 && it.isDigit()) { left--; true } else left > 0 }
        return country to rest.replace("+", "").trimStart(' ', '-', '.', '/')
    }
}

@Composable
internal fun CountryPage(chosen: Country?, back: () -> Unit, choose: (Country) -> Unit) {
    val context = LocalContext.current
    val all by produceState(emptyList<Country>()) { value = Countries.all(context).sortedBy { plain(it.name) } }
    var query by remember { mutableStateOf("") }
    val shown = remember(all, query) { all.filter { found(query, it.name, "+" + it.code) } }
    Column(Modifier.fillMaxSize()) {
        Header("Country", back = back)
        ListSearch(query, all.size, Modifier.padding(horizontal = 12.dp, vertical = 8.dp)) { query = it }
        LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 24.dp)) {
            if (shown.isEmpty() && query.isNotBlank()) item { NothingFound(Modifier.padding(horizontal = 18.dp)) }
            items(shown, key = { it.iso + it.code }) { one ->
                Row(Modifier.fillMaxWidth().clickable(role = Role.Button) { choose(one) }.semantics { selected = one == chosen }
                    .heightIn(min = Sizes.row).padding(horizontal = 18.dp, vertical = 8.dp),
                    verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(14.dp)) {
                    Text(one.flag, fontSize = 22.sp)
                    Text(one.name, Modifier.weight(1f), fontSize = 16.sp)
                    Text("+${one.code}", fontSize = 16.sp, color = if (one == chosen) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
        }
    }
}
