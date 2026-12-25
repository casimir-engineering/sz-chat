package org.telegram.friends

import android.graphics.BitmapFactory
import android.util.Base64
import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/** One line of what was done, with Undo while it can be taken back. */
@Composable
internal fun DoneRow(line: DoneLine, undo: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    Surface(shape = MaterialTheme.shapes.medium, color = colors.surfaceVariant.copy(alpha = .8f)) {
        val picture = remember(line) { line.picture?.let { runCatching {
            val bytes = Base64.decode(it, Base64.DEFAULT)
            BitmapFactory.decodeByteArray(bytes, 0, bytes.size)?.asImageBitmap()
        }.getOrNull() } }
        Row(Modifier.padding(start = 12.dp, end = if (line.undoable) 4.dp else 12.dp).heightIn(min = 36.dp), verticalAlignment = Alignment.CenterVertically) {
            if (picture != null) Image(picture, null, Modifier.padding(end = 12.dp, top = 8.dp, bottom = 8.dp).size(56.dp).clip(CircleShape),
                contentScale = ContentScale.Crop, alpha = if (line.state == DoneLine.State.UNDONE) .4f else 1f)
            Column(Modifier.weight(1f, fill = false).padding(vertical = 7.dp)) {
                Text(line.text, fontSize = 14.sp, lineHeight = 19.sp)
                when (line.state) {
                    DoneLine.State.UNDONE -> Text("Undone", color = colors.onSurfaceVariant, fontSize = 13.sp)
                    DoneLine.State.FAILED -> Text("Couldn’t undo this. It may have changed since.", color = colors.error, fontSize = 13.sp)
                    else -> Unit
                }
            }
            if (line.state == DoneLine.State.UNDOING) CircularProgressIndicator(Modifier.padding(horizontal = 14.dp).size(15.dp), strokeWidth = 2.dp)
            else if (line.undoable) TextButton(undo) { Text("Undo") }
        }
    }
}

