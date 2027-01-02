package org.telegram.friends

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.shenzhen.friends.plugin.FriendsException
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.json.JSONObject

// Own messages that didn't go out: a mark beside each, and under the last one in a row what can be done about them.

/** Those that didn't go out, oldest first, by the row under which they are spoken of: the newest of those that follow each other. [rows]: newest first. */
internal fun notSentRuns(rows: List<JSONObject>): Map<String, List<JSONObject>> {
    val runs = mutableMapOf<String, MutableList<JSONObject>>()
    var run: MutableList<JSONObject>? = null
    for (row in rows) {
        val messages = messagesIn(row)
        var failed = false
        // Accumulate newest first, including within an album, then reverse the run once.
        for (index in messages.indices.reversed()) {
            val item = messages[index]
            if (!notSent(item)) continue
            val current = run ?: runs.getOrPut(row.string("item_id")) { mutableListOf() }
            current.add(item)
            run = current
            failed = true
        }
        if (!failed) run = null
    }
    runs.values.forEach { it.reverse() }
    return runs
}

private fun retryOf(item: JSONObject) = item.entries("actions").firstOrNull { it.string("action") == "retry_item" && canRunInline(it) }?.let { messageCommand(item, it) }

/** Sends what didn't go out, or gets what didn't arrive. */
internal class Retry(private val scope: CoroutineScope, private val say: (String?) -> Unit) {
    private val under = mutableStateMapOf<String, Unit>()

    /** Whether it was just asked for. */
    fun busy(item: JSONObject) = item.string("item_id") in under

    /** One after the other, so that they keep their order. A second tap before they are under way does nothing. */
    fun send(items: List<JSONObject>) {
        val due = items.filterNot(::busy).mapNotNull { item -> retryOf(item)?.let { item to it } }
        if (due.isEmpty()) return
        say(null)
        for ((item, _) in due) under[item.string("item_id")] = Unit
        scope.launch {
            try {
                for ((item, command) in due) {
                    try { FriendsHost.call(command.name, command.arguments()) }
                    catch (cancel: CancellationException) { throw cancel }
                    catch (failure: Exception) {
                        // It is under way already.
                        if ((failure as? FriendsException)?.code == "stale") continue
                        say(if (item.string("direction") == "out") "Couldn’t send this. Try again." else "Couldn’t download this. Try again.")
                        break
                    }
                }
                // Until the chat shows that they are on their way.
                delay(700)
            } finally { for ((item, _) in due) under.remove(item.string("item_id")) }
        }
    }
}

@Composable
internal fun rememberRetry(failed: (String?) -> Unit): Retry {
    val scope = rememberCoroutineScope()
    val say by rememberUpdatedState(failed)
    return remember(scope) { Retry(scope) { say(it) } }
}

/** Why it didn't go out, or only that it didn't. */
private fun whyNotSent(item: JSONObject): String {
    val said = item.optJSONObject("status")?.string("label").orEmpty().ifBlank { item.string("status_label") }
    return if (said.isBlank() || said == "Failed") "Not sent" else said.removePrefix("Not sent · ")
}

/** Under own messages that didn't go out. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun NotSentLine(items: List<JSONObject>, retry: Retry, enabled: Boolean) {
    val left = items.filterNot(retry::busy)
    if (left.isEmpty()) return
    val color = Tones.danger.now
    Box(Modifier.fillMaxWidth().padding(start = 40.dp, end = TAIL + 2.dp), Alignment.CenterEnd) {
        FlowRow(Modifier.onPhoto(), Arrangement.spacedBy(2.dp, Alignment.End)) {
            Text(if (left.size == 1) whyNotSent(left.single()) else "${left.size} messages not sent".asLabel(),
                Modifier.align(Alignment.CenterVertically).padding(vertical = 3.dp), fontSize = 13.sp, color = color)
            if (left.any { retryOf(it) != null }) AgainButton("Try again", color, Modifier.align(Alignment.CenterVertically).clip(CircleShape)
                .clickable(enabled, role = Role.Button) { retry.send(left) })
        }
    }
}

/** An arrow in a circle and what it does. */
@Composable
internal fun AgainButton(label: String, color: Color, modifier: Modifier = Modifier) = Row(modifier.heightIn(min = 34.dp).padding(horizontal = 8.dp),
    Arrangement.spacedBy(4.dp), Alignment.CenterVertically) {
    Icon(painterResource(R.drawable.msg_retry), null, Modifier.size(18.dp), color)
    Text(label, fontSize = 13.sp, fontWeight = FontWeight.SemiBold, color = color)
}

/** A row of a chat, and what stands [under] it. */
@Composable
internal fun WithUnder(modifier: Modifier, under: (@Composable () -> Unit)?, row: @Composable () -> Unit) = Column(modifier.fillMaxWidth()) {
    row()
    under?.invoke()
}

/** Beside an own message that didn't go out. A tap offers what can be done with that one. */
@Composable
internal fun FailedMark(modifier: Modifier, again: (() -> Unit)?, delete: (() -> Unit)?) = Box(modifier) {
    var open by remember { mutableStateOf(false) }
    Box(Modifier.size(20.dp).clip(CircleShape).background(Tones.danger.now)
        .then(if (again == null && delete == null) Modifier else Modifier.clickable(onClickLabel = "Not sent", role = Role.Button) { open = true }), Alignment.Center) {
        Text("!", color = Color.White, fontSize = 14.sp, fontWeight = FontWeight.Bold)
    }
    DropdownMenu(open, { open = false }) {
        if (again != null) MenuEntry("Try again", R.drawable.msg_retry) { open = false; again() }
        if (delete != null) MenuEntry("Delete", R.drawable.msg_delete, destructive = true) { open = false; delete() }
    }
}
