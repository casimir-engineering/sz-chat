package org.telegram.friends

import android.content.Context
import android.widget.Toast
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import org.json.JSONObject

/** How the lists of chats are sorted on this phone: everywhere the same, also after a restart. */
internal object ChatOrder {
    private var said: Toast? = null
    private fun saved(context: Context) = context.getSharedPreferences("chat_order", Context.MODE_PRIVATE)

    var unreadFirst by mutableStateOf(false)
        private set
    /** The chats that were unread when a list was last shown. One that was read since keeps its place until it is shown again. */
    var kept by mutableStateOf(emptySet<String>())

    /** There has been something to sort. Kept, so that the button is there from the first moment. */
    var useful by mutableStateOf(false)
        private set

    fun install(context: Context) {
        unreadFirst = saved(context).getBoolean("unread_first", false)
        useful = saved(context).getBoolean("useful", false)
    }

    fun seen(context: Context, chats: Int) {
        if (useful || chats < 2) return
        useful = true
        saved(context).edit().putBoolean("useful", true).apply()
    }

    fun switch(context: Context) {
        unreadFirst = !unreadFirst
        kept = emptySet()
        saved(context).edit().putBoolean("unread_first", unreadFirst).apply()
        said?.cancel()
        said = Toast.makeText(context.applicationContext, if (unreadFirst) "Unread first" else "Newest first", Toast.LENGTH_SHORT).also { it.show() }
    }
}

/** Also a chat marked by hand, and somebody who asks to be added. */
internal fun isUnread(row: JSONObject, reminders: Set<String>) = row.optInt("unread_count") > 0 || row.optBoolean("unread") ||
    row.string("conversation_id") in reminders || incomingRequest(row)

/** Pinned chats, then those in [unread], then the others, each by their last message. */
internal fun unreadFirst(rows: List<JSONObject>, pins: List<String>, unread: Set<String>): List<JSONObject> {
    val pinned = pins.toSet()
    return rows.sortedWith(compareBy<JSONObject> { if (listKey(it) in pinned) 0 else if (listKey(it) in unread) 1 else 2 }
        .thenByDescending { it.optLong("timestamp_ms") })
}

/** In the header. Filled while the unread chats come first. */
@Composable
internal fun OrderButton() {
    if (!ChatOrder.useful) return
    val context = androidx.compose.ui.platform.LocalContext.current
    val on = ChatOrder.unreadFirst
    val colors = MaterialTheme.colorScheme
    Box(contentAlignment = Alignment.Center) {
        if (on) Box(Modifier.size(34.dp).background(colors.primary, CircleShape))
        TelegramButton(R.drawable.unread_first, if (on) "Unread chats first, on" else "Unread chats first, off", if (on) colors.onPrimary else colors.primary) {
            ChatOrder.switch(context)
        }
    }
}