@Composable
internal fun PauseCard(pause: Pause<*>) = Surface(shape = bubbleShape(false), color = MaterialTheme.colorScheme.surfaceVariant,
    contentColor = MaterialTheme.colorScheme.onSurface, modifier = Modifier.widthIn(max = 330.dp).semantics { liveRegion = LiveRegionMode.Polite }) {
    Column(Modifier.padding(start = 12.dp, end = 12.dp, top = 10.dp, bottom = 6.dp)) {
        when (pause) {
            is Pause.Card -> Question(pause)
            is Pause.Reading -> Question(pause)
            is Pause.Linked -> Question(pause)
            is Pause.Asking -> Question(pause)
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Question(card: Pause.Card) {
    val colors = MaterialTheme.colorScheme
    Text(card.title, fontWeight = FontWeight.SemiBold, fontSize = 16.sp)
    if (card.detail.isNotBlank()) Text(card.detail, Modifier.padding(top = 6.dp).heightIn(max = 220.dp).verticalScroll(rememberScrollState()), fontSize = 15.sp, lineHeight = 20.sp)
    if (card.rows.isNotEmpty()) PlanTree(card.rows)
    val note = when {
        card.again -> "I ask because I read text by other people for this."
        card.unsure -> "You allowed this, but I’m not sure who you meant."
        card.search -> "“Always search without asking” lets me send any words to DuckDuckGo or Bing, also from chats I read. You can take it back in the Assistant settings."
        card.always.isNotEmpty() -> "“Always allow this” lets me ${card.always} without asking. You can take it back in the Assistant settings."
        else -> ""
    }
    if (note.isNotEmpty()) Text(note, Modifier.padding(top = 8.dp), color = colors.onSurfaceVariant, fontSize = 13.sp, lineHeight = 17.sp)
    FlowRow(Modifier.fillMaxWidth().padding(top = 4.dp), horizontalArrangement = Arrangement.End) {
        TextButton({ card.answer.complete(Pause.Card.Reply.NO) }) { Text("Don’t") }
        if (card.search || card.always.isNotEmpty()) TextButton({ card.answer.complete(Pause.Card.Reply.ALWAYS) }) { Text(if (card.search) "Always search without asking" else "Always allow this") }
        Button({ card.answer.complete(Pause.Card.Reply.ONCE) }) { Text(card.action) }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Question(reading: Pause.Reading) {
    val one = reading.chat != null
    Text(if (one) "May I read the chat “${reading.title}”?" else "May I read your chats?", fontWeight = FontWeight.SemiBold, fontSize = 16.sp)
    Text((if (reading.linked && !reading.blocked) "“All chats” includes your linked apps. " else "") + "Names and messages I read go to OpenRouter and the company that runs the model.",
        Modifier.padding(top = 6.dp), color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 14.sp, lineHeight = 19.sp)
    var lasting by remember(reading) { mutableStateOf(false) }
    if (!reading.blocked) HowLong("Only this time", lasting, Modifier.padding(top = 10.dp)) { lasting = it }
    fun answer(reach: Pause.Reading.Reach) { reading.answer.complete(Pause.Reading.Reply(reach, lasting)) }
    FlowRow(Modifier.fillMaxWidth().padding(top = 4.dp), horizontalArrangement = Arrangement.End) {
        TextButton({ answer(Pause.Reading.Reach.NO) }) { Text("No") }
        if (!reading.blocked) TextButton({ answer(Pause.Reading.Reach.ALL) }) { Text("All chats") }
        if (one) Button({ answer(Pause.Reading.Reach.CHAT) }) { Text("This chat") }
    }
}

/** The folders of a plan and who comes into them, all of it. */
@Composable
private fun PlanTree(rows: List<PlanRow>) {
    val colors = MaterialTheme.colorScheme
    LazyColumn(Modifier.padding(top = 8.dp).fillMaxWidth().heightIn(max = (LocalConfiguration.current.screenHeightDp * .45f).dp)) {
        items(rows) { row ->
            Column(Modifier.padding(start = (row.depth.coerceAtMost(6) * 16).dp, bottom = 8.dp)) {
                Text(buildAnnotatedString {
                    withStyle(SpanStyle(fontWeight = FontWeight.SemiBold)) { append(row.name) }
                    if (row.new) withStyle(SpanStyle(color = colors.primary, fontSize = 13.sp)) { append("  New") }
                }, fontSize = 15.sp, lineHeight = 20.sp)
                if (row.chats.isNotEmpty()) Text(row.chats.joinToString(", "), color = colors.onSurfaceVariant, fontSize = 14.sp, lineHeight = 19.sp)
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Question(linked: Pause.Linked) {
    Text(if (linked.folders) "Your chosen folders now include chats of your linked apps." else "All chats now includes your linked apps.",
        fontWeight = FontWeight.SemiBold, fontSize = 16.sp, lineHeight = 21.sp)
    Text("Names and messages I read there also go to OpenRouter and the company that runs the model.",
        Modifier.padding(top = 6.dp), color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 14.sp, lineHeight = 19.sp)
    FlowRow(Modifier.fillMaxWidth().padding(top = 4.dp), horizontalArrangement = Arrangement.End) {
        TextButton({ linked.answer.complete(false) }) { Text("Not these") }
        Button({ linked.answer.complete(true) }) { Text("Continue") }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Question(asking: Pause.Asking) {
    var text by remember(asking) { mutableStateOf("") }
    Text(asking.question, Modifier.heightIn(max = 260.dp).verticalScroll(rememberScrollState()), fontSize = 16.sp, lineHeight = 21.sp)
    asking.choices.forEachIndexed { place, choice -> OutlinedButton({ asking.answer.complete(Pause.Asking.Reply(choice, place)) }, Modifier.fillMaxWidth().padding(top = 4.dp)) { Text(choice) } }
    OutlinedTextField(text, { text = it.take(2000) }, Modifier.fillMaxWidth().padding(top = 8.dp),
        placeholder = { Text(if (asking.choices.isEmpty()) "Your answer" else "Or write your answer") }, maxLines = 5)
    FlowRow(Modifier.fillMaxWidth().padding(top = 4.dp), horizontalArrangement = Arrangement.End) {
        TextButton({ asking.answer.complete(null) }) { Text("Skip") }
        Button({ asking.answer.complete(Pause.Asking.Reply(text.trim())) }, enabled = text.isNotBlank()) { Text("Answer") }
    }
}

/** For how long it can read: [short], or until the person turns it off. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun HowLong(short: String, lasting: Boolean, modifier: Modifier = Modifier, enabled: Boolean = true, change: (Boolean) -> Unit) =
    SingleChoiceSegmentedButtonRow(modifier.fillMaxWidth()) {
        listOf(false to short, true to "Until I turn it off").forEachIndexed { index, (until, label) ->
            SegmentedButton(lasting == until, { change(until) }, SegmentedButtonDefaults.itemShape(index, 2), enabled = enabled, icon = {}) {
                Text(label, fontSize = 14.sp, fontWeight = if (lasting == until) FontWeight.SemiBold else FontWeight.Normal)
            }
        }
    }
