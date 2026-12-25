package org.telegram.friends

import android.graphics.Paint
import android.graphics.Typeface
import android.text.Spannable
import android.text.SpanWatcher
import android.text.Spanned
import android.text.SpannableString
import android.text.TextPaint
import android.text.style.CharacterStyle
import android.text.style.MetricAffectingSpan
import android.text.style.StrikethroughSpan
import android.text.style.StyleSpan
import android.text.style.TypefaceSpan
import android.view.ActionMode
import android.view.Menu
import android.view.MenuItem
import android.view.inputmethod.BaseInputConnection
import android.widget.EditText
import androidx.core.widget.doAfterTextChanged

// Bold, italic, struck out and code while writing. The message stays the plain text that every version reads, with the signs
// of MessageText.kt in it. The rule is the same in all apps: sz-next/text-styles.md.

/** One place in the text where [drop] letters go and [put] comes. */
internal class StyleStep(val at: Int, val drop: Int, val put: String)

/** [steps]: from the end of the text to its start. [cursor]: where writing goes on, behind the words and their signs. */
internal class Restyled(val text: String, val steps: List<StyleStep>, val cursor: Int)

private val Mark.bit get() = 1 shl ordinal
private val CODES = Mark.CODE.bit or Mark.BLOCK.bit

/** A letter of the text that is no sign, with the styles it has. */
private class WrittenLetter(val sign: Char, val at: Int, var marks: Int) { val blank get() = sign.isWhitespace() }

private fun letters(raw: String, written: List<Written>): List<WrittenLetter> {
    val marks = IntArray(raw.length)
    val signs = BooleanArray(raw.length)
    for (one in written) {
        for (at in one.start until one.from) signs[at] = true
        for (at in one.to until one.end) signs[at] = true
        for (at in one.from until one.to) marks[at] = marks[at] or one.mark.bit
    }
    return raw.indices.filterNot { signs[it] }.map { WrittenLetter(raw[it], it, marks[it]) }
}

/** The first letter that stands at [at] or behind it. */
private fun letterFrom(all: List<WrittenLetter>, at: Int) = all.binarySearch { it.at.compareTo(at) }.let { if (it < 0) -it - 1 else it }

private fun chosen(all: List<WrittenLetter>, start: Int, end: Int) = all.indices.filter { all[it].at in start until end && !all[it].blank }

/** Whether all the words from [start] to [end] have this style. */
internal fun hasStyle(raw: String, start: Int, end: Int, mark: Mark): Boolean {
    val all = letters(raw, writtenMarks(raw) ?: return false)
    val bits = if (mark == Mark.CODE) CODES else mark.bit
    return chosen(all, start, end).let { found -> found.isNotEmpty() && found.all { all[it].marks and bits != 0 } }
}

/**
 * The text with this style on the words from [start] to [end], or without it if they all have it. [names]: people mentioned,
 * who are styled as a whole. Null where the text would then not be read as meant.
 */
