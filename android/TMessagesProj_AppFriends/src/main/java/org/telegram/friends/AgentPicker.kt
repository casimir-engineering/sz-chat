package org.telegram.friends

import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.*
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.launch
import org.json.JSONObject

@Composable
internal fun AgentPicker(session: AssistantSession, close: () -> Unit) {
    val scope = rememberCoroutineScope()
    var editing by remember { mutableStateOf(false) }
    var original by remember { mutableStateOf<Agent?>(null) }
    var deleting by remember { mutableStateOf<Agent?>(null) }
    val dialogTitle = if (editing) if (original == null) "New agent" else "Edit agent" else "Agents"
    var name by remember(editing) { mutableStateOf(original?.name.orEmpty()) }
    var model by remember(editing) { mutableStateOf(original?.model ?: DEFAULT_MODEL) }
    var choosing by remember { mutableStateOf(false) }
    var query by remember { mutableStateOf("") }
    val valid = validGroupTitle(name) && name.trim().let { it.codePointCount(0, it.length) <= 48 } &&
        validModel(model) && session.agents.none { it.id != original?.id && it.name.equals(name.trim(), true) }
    AlertDialog(onDismissRequest = { if (!session.saving) close() }, title = { Text(dialogTitle) },
        text = { Column {
            Text("Switching agents or changing access clears this chat and its key.",
                color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 14.sp)
            session.failure?.let { Text(it, color = MaterialTheme.colorScheme.error) }
            if (editing) {
                OutlinedTextField(name, { name = it.take(96) }, label = { Text("Agent name") },
                    modifier = Modifier.fillMaxWidth(), singleLine = true)
                OutlinedTextField(model, { model = it.take(128) }, label = { Text("Model") },
                    modifier = Modifier.fillMaxWidth(), singleLine = true, isError = !validModel(model))
                TextButton({ choosing = true }) { Text("Choose a model") }
                if (original == null) Text("Starts with no access.", Modifier.padding(top = 8.dp), fontSize = 14.sp)
            } else LazyColumn {
                item { ListSearch(query, session.agents.size, Modifier.padding(top = 8.dp)) { query = it } }
                val shown = session.agents.filter { found(query, it.name, it.model) }
                if (shown.isEmpty() && session.agents.isNotEmpty()) item { NothingFound() }
                items(shown, key = { it.id }) { agent ->
                    Row(Modifier.fillMaxWidth().clickable(enabled = !session.saving) { session.choose(agent); close() }
                        .padding(vertical = 10.dp), verticalAlignment = Alignment.CenterVertically) {
                        Column(Modifier.weight(1f)) {
                            Text(agent.name, fontWeight = FontWeight.SemiBold,
                                color = if (session.active == agent) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurface,
                                maxLines = 1, overflow = TextOverflow.Ellipsis)
                            Text(agent.grant.summary(), color = MaterialTheme.colorScheme.onSurfaceVariant,
                                fontSize = 13.sp, lineHeight = 17.sp)
                        }
                        TelegramButton(R.drawable.msg_edit, "Edit ${agent.name}", enabled = !session.saving) {
                            original = agent
                            editing = true
                        }
                        TelegramButton(R.drawable.msg_delete, "Delete ${agent.name}", enabled = !session.saving) { deleting = agent }
                    }
                }
            }
        } }, confirmButton = {
            if (editing) TextButton(enabled = valid && !session.saving, onClick = {
                scope.launch { if (session.save(original, name, model, original?.grant ?: Access())) close() }
            }) { Text("Save") }
            else TextButton({ original = null; editing = true }, enabled = !session.saving) { Text("New agent") }
        }, dismissButton = {
            TextButton({ if (editing) editing = false else close() }, enabled = !session.saving) { Text("Cancel") }
        })
    if (choosing) ModelPicker(model, { choosing = false }) { model = it; choosing = false }
    deleting?.let { agent ->
        AlertDialog(onDismissRequest = { deleting = null }, title = { Text("Delete ${agent.name}?") },
            text = { Text("Revoke all access and remove this agent. Previous changes remain available to Undo.") },
            confirmButton = { TextButton(enabled = !session.saving, onClick = {
                deleting = null
                scope.launch { if (session.delete(agent)) close() }
            }) { Text("Delete", color = MaterialTheme.colorScheme.error) } },
            dismissButton = { TextButton({ deleting = null }) { Text("Cancel") } })
    }
}

@Composable
private fun Choice(label: String, chosen: Boolean, change: (Boolean) -> Unit) {
    Row(Modifier.fillMaxWidth().toggleable(chosen, role = Role.Checkbox, onValueChange = change)
        .padding(horizontal = 16.dp).heightIn(min = 44.dp), verticalAlignment = Alignment.CenterVertically) {
        Text(label, Modifier.weight(1f), fontSize = 15.sp)
        Checkbox(chosen, null)
    }
}

