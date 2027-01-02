package org.telegram.friends

import android.icu.lang.UCharacter
import android.icu.lang.UProperty
import android.icu.text.BreakIterator
import androidx.compose.foundation.clickable
import androidx.compose.ui.draw.clip
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.layout
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.ResolvedTextDirection
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.json.JSONObject

/** What happened to an own message, where a sign says it as well as words do. */
private enum class Sign { WAITING, SENT, READ }

private fun outcome(item: JSONObject): String = item.optJSONObject("status")?.string("state").orEmpty().ifEmpty {
    if (item.string("kind") == "transfer") item.string("state") else ""
}

/** Whether an own message didn't arrive and nothing more is tried. */
internal fun notSent(item: JSONObject) = item.string("direction") == "out" && outcome(item) == "failed"

/** What deleting own and others' messages here means for the others. Those that weren't sent they never had: null when there are no others to speak of. */
internal fun afterDeleting(items: List<JSONObject>): String? {
    val failed = items.count { notSent(it) && !left(it) }
    val waiting = items.count { signOf(it) == Sign.WAITING }
    val one = items.size == 1
    return when {
        items.isNotEmpty() && failed == items.size -> null
        failed + waiting == 0 -> if (one) "It will be deleted from this phone only." else "They will be deleted from this phone only."
        failed + waiting < items.size -> "They will be deleted from this phone only. The others in this chat still have what was sent."
        one -> "If it’s already on its way, the others in this chat still get it."
        else -> "What is already on its way still reaches the others in this chat."
    }
}

// The same signs mean the same in the list of chats: a clock while a message is only on this device, one tick as soon as it
// has left it, also when it waits somewhere for a friend who is offline, and two once it was read.
private fun signOf(item: JSONObject): Sign? = if (item.string("direction") != "out") null else when (outcome(item)) {
    "delivered" -> if (item.optBoolean("read")) Sign.READ else Sign.SENT
    "queued", "connecting", "offered", "sending", "accepted_by_owner" -> if (left(item)) Sign.SENT else Sign.WAITING
    // Sent in the linked app itself, or from another device. The state is only about getting the file to this phone, so the
    // sign needs the library's word that it went out.
    in FETCHED -> if (left(item)) Sign.SENT else null
    else -> null
}

private val FETCHED = setOf("waiting_for_you", "receiving", "received")

private fun left(item: JSONObject) = item.optBoolean("sent") || item.optJSONObject("status")?.optBoolean("sent") == true

/** What a sign stands for, for the menu of a message. Null where it is said under the message already. */
internal fun signMeaning(item: JSONObject): String? = if (signOf(item) == null || waits(item)) null else if (outcome(item) in FETCHED) "Sent" else
    item.optJSONObject("status")?.string("label").orEmpty().ifEmpty { item.string("status_label") }.ifEmpty { null }

/** Whether it can't go out now. The words say what for. */
internal fun waitingToSend(item: JSONObject) = signOf(item) == Sign.WAITING

private fun waits(item: JSONObject) = outcome(item) in setOf("queued", "connecting") && !left(item) &&
    item.optJSONObject("status")?.string("label") != "Queued"

/** Whether there is anything to say at the end of a message. Not each one has a time. */
internal fun hasEnd(item: JSONObject) = signOf(item).let { it != null || messageDetail(item, true).isNotBlank() }

/** When a message was sent, and whether it arrived. What a sign can't say, such as whom it waits for, stays in words. [outgoing]: on the color of own bubbles. */
@Composable
internal fun MessageEnd(item: JSONObject, outgoing: Boolean, modifier: Modifier = Modifier, ink: Color? = null) {
    val sign = signOf(item)
    val words = messageDetail(item, sign == null || waits(item))
    if (words.isBlank() && sign == null) return
    val color = ink ?: if (outgoing) Tones.timeOut.now else Tones.timeIn.now
    Row(modifier.heightIn(min = 15.dp), Arrangement.spacedBy(3.dp), Alignment.CenterVertically) {
        if (words.isNotBlank()) Text(words, Modifier.weight(1f, fill = false), style = Texts.messageTime, color = color)
        if (sign != null) SentSign(sign, if (!outgoing) color else if (sign == Sign.WAITING) Tones.clockOut.now else Tones.checkOut.now, signMeaning(item) ?: "Not sent yet")
    }
}

/** The ground for a time without a bubble around it. */
@Composable
internal fun Modifier.timeGround() = background(Tones.service.now, CircleShape).heightIn(min = 17.dp).padding(horizontal = 6.dp, vertical = 1.dp)

/** The time on a sticker, in its corner. What needs more words has no room there, and stands below. */
@Composable
internal fun BoxScope.TimeOnSticker(item: JSONObject) {
    if (hasEnd(item)) Box(Modifier.align(Alignment.BottomEnd).padding(end = 5.dp, bottom = 6.dp).timeGround()) {
        MessageEnd(item, false, ink = Tones.serviceText.now)
    }
}

