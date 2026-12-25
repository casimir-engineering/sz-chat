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
    val context = androidx.compose.ui.platform.LocalContext.current.applicationContext
    val dialogTitle = if (editing) if (original == null) "New agent" else "Edit agent" else "Agents"
    var name by remember(editing) { mutableStateOf(original?.name.orEmpty()) }
    var model by remember(editing) { mutableStateOf(original?.model ?: DEFAULT_MODEL) }
    var choosing by remember { mutableStateOf(false) }
    var query by remember { mutableStateOf("") }
    val valid = validGroupTitle(name) && name.trim().let { it.codePointCount(0, it.length) <= 48 } &&
        validModel(model) && session.agents.none { it.id != original?.id && it.name.equals(name.trim(), true) }
    AlertDialog(onDismissRequest = { if (!session.saving) close() }, title = { Text(dialogTitle) },
        text = { Column {
            if (!editing && session.agents.size > 1) Text("Each agent has its own conversation.",
                color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 14.sp)
            session.failure?.let { Text(it, color = MaterialTheme.colorScheme.error) }
            if (editing) {
                OutlinedTextField(name, { name = it.take(96) }, label = { Text("Agent name") },
                    modifier = Modifier.fillMaxWidth(), singleLine = true)
                OutlinedTextField(model, { model = it.take(128) }, label = { Text("Model") },
                    modifier = Modifier.fillMaxWidth(), singleLine = true, isError = !validModel(model))
                TextButton({ choosing = true }) { Text("Choose a model") }
                if (original == null) Text("It can’t read your chats until you allow it.", Modifier.padding(top = 8.dp), fontSize = 14.sp)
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
                            Text(reading(context, session.account, agent), color = MaterialTheme.colorScheme.onSurfaceVariant,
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
            text = { Text("This deletes the agent and your conversation with it. What it changed stays changed.") },
            confirmButton = { TextButton(enabled = !session.saving, onClick = {
                deleting = null
                scope.launch { if (session.delete(agent)) close() }
            }) { Text("Delete", color = MaterialTheme.colorScheme.error) } },
            dismissButton = { TextButton({ deleting = null }) { Text("Cancel") } })
    }
}

@Composable
private fun Choice(label: String, chosen: Boolean, note: String = "", one: Boolean = false, change: (Boolean) -> Unit) {
    Row(Modifier.fillMaxWidth().toggleable(chosen, role = if (one) Role.RadioButton else Role.Checkbox, onValueChange = change)
        .padding(horizontal = 16.dp).heightIn(min = 44.dp), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f).padding(vertical = 5.dp)) {
            Text(label, fontSize = 15.sp)
            if (note.isNotEmpty()) Text(note, color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 13.sp)
        }
        if (one) RadioButton(chosen, null) else Checkbox(chosen, null)
    }
}

