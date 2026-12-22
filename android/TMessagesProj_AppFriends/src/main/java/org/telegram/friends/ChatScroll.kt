package org.telegram.friends

import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.runtime.*
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.dp
import org.json.JSONObject

internal fun readingEarlier(index: Int, offset: Int, nearEnd: Int) =
    index > 0 || offset > nearEnd

// With reverseLayout, stable item keys move the old first item to index 1
// during measurement. Capture the PREVIOUS position before that happens and
// opt out of key anchoring for this layout pass only if following the tail.
@Composable
internal fun followMessages(
    list: LazyListState,
    history: List<JSONObject>,
    sent: Int,
    highlight: String = "",
): Boolean {
    val threshold = with(LocalDensity.current) { 40.dp.roundToPx() }
    val away by remember(list, threshold) {
        derivedStateOf { readingEarlier(list.firstVisibleItemIndex, list.firstVisibleItemScrollOffset, threshold) }
    }
    val newest = history.firstOrNull()?.string("item_id")
    val cursor = remember(list) { ChatCursor() }
    DisposableEffect(list, newest, sent, highlight) {
        val target = cursor.move(newest, sent, highlight, away || list.isScrollInProgress)
        if (target != null) {
            val index = if (target.isEmpty()) 0 else history.indexOfFirst { it.string("item_id") == target }
            if (index >= 0) list.requestScrollToItem(index)
        }
        onDispose {}
    }
    return away
}

internal class ChatCursor {
    private var latest: String? = null
    private var submissions = 0
    private var highlighted = ""

    // Empty is the newest item. Null lets stable keys preserve a reader's
    // position. A search result is jumped to once, not on every update.
    fun move(newest: String?, sent: Int, highlight: String, reading: Boolean): String? {
        val jump = when {
            sent != submissions -> ""
            highlight.isNotBlank() && highlight != highlighted -> highlight
            newest != null && newest != latest && !reading -> ""
            else -> null
        }
        highlighted = highlight
        latest = newest
        submissions = sent
        return jump
    }
}
