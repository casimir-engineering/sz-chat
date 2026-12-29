package org.telegram.friends

import android.content.Context
import android.text.format.Formatter
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch
import org.json.JSONArray
import org.json.JSONObject

private enum class Kept(val key: String, val label: String) {
    MEDIA("media", "Photos and videos"), VOICE("voice", "Voice messages"), FILES("files", "Files");

    fun bytes(chat: JSONObject) = chat.optLong("${key}_bytes")
}

private fun bytesOf(chat: JSONObject) = Kept.entries.sumOf { it.bytes(chat) }
private fun size(context: Context, bytes: Long) = Formatter.formatShortFileSize(context, bytes)

/** What the chats take on this phone, asked for when the page opens and after something was deleted. */
internal class StorageUse(private val scope: CoroutineScope) {
    var data by mutableStateOf<JSONObject?>(null)
        private set
    /** The chat whose files are about to be deleted. An empty one stands for all of them. */
    var asking by mutableStateOf<JSONObject?>(null)
    var busy by mutableStateOf(false)
        private set
    var result by mutableStateOf<String?>(null)
        private set
    var all by mutableStateOf(false)
    /** Those with something that can be deleted. */
    val chats get() = data?.entries("chats").orEmpty().filter { bytesOf(it) > 0 }
    val files get() = data?.entries("chats").orEmpty().sumOf { bytesOf(it) + it.optLong("kept_bytes") }

    suspend fun load() {
        try { data = FriendsHost.call("storage", JSONObject()) }
        catch (cancel: CancellationException) { throw cancel }
        catch (_: Exception) { }
    }

    fun delete(context: Context, chat: String, kinds: List<String>) {
        if (busy) return
        busy = true
        result = null
        scope.launch {
            try {
                val fields = JSONObject().put("kinds", JSONArray(kinds))
                if (chat.isNotEmpty()) fields.put("conversation_id", chat)
                val answer = FriendsHost.call("clear_storage", fields, timeoutMs = 60_000)
                val kept = answer.optInt("kept")
                result = "${size(context, answer.optLong("freed_bytes"))} deleted." + when (kept) {
                    0 -> ""
                    1 -> " One file stayed, because it is still being sent or is nowhere else."
                    else -> " $kept files stayed, because they are still being sent or are nowhere else."
                }
            } catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { result = "The files couldn’t be deleted. Please try again." }
            finally { busy = false }
            load()
        }
    }
}

@Composable
internal fun rememberStorageUse(): StorageUse? {
    if ("storage.chats" !in FriendsHost.helperCapabilities()) return null
    val scope = rememberCoroutineScope()
    val use = remember { StorageUse(scope) }
    LaunchedEffect(use) { use.load() }
    use.asking?.let { chat -> DeleteFiles(use, chat) }
    return use
}

/** One piece of a card whose rows are the entries of a list. */
@Composable
internal fun CardPart(first: Boolean = false, last: Boolean = false, content: @Composable ColumnScope.() -> Unit) {
    val top = if (first) Sizes.cardCorner else 0.dp
    val bottom = if (last) Sizes.cardCorner else 0.dp
    Surface(Modifier.fillMaxWidth().padding(start = Sizes.cardSide, end = Sizes.cardSide, top = if (first) Sizes.cardGap else 0.dp),
        shape = RoundedCornerShape(top, top, bottom, bottom), color = Tones.card.now, contentColor = Tones.text.now) { Column(content = content) }
}

/** How many parts of the list [storageUse] makes. */
internal val StorageUse?.parts get() = when {
    this?.data == null -> 0
    chats.isEmpty() -> 1
    else -> 2 + (if (all || chats.size <= 5) chats.size else 6)
}

