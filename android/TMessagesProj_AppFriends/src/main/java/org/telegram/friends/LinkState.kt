package org.telegram.friends

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import kotlinx.coroutines.delay
import org.json.JSONObject

/** Whether messages of a linked app come in, as the library last heard. */
internal class LinkState(private val state: String, val since: Long, val checked: Long, private val heard: Long,
                         /** Why, where the library knows: looking, computer or app. */
                         val cause: String) {
    enum class Shown { OK, STARTING, DOWN }

    /** [ok] only while the last sign of life is recent by this phone's own clock. After a long sleep an old one is no news. */
    fun shown(now: Long) = when (state) {
        "ok" -> if (now - heard in -FRESH..FRESH) Shown.OK else Shown.STARTING
        "down", "needs_you" -> Shown.DOWN
        else -> Shown.STARTING
    }

    companion object {
        private const val FRESH = 2 * 60_000L

        fun of(list: JSONObject?): Map<String, LinkState> = list?.entries("link_state").orEmpty().associate { row ->
            row.string("app_id") to LinkState(row.string("state"), row.optLong("since_ms"), row.optLong("checked_ms"), row.optLong("heard_ms"), row.string("cause"))
        }
    }
}

/** The time for the dots and lines. It is right in the first picture after the app comes back. */
@Composable
internal fun rememberLinkClock(running: Boolean): Long {
    val owner = LocalLifecycleOwner.current
    var now by remember { mutableLongStateOf(System.currentTimeMillis()) }
    LaunchedEffect(owner, running) {
        if (running) owner.repeatOnLifecycle(Lifecycle.State.STARTED) {
            while (true) { now = System.currentTimeMillis(); delay(5_000) }
        }
    }
    return now
}

private val green = Color(0xFF2EA043)
private val orange = Color(0xFFE08600)
private val red = Color(0xFFD32F2F)

private fun color(shown: LinkState.Shown) = when (shown) {
    LinkState.Shown.OK -> green
    LinkState.Shown.STARTING -> orange
    LinkState.Shown.DOWN -> red
}

/** "10:30", "yesterday 22:10", "Monday 22:10", "3 Oct". */
internal fun linkSince(ms: Long): String {
    val day = chatDay(ms) ?: return ""
    return when (val label = dayLabel(day)) {
        "Today" -> clockLabel(ms)
        "Yesterday" -> "yesterday ${clockLabel(ms)}"
        else -> if (day.isAfter(java.time.LocalDate.now().minusDays(7))) "$label ${clockLabel(ms)}" else label
    }
}

/** The "!" is for those who don't tell the colors apart. */
@Composable
internal fun LinkMark(shown: LinkState.Shown) {
    Box(Modifier.size(14.dp), Alignment.Center) {
        if (shown == LinkState.Shown.DOWN) Box(Modifier.fillMaxSize().background(red, CircleShape), Alignment.Center) {
            Text("!", Modifier.clearAndSetSemantics {}, color = Color.White, fontSize = 10.sp, lineHeight = 10.sp, fontWeight = FontWeight.Bold)
        } else Box(Modifier.size(9.dp).background(color(shown), CircleShape))
    }
}

/** On the app's tab. [open], where a tap on it says more than the tab itself does. */
@Composable
internal fun LinkDot(link: LinkState?, needs: Boolean, now: Long, open: (() -> Unit)?) {
    if (link == null && !needs) return
    val shown = if (needs) LinkState.Shown.DOWN else link!!.shown(now)
    Box(Modifier.size(14.dp), Alignment.Center) {
        Box(Modifier.semantics { contentDescription = if (needs) "Needs you" else LinkWords.stateWords(shown) }) { LinkMark(shown) }
        open?.let { TapAround(it) }
    }
}

/** At the top of the app's tab, where the card is when something is to be done. */
@Composable
internal fun LinkLine(link: LinkState, now: Long, open: () -> Unit) {
    val shown = link.shown(now)
    val text = when (shown) {
        LinkState.Shown.OK -> if (link.checked > 0) "Connected · checked ${clockLabel(link.checked)}" else "Connected"
        LinkState.Shown.STARTING -> "Checking the connection. Messages can come a little late."
        LinkState.Shown.DOWN -> LinkWords.downWords(link)
    }
    Text(text.asLabel(), Modifier.fillMaxWidth().clickable(onClickLabel = "About the connection", role = Role.Button, onClick = open)
        .padding(horizontal = 16.dp, vertical = 7.dp), fontSize = 13.sp,
        color = if (shown == LinkState.Shown.DOWN) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant)
}