@Composable
internal fun ContextPicker(session: AssistantSession, agent: Agent, base: Folders,
                           directory: Map<String, JSONObject>, back: () -> Unit) {
    val scope = rememberCoroutineScope()
    var once by remember { mutableStateOf(session.once.copy(chats = (session.once.chats + session.initial).intersect(directory.keys))) }
    var saved by remember { mutableStateOf(agent.grant) }
    var permanent by remember { mutableStateOf(agent.grant.granted && !once.granted && !session.history) }
    val access = if (permanent) saved else once
    var history by remember { mutableStateOf(session.history) }
    var confirm by remember { mutableStateOf<Access?>(null) }
    var query by remember { mutableStateOf("") }
    var tab by remember { mutableIntStateOf(if (access.all) 2 else 0) }
    fun change(next: Access) { if (permanent) saved = next else once = next }
    val count = remember(access, directory, base) { access.scope(base, directory.keys).size }
    val colors = MaterialTheme.colorScheme
    val tooMany = !access.all && (access.chats.size > 2000 || access.folders.size > 512)
    Column(Modifier.fillMaxSize()) {
        Header("Agent access", "${agent.name} · $count chats", back) {
            if (agent.grant.granted) TextButton({ confirm = Access() }, enabled = !session.saving) { Text("Revoke") }
            TelegramButton(R.drawable.input_done, "Confirm context", enabled = !session.saving && !tooMany) {
                val next = when {
                    access.all -> access.copy(chats = emptySet(), folders = emptySet())
                    access.coversChats -> access
                    else -> access.copy(titles = false, excerpts = false)
                }
                if (permanent && next != agent.grant) confirm = next
                else {
                    if (!permanent) {
                        session.once = next
                        session.history = history
                        session.proposal = null
                    }
                    back()
                }
            }
        }
        Row(Modifier.padding(horizontal = 14.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            FilterChip(!permanent, { permanent = false }, { Text("Next prompt only") })
            FilterChip(permanent, {
                if (!saved.granted && once.granted) saved = once
                permanent = true
            }, { Text("Until revoked") })
        }
        Column(Modifier.heightIn(max = 184.dp).verticalScroll(rememberScrollState())) {
            Choice("Chat titles", access.titles) { change(access.copy(titles = it)) }
            Choice("Latest message previews", access.excerpts) { change(access.copy(excerpts = it)) }
            Choice("All folder names and selected memberships", access.shareFolders) { change(access.copy(shareFolders = it)) }
            if (!permanent && session.turns.isNotEmpty()) Choice("Last 12 assistant messages", history) { history = it }
        }
        if (tooMany || count > 2000) Text("Choose up to 2,000 chats and 512 folders per request.",
            Modifier.padding(horizontal = 16.dp), color = colors.error, fontSize = 13.sp)
        if (access.coversChats && !access.titles && !access.excerpts)
            Text("Only temporary references will be sent for these chats.", Modifier.padding(horizontal = 16.dp),
                color = colors.onSurfaceVariant, fontSize = 13.sp)
        session.failure?.let { Text(it, Modifier.padding(horizontal = 16.dp), color = colors.error) }
        PrimaryTabRow(tab) {
            listOf("Chats", "Folders", "All chats").forEachIndexed { index, label ->
                Tab(tab == index, { tab = index }, text = { Text(label) })
            }
        }
        when {
            tab == 2 || access.all -> {
                Choice("Include all chats", access.all) { change(access.copy(all = it)) }
                Text("Includes archived and new conversations. Requests, blocked chats and invitations are excluded.",
                    Modifier.padding(horizontal = 16.dp), color = colors.onSurfaceVariant, fontSize = 14.sp)
            }
            tab == 0 -> ChatPicker(directory, access.chats, Modifier.weight(1f)) { change(access.copy(chats = it)) }
            else -> LazyColumn {
                item {
                    Text(if (base.items.isEmpty()) "No folders yet." else "Access follows each folder as its chats change.",
                        Modifier.padding(16.dp), color = colors.onSurfaceVariant, fontSize = 14.sp)
                }
                item { ListSearch(query, base.items.size, Modifier.padding(horizontal = 16.dp)) { query = it } }
                val shown = base.items.filter { found(query, it.name) }
                if (shown.isEmpty() && base.items.isNotEmpty()) item { NothingFound(Modifier.padding(horizontal = 16.dp)) }
                items(shown, key = { it.id }) { folder ->
                    Choice(folder.name, folder.id in access.folders) { change(access.copy(folders = access.folders.toggleChat(folder.id))) }
                }
            }
        }
    }
    confirm?.let { grant ->
        AlertDialog(onDismissRequest = { confirm = null }, title = { Text(if (grant.granted) "Allow until revoked?" else "Revoke access?") },
            text = { Text("${agent.name} · ${grant.summary()}\n\nThis clears the current chat, key and pending plan.") },
            dismissButton = { TextButton({ confirm = null }) { Text("Cancel") } },
            confirmButton = { TextButton(enabled = !session.saving, onClick = {
                confirm = null
                scope.launch { if (session.save(agent, agent.name, agent.model, grant)) back() }
            }) { Text(if (grant.granted) "Allow" else "Revoke") } })
    }
}
