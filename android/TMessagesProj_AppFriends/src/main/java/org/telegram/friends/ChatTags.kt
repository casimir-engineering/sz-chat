package org.telegram.friends

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import app.shenzhen.friends.plugin.FriendsException
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import org.json.JSONArray
import org.json.JSONObject

internal val LocalChatTags = staticCompositionLocalOf<ChatTags?> { null }

internal data class ChatTag(val id: String, val name: String, val chats: Set<String>)

internal class ChatTagSnapshot(val revision: Number, val tags: List<ChatTag>, aliases: Map<String, String>) {
    val names: Map<String, List<String>> = tags.flatMap { tag -> tag.chats.map { it to tag.name } }
        .groupBy({ it.first }, { it.second })
    val searchNames = names.toMutableMap().apply {
        for ((contact, conversation) in aliases) {
            val contactNames = names[contact].orEmpty()
            if (contactNames.isNotEmpty()) put(conversation, (get(conversation).orEmpty() + contactNames).distinct())
        }
    }.toMap()
}

internal class ChatTags(private val connection: Long) {
    private val turn = Mutex()
    var snapshot by mutableStateOf<ChatTagSnapshot?>(null)
        private set

    suspend fun refresh() = turn.withLock { ask("chat_tags", JSONObject()) }

    suspend fun apply(revision: Number, actions: List<JSONObject>, beforeSend: () -> Unit = {}) = turn.withLock {
        beforeSend()
        ask("chat_tags_apply", JSONObject().put("revision", revision).put("actions", JSONArray(actions)))
    }

    private suspend fun ask(kind: String, fields: JSONObject): ChatTagSnapshot {
        check(FriendsHost.agreed("chat.tags"))
        val result = FriendsHost.callOnConnection(connection, kind, fields, 5_000)
        check(FriendsHost.connectionGeneration.value == connection)
        val revision = result.opt("revision") as? Number ?: error("Missing tag revision")
        val tags = result.entries("tags").map { row ->
            val chats = row.optJSONArray("chat_ids") ?: error("Missing tagged chats")
            ChatTag(row.string("id"), row.string("name"), (0 until chats.length()).map { chats.getString(it) }.toSet())
        }
        val aliases = result.optJSONObject("contact_aliases")?.let { rows ->
            rows.keys().asSequence().mapNotNull { key ->
                rows.string(key).takeIf(String::isNotBlank)?.let { key to it }
            }.toMap()
        }.orEmpty()
        return ChatTagSnapshot(revision, tags, aliases).also { snapshot = it }
    }
}

/** Search keeps the existing view and adds tag names to its canonical chat matches. */
@Composable
internal fun searchTagNames(ready: Boolean, searching: Boolean): Map<String, List<String>> {
    val tags = LocalChatTags.current
    val supported = ready && searching && tags != null && FriendsHost.agreed("chat.tags")
    LaunchedEffect(tags, supported) {
        if (!supported || tags == null) return@LaunchedEffect
        try {
            tags.refresh()
        } catch (_: TimeoutCancellationException) {
            // Searching by chat name still works.
        } catch (cancel: CancellationException) {
            throw cancel
        } catch (_: Exception) {
            // Searching by chat name still works.
        }
    }
    return if (supported) tags?.snapshot?.searchNames.orEmpty() else emptyMap()
}

@Composable
internal fun ChatTagsRow(reference: String, ready: Boolean, contact: Boolean = false) {
    val tags = LocalChatTags.current ?: return
    if (reference.isBlank() || !ready || !FriendsHost.agreed("chat.tags")) return
    var editing by remember(tags, reference) { mutableStateOf(false) }
    LaunchedEffect(tags) {
        if (tags.snapshot != null) return@LaunchedEffect
        try {
            tags.refresh()
        } catch (_: TimeoutCancellationException) {
            // Open the editor to try again.
        } catch (cancel: CancellationException) {
            throw cancel
        } catch (_: Exception) {
            // Open the editor to try again.
        }
    }
    val title = if (contact) "Contact tags" else "Tags"
    val names = tags.snapshot?.names?.get(reference).orEmpty()
    ContactSection {
        ContactRow(title, subtitle = names.take(3).joinToString(", "),
            trailing = if (names.isEmpty()) "Add tags" else null,
            clickLabel = if (contact) "Edit contact tags" else "Edit tags") { editing = true }
    }
    if (editing) EditChatTags(tags, reference, title) { editing = false }
}

