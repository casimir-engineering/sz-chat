package org.telegram.friends

import android.content.Context
import android.net.Uri
import android.util.LruCache
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.waitForUpOrCancellation
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.PointMode
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.PointerEventTimeoutCancellationException
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.text
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

// What people write in a message may mean harm. So only these few marks change how it looks: never its size or color,
// never what an address says. A link shows its whole address, and that is where it leads.

internal enum class Mark(val sign: String) { BOLD("**"), ITALIC("__"), STRIKE("~~"), HIDDEN("||"), CODE("`"), BLOCK("```") }

internal class Marked(val mark: Mark, val start: Int, val end: Int)

/** Words that are drawn as one text. [block]: code that stands by itself. */
internal class WordsPart(val text: String, val marks: List<Marked>, val links: List<MessageLink>, val block: Boolean = false) {
    val hidden = marks.filter { it.mark == Mark.HIDDEN }
    fun hides(link: MessageLink) = hidden.any { link.start < it.end && it.start < link.end }
    /** With other signs for what is hidden. */
    val masked: String get() = if (hidden.isEmpty()) text else StringBuilder(text).apply {
        for (part in hidden) for (at in part.start until part.end) if (!text[at].isWhitespace()) setCharAt(at, '•')
    }.toString()
    /** For a screen reader. */
    val spoken: String get() = StringBuilder(text).apply {
        for (part in hidden.sortedByDescending { it.start }) replace(part.start, part.end, "hidden text")
    }.toString()
}

private val read = LruCache<Any, List<WordsPart>>(400)

/** The words of a message without the marks in it, and what those say. */
internal fun messageParts(raw: String, places: List<MessagePlace> = emptyList()): List<WordsPart> {
    val key: Any = if (places.isEmpty()) raw else raw to places
    return read.get(key) ?: WordsReader(clean(raw), places = places).parts().also { read.put(key, it) }
}

/** A style as it is written: its sign from [start], the words from [from] to [to], and the sign again up to [end]. */
internal class Written(val mark: Mark, val start: Int, val from: Int, val to: Int, val end: Int)

/** Where the styles of a text are written. Null if it has letters that are left out when it is read. */
internal fun writtenMarks(raw: String): List<Written>? = if (raw.any(::turns)) null
    else if (Mark.entries.none { it.sign in raw }) emptyList() else WordsReader(raw).run { parts(); written }

/** As it can be copied. */
internal fun plainWords(raw: String) = messageParts(raw).joinToString("\n") { it.text }

/** For one line elsewhere, such as a quote or the chat list. What is hidden stays hidden, also where the end was cut off. */
internal fun previewWords(raw: String): String {
    if (Mark.entries.none { it.sign in raw } && raw.none(::turns)) return raw
    return WordsReader(clean(raw), endless(raw)).parts().joinToString("\n") { it.masked }
}

/** Whether the end of [raw] may be missing. Lines of groups come cut off at 140 letters, without a sign for it. */
private fun endless(raw: String) = raw.endsWith("…") || raw.length >= 130

/** Where words are hidden in [raw], with their signs. A [piece] from a search can begin and end anywhere, so code in it proves nothing. */
private fun hiddenIn(raw: String, cut: Boolean, piece: Boolean = false): List<Written> = if ("||" !in raw) emptyList() else
    WordsReader(if (piece) raw.replace('`', '\'') else raw, cut).run { parts(); written }.filter { it.mark == Mark.HIDDEN }

/** The same text, just as long, with other signs for what is hidden in it. For a piece of a message, which may end anywhere. */
internal fun veiled(raw: String) = hiddenIn(raw, cut = true, piece = true).let { found ->
    if (loose(raw)) raw.map { if (it.isWhitespace()) it else '•' }.joinToString("") else if (found.isEmpty()) raw else StringBuilder(raw).apply {
        for (one in found) for (at in one.from until one.to) if (!raw[at].isWhitespace() && raw[at] != '|' && raw[at] != '…') setCharAt(at, '•')
    }.toString()
}

