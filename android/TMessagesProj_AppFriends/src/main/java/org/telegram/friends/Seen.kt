package org.telegram.friends

import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.runtime.*
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import org.json.JSONObject

private const val SEEN = "chats.seen"

/** The newest message in a row that people wrote or sent, or null for a day, a call or the line above new ones. */
private fun newestOf(row: JSONObject): String? = messagesIn(row).filter { it.string("kind") in setOf("message", "transfer") && it.string("event").isEmpty() }
    .reduceOrNull { one, next -> if (next.optLong("sent_ms") >= one.optLong("sent_ms")) next else one }?.string("item_id")?.ifEmpty { null }

/** The friend's messages in a row. */
private fun theirs(row: JSONObject) = messagesIn(row).filter { it.string("direction") == "in" }.map { it.string("item_id") }

/**
 * Tells how far the person has seen a chat with a friend: up to the newest message that stood on the screen, not up to the newest there is.
 * Whether the friend is told is for the library to know. [covered]: something lies over the messages.
 */
@Composable
internal fun TellSeen(chat: String, list: LazyListState, history: List<JSONObject>, covered: Boolean) {
    if (!FriendsHost.agreed(SEEN)) return
    val owner = LocalLifecycleOwner.current
    val rows by rememberUpdatedState(history)
    val free by rememberUpdatedState(!covered && LocalWindowInfo.current.isWindowFocused)
    val enough = with(LocalDensity.current) { 24.dp.roundToPx() }
    LaunchedEffect(chat, list, owner) {
        var told: String? = null
        val shownBefore = mutableSetOf<String>()
        owner.repeatOnLifecycle(Lifecycle.State.RESUMED) {
            snapshotFlow {
                // The newest one is at the bottom, where the writing field may still cover a part of it.
                if (!free || AppLock.locked || list.isScrollInProgress) return@snapshotFlow null
                val shown = list.layoutInfo.visibleItemsInfo.filter { it.offset + it.size >= minOf(it.size, enough) }
                    .mapNotNull { place -> rows.getOrNull(place.index)?.takeIf { it.string("item_id") == place.key } }
                shown.firstNotNullOfOrNull(::newestOf)?.let { it to shown.flatMap(::theirs) }
            }.collectLatest { now ->
                val (seen, visible) = now ?: return@collectLatest
                // A message that crossed with the person's own stands above it: the same newest one is told once more.
                if (seen == told && shownBefore.containsAll(visible)) return@collectLatest
                delay(220) // Until an opening page or a jump has settled.
                val before = if (told == null) -1 else rows.indexOfFirst { newestOf(it) == told }
                if (before >= 0 && before < rows.indexOfFirst { newestOf(it) == seen } || AppLock.locked) return@collectLatest
                try {
                    FriendsHost.call("seen", JSONObject().put("conversation_id", chat).put("item_id", seen))
                    told = seen
                    shownBefore += visible
                } catch (cancel: CancellationException) { throw cancel }
                catch (_: Exception) { /* The next one tells it. */ }
            }
        }
    }
}