@Composable
internal fun ContextPicker(session: AssistantSession, agent: Agent, base: Folders,
                           directory: Map<String, JSONObject>, permanent: Boolean, back: () -> Unit) {
    val scope = rememberCoroutineScope()
    val context = androidx.compose.ui.platform.LocalContext.current.applicationContext
    var once by remember { mutableStateOf(session.once.copy(chats = (session.once.chats + session.initial).intersect(directory.keys))) }
    val rights = remember { Allowed(context, session.account, agent.id) }
    var saved by remember { mutableStateOf(rights.whole(agent.grant).copy(titles = true, excerpts = true, shareFolders = false)) }
    val access = if (permanent) saved else once
    var query by remember { mutableStateOf("") }
    var tab by remember { mutableIntStateOf(if (access.chats.isEmpty() && access.folders.isNotEmpty()) 1 else 0) }
    var picking by remember { mutableStateOf(!access.all && access.coversChats) }
    // Names and messages go together. Only the chats are chosen.
    fun change(next: Access) { next.copy(titles = true, excerpts = true, shareFolders = false).let { if (permanent) saved = it else once = it } }
    val count = remember(access, directory, base) { access.scope(base, directory.keys).size }
    val colors = MaterialTheme.colorScheme
    val tooMany = !access.all && (access.chats.size > 2000 || access.folders.size > 512)
    Column(Modifier.fillMaxSize()) {
        fun allow(next: Access, all: Boolean = false) { scope.launch { 
            // Only a tap on All chats, or one more folder, says something about the chats of linked apps. The check mark alone doesn't.
            val wider = all || (next.folders - agent.grant.folders).isNotEmpty()
            if (session.allow(agent, rights, next, wider)) back()
         } }
        Header(if (permanent) "Can read" else "Attach chats",
            if (permanent) "${agent.name} · Until you change it" else "For your next message · " + if (count == 1) "1 chat" else "$count chats", back) {
            TelegramButton(R.drawable.input_done, if (permanent) "Allow" else "Attach", enabled = !session.saving && !tooMany) {
                val next = when {
                    access.all -> access.copy(chats = emptySet(), folders = emptySet())
                    access.coversChats -> access
                    else -> Access()
                }
                if (permanent) allow(next)
                else {
                    session.once = next
                    back()
                }
            }
        }
        if (permanent) {
            // One tap for the two that need nothing more.
            val partly = access.all && rights.linked != LinkedReach.YES && directory.keys.any(::isAppRef)
            Choice("All chats", access.all, if (partly) "Without your linked apps now. Tap to include them" else "Names and messages, also in linked apps and in chats you start later", true) { allow(Access(all = true, titles = true, excerpts = true), all = true) }
            Choice("Chosen chats", !access.all && picking, if (access.all || !picking) "" else if (count == 0) "Choose them below, then tap the check mark" else if (count == 1) "1 chat" else "$count chats", true) {
                picking = true
                if (access.all) change(access.copy(all = false))
            }
            Choice("None of your chats", !access.all && !picking, "It can still do everything else", true) { allow(Access()) }
            Text("What it reads goes to OpenRouter and the company that runs the model.", Modifier.padding(horizontal = 16.dp, vertical = 6.dp),
                color = colors.onSurfaceVariant, fontSize = 13.sp, lineHeight = 17.sp)
            HorizontalDivider(Modifier.padding(top = 6.dp), thickness = .5.dp)
        }
        if (tooMany || count > 2000) Text("Choose up to 2,000 chats and 512 folders per request.",
            Modifier.padding(horizontal = 16.dp), color = colors.error, fontSize = 13.sp)
        session.failure?.let { Text(it, Modifier.padding(horizontal = 16.dp), color = colors.error) }
        if (!permanent) Choice("All chats", access.all) { change(access.copy(all = it)) }
        val listed = !access.all && (!permanent || picking)
        if (listed) PrimaryTabRow(tab) {
            listOf("Chats", "Folders").forEachIndexed { index, label ->
                Tab(tab == index, { tab = index }, text = { Text(label) })
            }
        }
        when {
            !listed -> Unit
            tab == 0 -> ChatPicker(directory, access.chats, Modifier.weight(1f)) { change(access.copy(chats = it)) }
            else -> LazyColumn {
                item {
                    Text(if (base.items.isEmpty()) "No folders yet." else "Access follows each folder as its chats change" + (if (permanent && directory.keys.any(::isAppRef)) ", also with chats of your linked apps." else "."),
                        Modifier.padding(16.dp), color = colors.onSurfaceVariant, fontSize = 14.sp)
                }
                item { ListSearch(query, base.items.size, Modifier.padding(horizontal = 16.dp)) { query = it } }
                val shown = base.items.filter { found(query, it.name) }
                if (shown.isEmpty() && base.items.isNotEmpty()) item { NothingFound(Modifier.padding(horizontal = 16.dp)) }
                items(shown, key = { it.id }) { folder ->
                    Choice(folder.name, folder.id in access.folders, base.path(folder)) { change(access.copy(folders = access.folders.toggleChat(folder.id))) }
                }
            }
        }
    }
}