/** How many hidden parts [raw] has. In a [quote] the last one may be cut off. */
internal fun hiddenParts(raw: String, quote: Boolean) = hiddenIn(clean(raw), quote && endless(raw)).size

/** Whether [piece] can begin in the middle of what is hidden, so that its first sign closes that. Then nothing in it is sure. */
private fun loose(piece: String) = '|' in piece && piece.any(::turns) ||
    piece.startsWith("…") && ("|||" in piece || piece.indexOf("||").let { it > 0 && !piece[it - 1].isWhitespace() })

/** What the Assistant is told of a message whose hidden words the person hasn't opened. Only a [whole] one surely has its end, and a [piece] can begin in the middle of them. */
internal fun untold(raw: String, whole: Boolean = false, piece: Boolean = false): String {
    val words = clean(raw)
    if (piece && loose(raw)) return "[hidden words]"
    val found = hiddenIn(words, piece || !whole && endless(raw), piece)
    return if (found.isEmpty()) raw else StringBuilder(words).apply {
        for (one in found.sortedByDescending { it.start }) replace(one.start, one.end, "[hidden words]")
    }.toString()
}

// They change the order in which the letters around them are drawn, so that an address could look like another one.
private fun turns(sign: Char) = sign in '\u202a'..'\u202e' || sign in '\u2066'..'\u2069'
private fun clean(raw: String) = if (raw.any(::turns)) raw.filterNot(::turns) else raw

private val languages = setOf("bash", "c", "cpp", "css", "go", "html", "java", "javascript", "js", "json", "kotlin", "python", "rust",
    "sh", "sql", "swift", "text", "ts", "typescript", "xml", "yaml")

private class WordsReader(private val raw: String, private val cut: Boolean = false, private val places: List<MessagePlace> = emptyList()) {
    private val parts = mutableListOf<WordsPart>()
    private var words = StringBuilder()
    private var marks = mutableListOf<Marked>()
    // An address keeps every sign in it.
    private val addresses = messageLinks(raw).map { link ->
        var end = link.end
        for (sign in listOf("**", "~~", "||", "`")) raw.indexOf(sign, link.start).let { if (it in link.start until end) end = it }
        if (raw.startsWith("__", link.start - 2) && raw.startsWith("__", end - 2)) end -= 2
        link.start until end
    }
    private var next = 0
    private var placed = 0
    val written = mutableListOf<Written>()

    fun parts(): List<WordsPart> {
        walk(0, raw.length, emptySet())
        finish(false)
        return parts
    }

    private fun address(at: Int): IntRange? {
        while (next < addresses.size && addresses[next].last < at) next++
        return addresses.getOrNull(next)?.takeIf { at in it }
    }

    private fun walk(from: Int, to: Int, open: Set<Mark>) {
        // Once a mark has no end, none after it has one. So long texts are read quickly too.
        val endless = mutableSetOf<Mark>()
        var at = from
        while (at < to) {
            val address = address(at)
            if (address != null) {
                val end = minOf(address.last + 1, to)
                words.append(raw, at, end)
                at = end
                continue
            }
            val mark = signs.firstOrNull { it !in open && it !in endless && raw.startsWith(it.sign, at) && opens(it, at, to, open) }
            if (mark == null) { words.append(raw[at++]); continue }
            val start = at + mark.sign.length
            var end = close(mark, start, to)
            // Code whose end is missing may be none, and what is hidden behind it must not show.
            if (end < 0 && cut && mark != Mark.CODE && mark != Mark.BLOCK) end = to
            if (end < 0) { endless += mark; words.append(raw[at++]); continue }
            when (mark) {
                Mark.BLOCK -> {
                    finish(false)
                    val body = raw.substring(start, end)
                    val first = body.substringBefore('\n', "")
                    words.append((if (first.trim().lowercase() in languages) body.substringAfter('\n') else body).trim('\n'))
                    finish(true)
                }
                Mark.CODE -> { val begin = words.length; words.append(raw, start, end); marks += Marked(mark, begin, words.length) }
                else -> { val begin = words.length; walk(start, end, open + mark); if (words.length > begin) marks += Marked(mark, begin, words.length) }
            }
            val begin = at
            at = minOf(end + mark.sign.length, to)
            written += Written(mark, begin, start, end, at)
        }
    }

