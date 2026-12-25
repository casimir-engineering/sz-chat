package org.telegram.friends

import android.content.Context
import android.graphics.Paint
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.content.edit
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/** One emoji. [form]: the same with a * where a skin tone goes, empty when it has none. */
internal class Emoji(val text: String, private val form: String, val name: String, private val words: String) {
    val toned get() = form.isNotEmpty()
    fun with(tone: String) = if (tone.isEmpty() || !toned) text else form.replace("*", tone)
    /** 0: not what is looked for. The higher, the better it fits. */
    fun fits(typed: List<String>): Int {
        val called = name.split(' ', ':', '-')
        if (typed.all { part -> called.any { it.startsWith(part, true) } }) return if (name.startsWith(typed.first(), true)) 3 else 2
        return if (typed.all { part -> called.any { it.startsWith(part, true) } || words.split(' ').any { it.startsWith(part, true) } }) 1 else 0
    }
}

internal class EmojiGroup(val name: String, val icon: Int, val emoji: List<Emoji>)

/**
 * All emoji this phone can draw, in groups, with the ones used last and the chosen skin tone. For the writing field
 * and for reactions. Call [load] first; [groups] is empty until then.
 */
internal object EmojiList {
    val tones = listOf("", "🏻", "🏼", "🏽", "🏾", "🏿")
    private const val RECENT = 40
    private val icons = listOf(R.drawable.msg_emoji_smiles, R.drawable.msg_emoji_cat, R.drawable.msg_emoji_food, R.drawable.msg_emoji_activities,
        R.drawable.msg_emoji_travel, R.drawable.msg_emoji_objects, R.drawable.msg_emoji_other, R.drawable.msg_emoji_flags)

    var groups by mutableStateOf(emptyList<EmojiGroup>())
        private set
    /** As they were sent, newest first. */
    var recent by mutableStateOf(emptyList<String>())
        private set
    /** One of [tones]. */
    var tone by mutableStateOf("")
        private set

    private fun prefs(context: Context) = context.applicationContext.getSharedPreferences("emoji", Context.MODE_PRIVATE)

    suspend fun load(context: Context) {
        if (groups.isNotEmpty()) return
        val app = context.applicationContext
        val (list, used) = withContext(Dispatchers.IO) {
            val pen = Paint()
            val read = mutableListOf<Pair<String, MutableList<Emoji>>>()
            app.assets.open("emoji/list.txt").bufferedReader().forEachLine { line ->
                val parts = line.split('\t')
                if (parts.size < 3) { if (line.startsWith("#")) read += line.drop(1) to mutableListOf() }
                else if (pen.hasGlyph(parts[0])) read.last().second += Emoji(parts[0], parts[1], parts[2], parts.getOrElse(3) { "" })
            }
            val saved = prefs(app)
            read.mapIndexed { index, (name, emoji) -> EmojiGroup(name, icons[index], emoji) } to
                (saved.getString("recent", null).orEmpty().split('\t').filter(String::isNotEmpty) to saved.getString("tone", null).orEmpty())
        }
        if (groups.isNotEmpty()) return
        recent = used.first
        tone = used.second.takeIf { it in tones }.orEmpty()
        groups = list
    }

    fun search(typed: String): List<Emoji> {
        val words = typed.trim().split(' ').filter(String::isNotEmpty)
        if (words.isEmpty()) return emptyList()
        return groups.flatMap { it.emoji }.map { it to it.fits(words) }.filter { it.second > 0 }.sortedByDescending { it.second }.map { it.first }
    }

    fun used(context: Context, emoji: String) {
        recent = (listOf(emoji) + (recent - emoji)).take(RECENT)
        prefs(context).edit { putString("recent", recent.joinToString("\t")) }
    }

    fun choose(context: Context, next: String) {
        tone = next
        prefs(context).edit { putString("tone", next) }
    }
}