internal fun restyled(raw: String, start: Int, end: Int, mark: Mark, names: List<IntRange> = emptyList()): Restyled? {
    val written = writtenMarks(raw) ?: return null
    val all = letters(raw, written)
    val found = chosen(all, start, end).ifEmpty { return null }
    var from = found.first()
    var to = found.last() + 1
    val on = !hasStyle(raw, start, end, mark)
    val before = all.map { it.marks }
    val dropped = mutableSetOf<Int>()
    val blocks = written.filter { one -> one.mark == Mark.BLOCK && (from until to).any { all[it].at in one.from until one.to } }
    if (blocks.isNotEmpty()) {
        if (mark != Mark.CODE || on) return null
        for (block in blocks) {
            val inside = all.indices.filter { all[it].at in block.from until block.to }
            inside.forEach { all[it].marks = 0 }
            // The lines that its signs stood on.
            for (edge in listOf(inside.first(), inside.last())) if (all[edge].sign == '\n') dropped += edge
        }
    } else {
        fun run(at: Int, bit: Int): IntRange {
            var first = at
            var last = at
            while (first > 0 && before[first - 1] and bit != 0) first--
            while (last < all.lastIndex && before[last + 1] and bit != 0) last++
            return first..last
        }
        fun joined(at: Int) = at in 1..all.lastIndex && all[at - 1].at + 1 == all[at].at
        fun plain(sign: Char) = sign in 'a'..'z' || sign in 'A'..'Z' || sign in '0'..'9' || sign == '_'
        val whole = (names + messageLinks(raw).map { it.start until it.end }).mapNotNull { range ->
            (letterFrom(all, range.first)..letterFrom(all, range.last + 1) - 1).takeIf { !it.isEmpty() }
        }
        do {
            val was = from to to
            fun reach(range: IntRange) { from = minOf(from, range.first); to = maxOf(to, range.last + 1) }
            for (one in whole) if (one.first < to && from <= one.last) reach(one)
            if (mark != Mark.CODE) for (other in Mark.entries) {
                if (other == mark || other == Mark.BLOCK || !on && other != Mark.CODE) continue
                for (edge in listOf(from, to - 1)) if (before[edge] and other.bit != 0) {
                    val run = run(edge, other.bit)
                    val within = run.first <= from && to - 1 <= run.last
                    if (!within) reach(run)
                    // Inside code there are no other styles.
                    else if (other == Mark.CODE && (run.first != from || run.last != to - 1)) { if (on) return null else reach(run) }
                }
            }
            if (on) for (edge in listOf(from - 1, to)) if (edge in all.indices && before[edge] and mark.bit != 0) reach(run(edge, mark.bit))
            // Where the sign would not be read inside a word or a number, the whole of it gets the style.
            fun splits(at: Int) = joined(at) && when (mark) {
                Mark.ITALIC -> plain(all[at - 1].sign) && plain(all[at].sign)
                Mark.BOLD -> all[at - 1].sign.isDigit() && all[at].sign.isDigit()
                else -> false
            }
            while (splits(from)) from--
            while (splits(to)) to++
        } while (was != from to to)
        val block = mark == Mark.CODE && (from until to).any { all[it].sign == '\n' || all[it].sign == '`' }
        for (at in from until to) all[at].marks = when {
            mark == Mark.CODE -> if (!on) all[at].marks and Mark.CODE.bit.inv() else if (block) Mark.BLOCK.bit else Mark.CODE.bit
            on -> all[at].marks or mark.bit
            else -> all[at].marks and mark.bit.inv()
        }
    }
    // Everything whose signs touch these words is written anew, and the rest of the text stays letter for letter.
    var low = all[from].at
    var high = all[to - 1].at + 1
    do {
        val was = low to high
        for (one in written) if (one.start <= high && low <= one.end && (one.mark != Mark.BLOCK || one in blocks)) {
            low = minOf(low, one.start)
            high = maxOf(high, one.end)
        }
    } while (was != low to high)
    val kept = all.indices.filter { all[it].at in low until high && it !in dropped }.map { all[it] }
    trimmed(kept)
    val steps = mutableListOf<StyleStep>()
    val open = mutableListOf<Mark>()
    var at = low
    var grown = 0
    var cursor = 0
    fun gap(next: Int, end: Int, closing: String, opening: String) {
        if (kept.getOrNull(next - 1) === all[to - 1]) cursor = at + grown + closing.length
        val put = closing + opening
        if (raw.substring(at, end) != put) {
            steps += StyleStep(at, end - at, put)
            grown += put.length - (end - at)
        }
    }
    for (index in 0..kept.size) {
        val letter = kept.getOrNull(index)
        val wanted = letter?.marks ?: 0
        val closing = StringBuilder()
        val keep = open.indexOfFirst { wanted and it.bit == 0 }.let { if (it < 0) open.size else it }
        while (open.size > keep) {
            val last = open.removeAt(open.lastIndex)
            if (last != Mark.BLOCK) closing.append(last.sign) else {
                closing.append('\n').append(last.sign)
                if ((letter?.sign ?: raw.getOrNull(high) ?: '\n') != '\n') closing.append('\n')
            }
        }
        val opening = StringBuilder()
        fun length(mark: Mark) = (index..kept.lastIndex).takeWhile { kept[it].marks and mark.bit != 0 }.size
        for (one in Mark.entries.filter { wanted and it.bit != 0 && it !in open }.sortedWith(compareBy<Mark> { it == Mark.CODE }.thenByDescending(::length))) {
            if (one == Mark.BLOCK) {
                val previous = if (index > 0) kept[index - 1].sign else raw.getOrNull(low - 1)
                if (previous != null && (previous != '\n' || closing.isNotEmpty()) && !closing.endsWith('\n')) opening.append('\n')
                opening.append(one.sign).append('\n')
            } else opening.append(one.sign)
            open += one
        }
        gap(index, letter?.at ?: high, closing.toString(), opening.toString())
        if (letter != null) at = letter.at + 1
    }
    val text = StringBuilder(raw).apply { for (step in steps.asReversed()) replace(step.at, step.at + step.drop, step.put) }.toString()
    // Read it as everybody will.
    val again = letters(text, writtenMarks(text) ?: return null).filterNot { it.blank }
    val meant = all.filterNot { it.blank }
    if (again.size != meant.size || again.indices.any { again[it].sign != meant[it].sign || again[it].marks != meant[it].marks }) return null
    fun links(of: String) = messageParts(of).flatMap { part -> part.links.map { it.address } }
    if (mark != Mark.CODE && links(text) != links(raw)) return null
    return Restyled(text, steps.asReversed(), cursor)
}