    private fun opens(mark: Mark, at: Int, to: Int, open: Set<Mark>): Boolean {
        val start = at + mark.sign.length
        if (start >= to || mark == Mark.BLOCK && open.isNotEmpty()) return false
        if (mark == Mark.BLOCK || mark == Mark.CODE) return true
        if (raw[start].isWhitespace()) return false
        val before = raw.getOrNull(at - 1)
        return when (mark) {
            Mark.ITALIC -> before == null || !letter(before) && before != '_'
            Mark.BOLD -> !(before?.isDigit() == true && raw[start].isDigit())
            else -> true
        }
    }

    private fun letter(sign: Char) = sign in 'a'..'z' || sign in 'A'..'Z' || sign in '0'..'9'

    private fun close(mark: Mark, start: Int, to: Int): Int {
        var at = start
        while (true) {
            at = raw.indexOf(mark.sign, at)
            if (at < 0 || at + mark.sign.length > to) return -1
            if (mark == Mark.CODE) { val line = raw.indexOf('\n', start); return if (at > start && (line < 0 || line > at)) at else -1 }
            if (mark == Mark.BLOCK) return if (raw.substring(start, at).isBlank()) -1 else at
            // "***" ends with its last two.
            while (at + mark.sign.length < to && raw[at + mark.sign.length] == mark.sign[0]) at++
            val inside = addresses.any { at > it.first && at <= it.last }
            val after = raw.getOrNull(at + mark.sign.length)
            if (!inside && at > start && !raw[at - 1].isWhitespace() && (mark != Mark.ITALIC || after == null || !letter(after)) &&
                (start until at).any { raw[it] != mark.sign[0] }) return at
            at += mark.sign.length
        }
    }

    private fun finish(block: Boolean) {
        val text = if (block) words.toString() else {
            // The line that a block of code stands on is its own.
            val last = words.length - (if (words.endsWith("\n")) 1 else 0)
            val first = if (parts.isNotEmpty() && words.startsWith("\n")) 1 else 0
            if (first > 0 || last < words.length && raw.length > words.length) {
                val end = maxOf(first, last)
                marks = marks.mapNotNull { m -> Marked(m.mark, (m.start - first).coerceIn(0, end - first), (m.end - first).coerceIn(0, end - first)).takeIf { it.start < it.end } }.toMutableList()
                words.substring(first, end)
            } else words.toString()
        }
        if (text.isNotEmpty()) {
            val here = placesIn(text)
            parts += if (block) WordsPart(text, emptyList(), emptyList(), true) else part(text, marks, here)
        }
        words = StringBuilder()
        marks = mutableListOf()
    }

    /** Where the next places stand in [text], each after the one before it. One that isn't in it may be in the next part, or in a quote that stands apart. */
    private fun placesIn(text: String): List<MessageLink> {
        var at = 0
        val found = mutableListOf<MessageLink>()
        for (index in placed until places.size) {
            val place = places[index]
            var words = clean(place.text)
            var start = placeIn(text, words, at)
            if (start < 0 && Mark.entries.any { it.sign in words }) {
                words = plainWords(words)
                start = if (words.isBlank()) -1 else placeIn(text, words, at)
            }
            if (start < 0) continue
            at = start + words.length
            placed = index + 1
            // Two with nothing between them are one address, such as a park and the street in it.
            val before = found.lastOrNull()?.takeIf { it.end == start && it.place?.point == null && place.point == null }
            if (before == null) found += MessageLink(start, at, place.query, place)
            else {
                val whole = MessagePlace(text.substring(before.start, at), before.address + place.query)
                found[found.lastIndex] = MessageLink(before.start, at, whole.query, whole)
            }
        }
        return found
    }