private fun tagActions(current: ChatTagSnapshot, reference: String, names: List<String>): List<JSONObject> {
    val desired = names.toSet()
    val existing = current.tags.associateBy(ChatTag::name)
    return buildList {
        for (name in names) {
            val tag = existing[name]
            if (tag == null) add(JSONObject().put("op", "create").put("name", name)
                .put("chat_ids", JSONArray(listOf(reference))))
            else if (reference !in tag.chats) add(JSONObject().put("op", "add").put("tag_id", tag.id)
                .put("chat_ids", JSONArray(listOf(reference))))
        }
        for ((key, tag) in existing) {
            if (reference in tag.chats && key !in desired) add(JSONObject().put("op", "remove").put("tag_id", tag.id)
                .put("chat_ids", JSONArray(listOf(reference))))
        }
    }
}

@Composable
private fun EditChatTags(tags: ChatTags, reference: String, title: String, close: () -> Unit) {
    val scope = rememberCoroutineScope()
    var current by remember { mutableStateOf<ChatTagSnapshot?>(null) }
    var value by remember { mutableStateOf("") }
    var error by remember { mutableStateOf<String?>(null) }
    var stale by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    var reload by remember { mutableIntStateOf(0) }
    LaunchedEffect(reload) {
        busy = true
        error = null
        try {
            current = tags.refresh().also { value = it.names[reference].orEmpty().joinToString("\n") }
        } catch (_: TimeoutCancellationException) {
            error = "Couldn’t load tags. Try again."
        } catch (cancel: CancellationException) {
            throw cancel
        } catch (_: Exception) {
            error = "Couldn’t load tags. Try again."
        } finally {
            busy = false
        }
    }
    val names = value.lineSequence().map(String::trim).filter(String::isNotEmpty).distinct().toList()
    val shown = current
    val actions = shown?.let { tagActions(it, reference, names) }.orEmpty()
    val invalidName = names.any { it.codePointCount(0, it.length) > 80 || it.any(Char::isISOControl) }
    val excess = actions.size > 64
    AlertDialog(
        onDismissRequest = { if (!busy) close() },
        title = { Text(title) },
        text = {
            Column {
                if (current != null) {
                    OutlinedTextField(value, { if (it.length <= 24_000) value = it }, Modifier.fillMaxWidth(),
                        label = { Text("One tag per line") }, minLines = 2, maxLines = 5,
                        enabled = !busy, isError = invalidName || excess)
                    if (invalidName) Text("Use up to 80 characters per tag.", color = MaterialTheme.colorScheme.error)
                    else if (excess) Text("Save up to 64 changes at a time.", color = MaterialTheme.colorScheme.error)
                    if (stale) {
                        val latest = current?.names?.get(reference).orEmpty()
                        Text(if (latest.isEmpty()) "Current tags: none" else "Current tags: ${latest.joinToString(", ")}")
                    }
                } else if (busy) Text("Loading tags…")
                error?.let { Text(it, color = MaterialTheme.colorScheme.error) }
            }
        },
        dismissButton = { TextButton(close, enabled = !busy) { Text("Cancel") } },
        confirmButton = {
            if (current == null) {
                TextButton(onClick = { reload++ }, enabled = !busy && error != null) { Text("Try again") }
            } else TextButton(enabled = !busy && !invalidName && !excess && actions.isNotEmpty(), onClick = {
                if (busy) return@TextButton
                val revision = shown?.revision ?: return@TextButton
                busy = true
                error = null
                scope.launch {
                    try {
                        tags.apply(revision, actions)
                        close()
                    } catch (failure: FriendsException) {
                        if (failure.code == "stale") {
                            try {
                                current = tags.refresh()
                                stale = true
                                error = "Tags changed. Review the current tags before saving again."
                            } catch (_: TimeoutCancellationException) {
                                error = "Couldn’t refresh tags. Try again."
                            } catch (cancel: CancellationException) {
                                throw cancel
                            } catch (_: Exception) {
                                error = "Couldn’t refresh tags. Try again."
                            }
                        } else error = if (failure.code == "name_taken") "A tag with that name already exists."
                            else "Couldn’t save tags. Try again."
                    } catch (_: TimeoutCancellationException) {
                        error = "Couldn’t save tags. Try again."
                    } catch (cancel: CancellationException) {
                        throw cancel
                    } catch (_: Exception) {
                        error = "Couldn’t save tags. Try again."
                    } finally {
                        busy = false
                    }
                }
            }) { Text("Save") }
        },
    )
}