internal fun LazyListScope.storageUse(use: StorageUse?) {
    val data = use?.data ?: return
    val chats = use.chats
    item {
        val context = LocalContext.current
        CardPart(first = true, last = true) {
            SettingsHeading("On this phone")
            for ((name, bytes) in listOf("Photos and files" to use.files, "Messages" to data.optLong("messages_bytes"), "Other" to data.optLong("other_bytes")))
                Row(Modifier.fillMaxWidth().heightIn(min = 40.dp).padding(horizontal = Sizes.rowSide), verticalAlignment = Alignment.CenterVertically) {
                    Text(name, Modifier.weight(1f), style = Texts.row)
                    Text(size(context, bytes), style = Texts.row, color = Tones.textGray.now)
                }
            if (use.busy) LinearProgressIndicator(Modifier.fillMaxWidth().padding(horizontal = Sizes.rowSide, vertical = 8.dp))
            use.result?.let { Text(it, Modifier.padding(horizontal = Sizes.rowSide, vertical = 8.dp), style = Texts.note, color = Tones.textGray.now) }
            if (chats.size > 1) SettingsRow("Delete photos and files…", danger = true, enabled = !use.busy) { use.asking = JSONObject() }
        }
    }
    if (chats.isEmpty()) return
    val shown = if (use.all) chats else chats.take(5)
    val more = shown.size < chats.size
    item { CardPart(first = true) { SettingsHeading("Photos and files by chat") } }
    itemsIndexed(shown, key = { _, chat -> "use:" + chat.string("conversation_id") }) { index, chat ->
        val context = LocalContext.current
        val title = chat.string("title")
        CardPart(last = !more && index == shown.lastIndex) {
            Row(Modifier.fillMaxWidth().clickable(enabled = !use.busy, onClickLabel = "Delete photos and files") { use.asking = chat }
                .heightIn(min = Sizes.personRow).padding(horizontal = Sizes.rowSide, vertical = 6.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
                val picture = chat.optJSONObject("avatar")
                if (chat.string("conversation_id").startsWith("group:") && picture?.string("kind") != "image") GroupAvatar(Sizes.personPicture)
                else FriendsAvatar(picture ?: remember(title) { initialsAvatar(title) }, Sizes.personPicture)
                Column(Modifier.weight(1f), Arrangement.spacedBy(2.dp)) {
                    Text(title, style = Texts.personName, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Text(Kept.entries.filter { it.bytes(chat) > 0 }.joinToString(" · ") { it.label }, style = Texts.rowDetail,
                        color = Tones.textGray.now, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
                Text(size(context, bytesOf(chat)), style = Texts.row, color = Tones.textGray.now)
            }
        }
    }
    if (more) item { CardPart(last = true) { SettingsRow("Show all ${chats.size} chats") { use.all = true } } }
}

@Composable
private fun DeleteFiles(use: StorageUse, chat: JSONObject) {
    val context = LocalContext.current
    val id = chat.string("conversation_id")
    val name = chat.string("title")
    val from = if (id.isEmpty()) use.chats else listOf(chat)
    val sizes = Kept.entries.associateWith { kind -> from.sumOf(kind::bytes) }.filterValues { it > 0 }
    var chosen by remember(id) { mutableStateOf(sizes.keys) }
    val bytes = chosen.sumOf { sizes[it] ?: 0 }
    AlertDialog({ use.asking = null },
        title = { Text(if (id.isEmpty()) "Delete the photos and files of all chats?" else "Delete the photos and files of $name?") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                for ((kind, taken) in sizes) Row(Modifier.fillMaxWidth().toggleable(kind in chosen, role = Role.Checkbox) { on ->
                    chosen = if (on) chosen + kind else chosen - kind
                }.heightIn(min = 44.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
                    Checkbox(kind in chosen, null)
                    Text(kind.label, Modifier.weight(1f), fontSize = 16.sp)
                    Text(size(context, taken), fontSize = 15.sp)
                }
                Text(when {
                    id.isEmpty() -> "They are deleted from this phone. Messages stay. Some may be gone for good: you can only get one again while the person who sent it still has it."
                    id.startsWith("group:") -> "They are deleted from this phone. Messages stay. Some may be gone for good: you can only get one again while the person who sent it, or the one who created the group, still has it."
                    isLinkedRef(id) -> "They are deleted from this phone. Messages stay. You can download them again as long as the other app still has them."
                    else -> "They are deleted from this phone. Messages stay. Some may be gone for good: you can only get one again while $name still has it."
                }, Modifier.padding(top = 8.dp), fontSize = 15.sp)
            }
        },
        confirmButton = {
            TextButton({ use.asking = null; use.delete(context.applicationContext, id, chosen.map { it.key }) }, enabled = chosen.isNotEmpty()) {
                Text(if (chosen.isEmpty()) "Delete" else "Delete ${size(context, bytes)}", color = if (chosen.isEmpty()) LocalContentColor.current else MaterialTheme.colorScheme.error)
            }
        },
        dismissButton = { TextButton({ use.asking = null }) { Text("Cancel") } })
}