    private fun part(text: String, marks: List<Marked>, places: List<MessageLink>): WordsPart {
        val code = marks.filter { it.mark == Mark.CODE }
        val web = messageLinks(text)
        val sure = web + places.filter { place -> web.none { it.start < place.end && place.start < it.end } }
        val links = (sure + phoneNumbers(text).filter { phone -> sure.none { it.start < phone.end && phone.start < it.end } })
            .filter { link -> code.none { it.start < link.end && link.start < it.end } }.sortedBy { it.start }
        if (links.isEmpty()) return WordsPart(text, marks, links)
        // A link looks the same from its first letter to its last, and is hidden as a whole or not at all.
        val whole = marks.flatMap { mark ->
            val touched = links.filter { it.start < mark.end && mark.start < it.end && !(mark.start <= it.start && it.end <= mark.end) }
            if (touched.isEmpty()) listOf(mark)
            else if (mark.mark == Mark.HIDDEN) listOf(Marked(mark.mark, minOf(mark.start, touched.minOf { it.start }), maxOf(mark.end, touched.maxOf { it.end })))
            else {
                val start = touched.filter { it.start <= mark.start }.maxOfOrNull { it.end } ?: mark.start
                val end = touched.filter { it.end >= mark.end && it.start >= start }.minOfOrNull { it.start } ?: mark.end
                if (start < end) listOf(Marked(mark.mark, start, end)) else emptyList()
            }
        }
        return WordsPart(text, whole, links)
    }

    companion object { private val signs = listOf(Mark.BLOCK, Mark.CODE, Mark.BOLD, Mark.ITALIC, Mark.STRIKE, Mark.HIDDEN) }
}

private val number = Regex("""(?<![\p{L}\p{N}./:@#_$€£¥+=&?*-])(?:\+|\()?[0-9](?:[ .()\u00a0-]{0,3}[0-9]){6,14}(?![\p{L}\p{N}/:@%€$#*-])(?![.,][0-9])""")
private val mobile = Regex("1[3-9][0-9]([ -]?)[0-9]{4}\\1[0-9]{4}")
private val grouped = Regex("""(?:1[ .-])?\(?[2-9][0-9]{2}\)?[ .-][0-9]{3}[ .-][0-9]{4}""")

/** Phone numbers written so that they can't well be something else, such as a date, a price or an order. */
internal fun phoneNumbers(text: String): List<MessageLink> {
    if (text.count { it in '0'..'9' } < 8) return emptyList()
    return number.findAll(text).mapNotNull { match ->
        val shown = match.value
        val digits = shown.filter { it in '0'..'9' }
        val dial = when {
            shown.startsWith("+") -> shown.replace("(0)", "").filter { it in '0'..'9' }.takeIf { it.length in 8..15 && it[0] != '0' }?.let { "+$it" }
            shown.trimStart('(').startsWith("00") -> digits.takeIf { it.length in 11..17 && it[2] != '0' }
            shown.trimStart('(').startsWith("0") -> digits.takeIf { it.length in 9..12 }
            mobile.matches(shown) || grouped.matches(shown) -> digits
            else -> null
        }
        dial?.let { MessageLink(match.range.first, match.range.last + 1, "tel:$it") }
    }.toList()
}

/** The server a link leads to, where its address could be taken for another one. Null where it says plainly where it leads. */
internal fun doubtful(address: String): String? {
    if (address.startsWith("mailto:") || address.startsWith("tel:")) return null
    val uri = Uri.parse(address)
    val host = uri.host.orEmpty()
    val plain = host.all { it in '!'..'~' } && uri.userInfo == null && '\\' !in address &&
        address.none { Character.getDirectionality(it) in setOf(Character.DIRECTIONALITY_RIGHT_TO_LEFT, Character.DIRECTIONALITY_RIGHT_TO_LEFT_ARABIC) }
    if (plain) return null
    return runCatching { java.net.IDN.toASCII(host.substringAfterLast('@')) }.getOrNull()?.ifEmpty { null } ?: Uri.encode(host)
}