/** Blanks at the ends of a style stand outside its signs. */
private fun trimmed(letters: List<WrittenLetter>) {
    for (mark in Mark.entries) if (mark != Mark.BLOCK) {
        fun has(at: Int) = at in letters.indices && letters[at].marks and mark.bit != 0
        for (at in letters.indices) if (has(at) && !has(at - 1) && letters[at].blank) letters[at].marks = letters[at].marks and mark.bit.inv()
        for (at in letters.indices.reversed()) if (has(at) && !has(at + 1) && letters[at].blank) letters[at].marks = letters[at].marks and mark.bit.inv()
    }
}

/** How a part of the field looks. It isn't copied along with the text, whose signs say the same. */
private class Look(val mark: Mark?) : MetricAffectingSpan() {
    override fun updateMeasureState(paint: TextPaint) {
        val now = paint.typeface ?: Typeface.DEFAULT
        when (mark) {
            Mark.BOLD -> paint.typeface = Typeface.create(now, if (now.isItalic) Typeface.BOLD_ITALIC else Typeface.BOLD)
            Mark.ITALIC -> paint.typeface = Typeface.create(now, if (now.isBold) Typeface.BOLD_ITALIC else Typeface.ITALIC)
            Mark.CODE, Mark.BLOCK -> paint.typeface = Typeface.create(Typeface.MONOSPACE, now.style)
            else -> Unit
        }
    }
    override fun updateDrawState(paint: TextPaint) {
        updateMeasureState(paint)
        fun ink(part: Float) = paint.color and 0xFFFFFF or ((Paint(paint).alpha * part).toInt() shl 24)
        when (mark) {
            Mark.STRIKE -> paint.isStrikeThruText = true
            Mark.CODE, Mark.BLOCK -> paint.bgColor = ink(.1f)
            // The signs themselves.
            null -> paint.color = ink(.4f)
            else -> Unit
        }
    }
}

private const val FORMAT = 0x5a0
private val offered = listOf(Mark.BOLD to "Bold", Mark.ITALIC to "Italic", Mark.STRIKE to "Strikethrough", Mark.CODE to "Code")

/** Shows styles in a message field as they are written, and offers them for marked words. [names]: where people are mentioned. */
internal class FieldStyles(private val field: EditText, private val names: () -> List<IntRange>) : ActionMode.Callback, SpanWatcher {
    private var looks = emptyList<Look>()
    private var choosing = false