internal fun fitsOnSticker(item: JSONObject, height: Dp) = height >= 70.dp && !waits(item)

@Composable
private fun SentSign(sign: Sign, color: Color, meaning: String) {
    val said = Modifier.semantics { contentDescription = meaning }
    when (sign) {
        Sign.WAITING -> Canvas(said.size(11.dp)) {
            val line = 1.dp.toPx()
            drawCircle(color, size.minDimension / 2 - line / 2, style = Stroke(line))
            drawLine(color, center, Offset(center.x, center.y - 3.dp.toPx()), line, StrokeCap.Round)
            drawLine(color, center, Offset(center.x + 2.4.dp.toPx(), center.y), line, StrokeCap.Round)
        }
        Sign.SENT -> Icon(painterResource(R.drawable.list_check), null, said.size(14.dp, 12.dp), tint = color)
        Sign.READ -> Box(said.size(18.dp, 12.dp)) {
            Icon(painterResource(R.drawable.list_halfcheck), null, Modifier.align(Alignment.CenterEnd).size(14.dp, 12.dp), tint = color)
            Icon(painterResource(R.drawable.list_check), null, Modifier.align(Alignment.CenterStart).size(14.dp, 12.dp), tint = color)
        }
    }
}

/** How far the last line of a message goes. Known once it was measured. */
internal class LastLine {
    var end = Float.MAX_VALUE
        private set

    fun of(shown: TextLayoutResult) {
        val line = shown.lineCount - 1
        // A line that starts at the right has its end where the time would be.
        end = if (shown.getParagraphDirection(shown.getLineStart(line)) == ResolvedTextDirection.Rtl) Float.MAX_VALUE else shown.getLineRight(line)
    }

    /** For a row that comes last. */
    fun row() = Modifier.layout { row, room ->
        val shown = row.measure(room)
        end = shown.width.toFloat()
        layout(shown.width, shown.height) { shown.placeRelative(0, 0) }
    }
}

/** What a message holds, with the time at the right on its last line, or below that where it has no room. Without [last] the time isn't here. */
@Composable
internal fun WithTime(last: LastLine?, time: @Composable () -> Unit, held: @Composable ColumnScope.() -> Unit) =
    if (last == null) Column(content = held) else Layout({ Column(content = held); Box { time() } }) { (text, end), room ->
        val loose = Constraints(maxWidth = room.maxWidth)
        val clock = end.measure(loose)
        val shown = text.measure(loose)
        val gap = 8.dp.roundToPx()
        val beside = clock.width > 0 && last.end < Float.MAX_VALUE && last.end + gap + clock.width <= room.maxWidth
        val width = maxOf(shown.width, if (beside) kotlin.math.ceil(last.end).toInt() + gap + clock.width else clock.width, room.minWidth)
        val height = if (beside) shown.height + 1.dp.roundToPx() else shown.height + clock.height
        layout(width, height) {
            shown.placeRelative(0, 0)
            clock.placeRelative(width - clock.width, height - clock.height)
        }
    }

/** A message of one to three emoji and nothing else: how large it is drawn, and as what. */
internal class LargeEmoji(val size: Int, val text: String)

/** Null for any other message. The rule is the same in the apps for iPhone and Mac. */
internal fun largeEmoji(raw: String): LargeEmoji? {
    val text = raw.trim()
    if (text.isEmpty() || text.length > 100) return null
    // Ordinary text cannot be an emoji-only bubble. Avoid splitting it into graphemes.
    if (!UCharacter.hasBinaryProperty(text.codePointAt(0), UProperty.EMOJI)) return null
    val cuts = BreakIterator.getCharacterInstance().apply { setText(text) }
    val drawn = StringBuilder()
    var count = 0
    var from = 0
    while (true) {
        val to = cuts.next()
        if (to == BreakIterator.DONE) break
        val one = text.substring(from, to)
        from = to
        if (one.isBlank()) {
            drawn.append(one)
            continue
        }
        val first = one.codePointAt(0)
        // Digits, # and * are only signs, unless they stand on a key.
        val picture = UCharacter.hasBinaryProperty(first, UProperty.EMOJI) && one[0] !in "©®™" && (first > 127 || '\u20E3' in one)
        if (!picture || ++count > 3) return null
        drawn.append(one)
        // Some keyboards send a heart without the sign for its colors.
        if (one.length == Character.charCount(first) && !UCharacter.hasBinaryProperty(first, UProperty.EMOJI_PRESENTATION)) drawn.append('\uFE0F')
    }
    // Several line breaks in a row count as one, or the message would grow many screens high.
    return LargeEmoji(listOf(46, 38, 30)[count - 1], drawn.replace(Regex("\\s*\\R\\s*"), "\n"))
}

/** The color of a person's name in a group, always the same for the same person. */
@Composable
internal fun personColor(item: JSONObject): Color =
    Tones.people[Math.floorMod(item.string("sender_id").ifEmpty { item.string("sender") }.hashCode(), Tones.people.size)].now