/** The messages whose hidden words were shown, until the app is closed. */
private val unhidden = mutableStateMapOf<String, Unit>()

/** With more hidden parts than this the whole text is covered. To find the place of each took half a minute for 5,000. */
private const val MANY = 100

internal fun wordsShown(item: String) = item in unhidden

/** What a tap on a part of a text does. */
private class Spot(val start: Int, val end: Int, val hold: (() -> Unit)? = null, val run: () -> Unit)

/** The words of a message. [hold]: for a long press on a place, for which the menu has more. Only a link, a phone number, a place and hidden words take a tap. Everything else is the bubble's. */
@Composable
internal fun MessageWords(raw: String, item: String, size: Int, outgoing: Boolean, last: LastLine? = null, found: Found? = null,
    places: List<MessagePlace> = emptyList(), hold: (MessagePlace) -> Unit = {}, menu: () -> Unit) {
    val parts = remember(raw, places) { messageParts(raw, places) }
    var asking by remember { mutableStateOf<Pair<String, String>?>(null) }
    val context = LocalContext.current
    val open = remember(context) { { address: String ->
        val server = doubtful(address)
        if (server == null) openLink(context, address) else asking = address to server
    } }
    parts.singleOrNull()?.takeIf { !it.block }?.let { PlainPart(it, item, size, outgoing, open, hold, last, found, menu) } ?: Column {
        for (part in parts) if (part.block) CodeBlock(part.text, size) else PlainPart(part, item, size, outgoing, open, hold, null, found, menu)
    }
    asking?.let { (address, server) -> DoubtfulLink(address, server) { asking = null } }
}

/** Asks before a link whose address can be mistaken for another one. */
@Composable
internal fun DoubtfulLink(address: String, server: String, close: () -> Unit) {
    val context = LocalContext.current
    AlertDialog(onDismissRequest = close, title = { Text("Open this link?") },
        text = { Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text("Its address can be mistaken for another one. It leads to:")
            Text(server, fontFamily = FontFamily.Monospace, fontWeight = FontWeight.Medium, style = LocalTextStyle.current.leftToRight())
        } },
        dismissButton = { TextButton(close) { Text("Cancel") } },
        confirmButton = { TextButton({ close(); openLink(context, address) }) { Text("Open") } })
}

private fun styled(part: WordsPart, color: Color, ink: Color, size: Int, covered: Boolean, found: List<IntRange>, mark: Color): AnnotatedString = buildAnnotatedString {
    append(part.text)
    for (one in part.marks) when (one.mark) {
        Mark.BOLD -> addStyle(SpanStyle(fontWeight = FontWeight.Bold), one.start, one.end)
        Mark.ITALIC -> addStyle(SpanStyle(fontStyle = FontStyle.Italic), one.start, one.end)
        Mark.STRIKE -> addStyle(SpanStyle(textDecoration = TextDecoration.LineThrough), one.start, one.end)
        Mark.CODE -> addStyle(SpanStyle(fontFamily = FontFamily.Monospace, fontSize = (size - 1).sp, background = ink.copy(alpha = .1f)), one.start, one.end)
        else -> Unit
    }
    for (link in part.links) {
        val struck = part.marks.any { it.mark == Mark.STRIKE && it.start <= link.start && link.end <= it.end }
        addStyle(SpanStyle(color, textDecoration = if (struck) TextDecoration.combine(listOf(TextDecoration.Underline, TextDecoration.LineThrough))
            else TextDecoration.Underline), link.start, link.end)
    }
    // What is covered doesn't tell that it has the words.
    for (one in found) if (!covered || part.hidden.none { it.start <= one.last && one.first < it.end }) addStyle(SpanStyle(background = mark), one.first, one.last + 1)
    if (covered) for (one in part.hidden) addStyle(SpanStyle(Color.Transparent, background = Color.Transparent, textDecoration = TextDecoration.None), one.start, one.end)
}