    init {
        field.customSelectionActionModeCallback = this
        field.doAfterTextChanged { show() }
        show()
    }

    // Letters that are still being put together, as for Chinese, belong to the keyboard until they are chosen.
    private fun composing(text: Spannable) = BaseInputConnection.getComposingSpanStart(text) >= 0

    private fun show() {
        val text = field.text ?: return
        if (text.getSpanStart(this) < 0) text.setSpan(this, 0, text.length, Spanned.SPAN_INCLUSIVE_INCLUSIVE)
        if (composing(text)) return
        val wanted = writtenMarks(text.toString()).orEmpty().take(200).flatMap {
            listOf(Triple(it.mark, it.from, it.to), Triple(null, it.start, it.from), Triple(null, it.to, it.end))
        }.filter { (mark, from, to) -> from < to && mark != Mark.HIDDEN }
        if (looks.map { Triple(it.mark, text.getSpanStart(it), text.getSpanEnd(it)) } == wanted) return
        looks.forEach(text::removeSpan)
        looks = wanted.map { (mark, from, to) -> Look(mark).also { text.setSpan(it, from, to, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE) } }
    }

    override fun onSpanAdded(text: Spannable, what: Any, start: Int, end: Int) = Unit
    override fun onSpanChanged(text: Spannable, what: Any, from: Int, to: Int, start: Int, end: Int) = Unit
    // The keyboard is done with the letters. That changes no text, so nothing else tells of it.
    override fun onSpanRemoved(text: Spannable, what: Any, start: Int, end: Int) {
        if (what !is CharacterStyle && what !== this && !composing(text)) field.post(::show)
    }

    private fun marked(): IntRange? {
        val from = minOf(field.selectionStart, field.selectionEnd)
        val to = maxOf(field.selectionStart, field.selectionEnd)
        return if (from < 0 || from == to) null else from until to
    }

    private fun with(mark: Mark) = marked()?.let { restyled(field.text.toString(), it.first, it.last + 1, mark, names()) }

    override fun onCreateActionMode(mode: ActionMode, menu: Menu): Boolean {
        choosing = false
        return true
    }

    override fun onPrepareActionMode(mode: ActionMode, menu: Menu): Boolean {
        menu.removeItem(FORMAT)
        if (!choosing) {
            if (offered.any { (mark, _) -> with(mark) != null }) menu.add(Menu.NONE, FORMAT, 7, "Format")
            return true
        }
        menu.clear()
        val words = marked() ?: return true
        for ((mark, name) in offered.filter { (mark, _) -> with(mark) != null }) menu.add(Menu.NONE, FORMAT + 1 + mark.ordinal, mark.ordinal, SpannableString(
            if (hasStyle(field.text.toString(), words.first, words.last + 1, mark)) "✓ $name" else name).apply {
            setSpan(when (mark) {
                Mark.BOLD -> StyleSpan(Typeface.BOLD)
                Mark.ITALIC -> StyleSpan(Typeface.ITALIC)
                Mark.STRIKE -> StrikethroughSpan()
                else -> TypefaceSpan("monospace")
            }, length - name.length, length, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
        })
        return true
    }

    override fun onActionItemClicked(mode: ActionMode, item: MenuItem): Boolean {
        if (item.itemId == FORMAT) {
            choosing = true
            mode.invalidate()
            return true
        }
        val mark = offered.firstOrNull { FORMAT + 1 + it.first.ordinal == item.itemId }?.first ?: return false
        val now = with(mark)
        mode.finish()
        if (now != null) {
            field.beginBatchEdit()
            try {
                BaseInputConnection.removeComposingSpans(field.text)
                // One sign after the other, so that people mentioned between them stay known.
                for (step in now.steps) field.text.replace(step.at, step.at + step.drop, step.put)
                field.setSelection(now.cursor.coerceIn(0, field.length()))
            } finally { field.endBatchEdit() }
        }
        return true
    }

    override fun onDestroyActionMode(mode: ActionMode) { choosing = false }
}
