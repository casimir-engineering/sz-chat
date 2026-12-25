package org.telegram.friends

import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/** Answers "do my messages arrive?" for a linked app. [name] is the app's own, from its data. */
internal class LinkWords(val state: String, val text: String, val more: List<String>) {
    companion object {
        private const val DAY = 24 * 60 * 60_000L

        fun of(link: LinkState, now: Long, name: String): LinkWords = when (val shown = link.shown(now)) {
            LinkState.Shown.OK -> LinkWords(stateWords(shown), "New messages arrive right away.",
                listOfNotNull(link.checked.takeIf { it > 0 }?.let { "Last checked at ${clockLabel(it)}." }))
            LinkState.Shown.STARTING -> LinkWords(stateWords(shown), "Messages can come a little late. You don’t need to do anything.",
                listOfNotNull(SENDING, link.since.takeIf { it > 0 }?.let { "Since ${linkSince(it)}." }))
            LinkState.Shown.DOWN -> LinkWords(stateWords(shown), downWords(link), listOfNotNull(
                // What waits longer than a day counts as not sent.
                SENDING.takeIf { link.since > 0 && now - link.since < DAY },
                if (link.cause == "app") "The computer you connected $name on can be reached. Check there that $name is open and signed in."
                else "If this takes long, check that the computer you connected $name on is switched on, awake and has internet."))
        }

        private const val SENDING = "Messages you send now go out by themselves once the connection is back."

        fun stateWords(shown: LinkState.Shown) = when (shown) {
            LinkState.Shown.OK -> "Connected"
            LinkState.Shown.STARTING -> "Checking the connection"
            LinkState.Shown.DOWN -> "Not connected"
        }

        fun downWords(link: LinkState) = (if (link.since > 0) "No new messages since ${linkSince(link.since)}." else "No new messages right now.") +
            " They will arrive when the connection is back."
    }
}

/** Opened from the dot on the app's tab and from the line above its chats. It follows the state while it is open. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun LinkSheet(app: PluginApp, icon: String, link: LinkState, now: Long, close: () -> Unit) {
    val words = LinkWords.of(link, now, app.name)
    val quiet = MaterialTheme.colorScheme.onSurfaceVariant
    ModalBottomSheet(onDismissRequest = close, sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = MaterialTheme.colorScheme.surface) {
        Column(Modifier.fillMaxWidth().padding(start = 20.dp, end = 20.dp, bottom = 28.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(14.dp)) {
                AppIcon(app.source, app.name, 44.dp, icon = icon)
                Column(Modifier.weight(1f)) {
                    Text(app.name, Modifier.semantics { heading() }, fontSize = 20.sp, fontWeight = FontWeight.SemiBold, maxLines = 1,
                        overflow = TextOverflow.Ellipsis)
                    Row(Modifier.padding(top = 2.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        LinkMark(link.shown(now))
                        Text(words.state, Modifier.semantics { liveRegion = LiveRegionMode.Polite }, fontSize = 15.sp, color = quiet)
                    }
                }
            }
            Text(words.text, Modifier.padding(top = 18.dp), fontSize = 16.sp, lineHeight = 22.sp)
            words.more.forEach { Text(it.asLabel(), Modifier.padding(top = 10.dp), fontSize = 14.sp, lineHeight = 20.sp, color = quiet) }
        }
    }
}

/** Takes the taps around something small, 48 dp wide and high, without moving anything. Lies inside a 48 dp high tab. */
@Composable
internal fun TapAround(open: () -> Unit) {
    val now by rememberUpdatedState(open)
    Box(Modifier.requiredSize(48.dp).pointerInput(Unit) { detectTapGestures { now() } })
}