@Composable
private fun PlainPart(part: WordsPart, item: String, size: Int, outgoing: Boolean, open: (String) -> Unit, hold: (MessagePlace) -> Unit,
    last: LastLine?, found: Found?, menu: () -> Unit) {
    val line = (size + 5).sp
    val places = remember(part, found) { found?.places(part.text).orEmpty() }
    if (part.links.isEmpty() && part.marks.isEmpty() && places.isEmpty()) return Text(remember(part) { AnnotatedString(part.text) }, fontSize = size.sp, lineHeight = line, onTextLayout = { last?.of(it) })
    val haptic = LocalHapticFeedback.current
    val context = LocalContext.current
    val ink = LocalContentColor.current
    val color = if (outgoing) Tones.linkOut.now else Tones.linkIn.now
    val covered = part.hidden.isNotEmpty() && item !in unhidden
    val mark = MaterialTheme.colorScheme.primary.copy(alpha = .35f)
    val words = remember(part, color, ink, size, covered, places, mark) { styled(part, color, ink, size, covered, places, mark) }
    var layout by remember { mutableStateOf<TextLayoutResult?>(null) }
    val showMenu by rememberUpdatedState(menu)
    val showPlace by rememberUpdatedState(hold)
    val spots = remember(part, covered, open, context) {
        // First what covers a link.
        val shows = { unhidden[item] = Unit }
        (if (!covered) emptyList() else if (part.hidden.size > MANY) listOf(Spot(0, part.text.length, run = shows)) else part.hidden.map { Spot(it.start, it.end, run = shows) }) +
            part.links.filter { !covered || !part.hides(it) }.map { link ->
                link.place?.let { place -> Spot(link.start, link.end, { showPlace(place) }) { openPlace(context, place) } } ?: Spot(link.start, link.end) { open(link.address) }
            }
    }
    val taps = if (spots.isEmpty()) Modifier else Modifier.pointerInput(spots) {
        awaitEachGesture {
            val down = awaitFirstDown()
            val at = down.position
            val spot = layout?.let { shown ->
                // Only the letters around the finger, an emoji being several: to measure all takes so long that a finger that scrolls seems to tap.
                val near = shown.getOffsetForPosition(at).let { it - 16..it + 16 }.filter { it in shown.layoutInput.text.indices && shown.getBoundingBox(it).inflate(3f).contains(at) }
                spots.firstOrNull { spot -> near.any { it >= spot.start && it < spot.end } }
            } ?: return@awaitEachGesture
            down.consume()
            try {
                // Under load a quick scroll can come as no more than a finger that goes down here and up there.
                withTimeout(viewConfiguration.longPressTimeoutMillis) { waitForUpOrCancellation() }
                    ?.takeIf { (it.position - at).getDistance() < viewConfiguration.touchSlop }?.let { it.consume(); spot.run() }
            } catch (_: PointerEventTimeoutCancellationException) {
                haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                spot.hold?.invoke() ?: showMenu()
                do { val event = awaitPointerEvent(); event.changes.forEach { it.consume() } } while (event.changes.any { it.pressed })
            }
        }
    }
    val cover = if (!covered) Modifier else Modifier.clearAndSetSemantics {
        this[CoverKey] = Unit
        text = AnnotatedString(part.spoken)
        onClick("Show hidden text") { unhidden[item] = Unit; true }
    }.drawWithCache {
        val shape = layout?.takeIf { it.layoutInput.text == words }?.let { shown ->
            androidx.compose.ui.graphics.Path().apply {
                if (part.hidden.size > MANY) addRect(Rect(Offset.Zero, this@drawWithCache.size)) else for (one in part.hidden) addPath(shown.getPathForRange(one.start, one.end))
            }
        }
        val bounds = shape?.getBounds() ?: Rect.Zero
        val dice = java.util.Random(part.text.length.toLong())
        val grains = List((bounds.width * bounds.height / (14.dp.toPx() * 2.dp.toPx())).toInt().coerceAtMost(6000)) {
            Offset(bounds.left + dice.nextFloat() * bounds.width, bounds.top + dice.nextFloat() * bounds.height)
        }
        onDrawWithContent {
            drawContent()
            if (shape != null) clipPath(shape) {
                drawRect(ink, bounds.topLeft, bounds.size, alpha = .12f)
                drawPoints(grains, PointMode.Points, ink.copy(alpha = .55f), 1.4.dp.toPx(), StrokeCap.Round)
            }
        }
    }
    Text(words, cover.then(taps), fontSize = size.sp, lineHeight = line, onTextLayout = { layout = it; last?.of(it) })
}

