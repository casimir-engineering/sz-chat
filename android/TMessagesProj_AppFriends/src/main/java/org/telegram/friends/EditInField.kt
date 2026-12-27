package org.telegram.friends

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.shenzhen.friends.plugin.FriendsException
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.withContext
import org.json.JSONObject

/** A sent message that is being changed in the writing field. What was written there before waits in the chat's own draft. */
@Stable
internal class Changing(val item: String, before: String, val question: JSONObject? = null) {
    var before by mutableStateOf(before)
        private set
    val draft = mutableStateOf(Draft(before, plain = true))
    var saving by mutableStateOf(false)
        private set

    val same get() = draft.value.body.trim() == before.trim()

    /** Null once it is saved, else what the person should know. What they wrote stays then. [late]: the time for it is over. */
    suspend fun save(id: String, group: GroupSession?, late: () -> String): String? {
        val words = draft.value
        val text = words.body.trim()
        if (saving) return null
        if (same) { Changes.end(this); return null }
        saving = true
        try {
            val fields = JSONObject().put("text", text)
            // It is saved also if the person leaves the chat meanwhile.
            withContext(NonCancellable) {
                if (group != null) group.change("edit_message", item, fields.putOpt("mentions", words.chosen("conversation_id")))
                else FriendsHost.call("edit_message", fields.put("conversation_id", id).put("item_id", item))
                // Somebody may have gone on writing meanwhile.
                if (draft.value.body.trim() == text) Changes.end(this@Changing) else before = text
            }
            return null
        } catch (cancel: CancellationException) { throw cancel }
        catch (e: Exception) { return if (isAppRef(id) && (e as? FriendsException)?.code == "stale") late() else (e as? FriendsException)?.message ?: "Couldn’t change this message. Try again." }
        finally { saving = false }
    }
}

/** What is being changed, by account and chat. It is still there after a look at another page. */
internal object Changes {
    private val open = mutableStateMapOf<String, Changing>()

    fun of(account: String, chat: String) = open["$account $chat"]

    fun begin(account: String, chat: String, item: JSONObject) {
        val key = item.string("item_id")
        if (of(account, chat)?.item != key) open["$account $chat"] = Changing(key, copyText(item),
            item.entries("actions").firstOrNull { it.string("action") == "edit_message" }?.optJSONObject("confirm"))
    }

    fun end(change: Changing) { open.entries.removeAll { it.value === change } }
}

/** What the field writes to: the message that is being changed, else the chat's draft. */
@Composable
internal fun fieldDraft(draft: MutableState<Draft>, change: Changing?): MutableState<Draft> {
    val now = rememberUpdatedState(change?.draft ?: draft)
    return remember {
        object : MutableState<Draft> {
            override var value
                get() = now.value.value
                set(new) { now.value.value = new }
            override fun component1() = value
            override fun component2(): (Draft) -> Unit = { value = it }
        }
    }
}

/** Above the field, as for an answer. A tap on it shows the message. */
@Composable
internal fun ChangingRow(change: Changing, show: (String) -> Unit) {
    val colors = MaterialTheme.colorScheme
    Row(Modifier.fillMaxWidth().padding(start = 12.dp, top = 5.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
        Icon(painterResource(R.drawable.group_edit), null, Modifier.size(26.dp), tint = colors.primary)
        Column(Modifier.weight(1f).clickable(onClickLabel = "Show this message") { show(change.item) }.padding(horizontal = 10.dp, vertical = 4.dp)) {
            Text("Edit message", color = colors.primary, fontSize = 14.sp, lineHeight = 18.sp, fontWeight = Texts.strong, maxLines = 1)
            Text(remember(change.before) { previewWords(change.before).replace('\n', ' ') }, fontSize = 14.sp, lineHeight = 18.sp,
                maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        TelegramButton(R.drawable.msg_cancel, "Cancel editing", colors.onSurfaceVariant, !change.saving) { Changes.end(change) }
    }
}