/** Code that stands by itself. Its heading and frame say so, as its letters are those that a card shows a server in. */
@Composable
private fun CodeBlock(text: String, size: Int) {
    val ink = LocalContentColor.current
    val context = LocalContext.current
    Row(Modifier.padding(vertical = 4.dp).height(IntrinsicSize.Min).clip(RoundedCornerShape(6.dp)).background(ink.copy(alpha = .07f))) {
        Box(Modifier.width(3.dp).fillMaxHeight().background(ink.copy(alpha = .6f)))
        Column(Modifier.padding(start = 9.dp, end = 9.dp, bottom = 7.dp)) {
            Row(horizontalArrangement = Arrangement.spacedBy(20.dp)) {
                Text("Code", Modifier.padding(vertical = 5.dp), fontSize = 13.sp, fontWeight = FontWeight.SemiBold)
                Text("Copy", Modifier.clickable { copyPrivateText(context, "Code", text) }.padding(vertical = 5.dp), fontSize = 13.sp)
            }
            Text(text, fontFamily = FontFamily.Monospace, fontSize = (size - 2).sp, lineHeight = (size + 3).sp, style = LocalTextStyle.current.leftToRight())
        }
    }
}

/** For the menu: the words of [item] to choose from. Hidden ones only once they were shown. */
internal fun wordsToCopy(item: String, raw: String) =
    if (wordsShown(item)) plainWords(raw) else messageParts(raw).joinToString("\n") { it.masked }

@Composable
internal fun CopyPart(text: String, close: () -> Unit) {
    val context = LocalContext.current
    var field by remember { mutableStateOf(TextFieldValue(text)) }
    val chosen = text.substring(field.selection.min.coerceAtMost(text.length), field.selection.max.coerceAtMost(text.length))
    AlertDialog(onDismissRequest = close, title = { Text("Copy part of the text") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text("Hold a word, then drag the ends.", color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 14.sp)
                Box(Modifier.heightIn(max = 380.dp).verticalScroll(rememberScrollState())) {
                    androidx.compose.foundation.text.BasicTextField(field, { field = it.copy(text = text) }, Modifier.fillMaxWidth().cover(), readOnly = true,
                        textStyle = LocalTextStyle.current.copy(color = MaterialTheme.colorScheme.onSurface, fontSize = 17.sp, lineHeight = 24.sp),
                        cursorBrush = SolidColor(Color.Transparent))
                }
            }
        },
        dismissButton = { TextButton(close) { Text("Cancel") } },
        confirmButton = {
            val place = chosenPlace(chosen)
            TextButton({ place?.let { openPlace(context, it) }; close() }, enabled = place != null) { Text("Open in maps") }
            TextButton({ copyPrivateText(context, "Message", chosen); close() }, enabled = chosen.isNotBlank()) { Text("Copy") }
        })
}
