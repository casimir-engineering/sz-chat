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
internal fun AgentPicker(session: AssistantSession, edit: Agent? = null, close: () -> Unit) {
    val scope = rememberCoroutineScope()
    var editing by remember { mutableStateOf(edit != null) }
    var original by remember { mutableStateOf(edit) }
    var deleting by remember { mutableStateOf<Agent?>(null) }
    val context = androidx.compose.ui.platform.LocalContext.current.applicationContext
    val dialogTitle = if (editing) if (original == null) "New agent" else "Edit agent" else "Agents"
    var name by remember(editing) { mutableStateOf(original?.name.orEmpty()) }
    var model by remember(editing) { mutableStateOf(original?.model ?: DEFAULT_MODEL) }
    var off by remember(editing) { mutableStateOf(original?.let { Allowed(context, session.account, it.id).off }.orEmpty()) }
    var choosing by remember { mutableStateOf(false) }
    var query by remember { mutableStateOf("") }
    val valid = validGroupTitle(name) && name.trim().let { it.codePointCount(0, it.length) <= 48 } &&
        validModel(model) && session.agents.none { it.id != original?.id && it.name.equals(name.trim(), true) }
    AlertDialog(onDismissRequest = { if (!session.saving) close() }, title = { Text(dialogTitle) },
        text = { Column(if (editing) Modifier.verticalScroll(rememberScrollState()) else Modifier) {
            if (!editing && session.agents.size > 1) Text("Each agent has its own conversation.",
                color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 14.sp)
            session.failure?.let { Text(it, color = MaterialTheme.colorScheme.error) }
            if (editing) {
                OutlinedTextField(name, { name = it.take(96) }, label = { Text("Agent name") },
                    modifier = Modifier.fillMaxWidth(), singleLine = true)
                OutlinedTextField(model, { model = it.take(128) }, label = { Text("Model") },
                    modifier = Modifier.fillMaxWidth(), singleLine = true, isError = !validModel(model))
                TextButton({ choosing = true }) { Text("Choose a model") }
                AbilitySwitches(off, original?.let { Allowed(context, session.account, it.id).reading(it) }, !session.saving) { off = it }
            } else LazyColumn {
                item { ListSearch(query, session.agents.size, Modifier.padding(top = 8.dp)) { query = it } }
                val shown = session.agents.filter { found(query, it.name, it.model) }
                if (shown.isEmpty() && session.agents.isNotEmpty()) item { NothingFound() }
                items(shown, key = { it.id }) { agent ->
                    Row(Modifier.fillMaxWidth().clickable(enabled = !session.saving) { session.use(agent); session.choose(agent); close() }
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
                scope.launch { if (session.save(original, name, model, original?.grant ?: Access(), off)) close() }
            }) { Text("Save") }
            else TextButton({ original = null; editing = true }, enabled = !session.saving) { Text("New agent") }
        }, dismissButton = {
            TextButton({ if (editing && edit == null) editing = false else close() }, enabled = !session.saving) { Text("Cancel") }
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
private fun Choice(label: String, chosen: Boolean, note: String = "", one: Boolean = false, enabled: Boolean = true, change: (Boolean) -> Unit) {
    Row(Modifier.fillMaxWidth().toggleable(chosen, enabled, if (one) Role.RadioButton else Role.Checkbox, onValueChange = change)
        .padding(horizontal = 16.dp).heightIn(min = 44.dp), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f).padding(vertical = 5.dp)) {
            Text(label, fontSize = 15.sp)
            if (note.isNotEmpty()) Text(note, color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 13.sp)
        }
        if (one) RadioButton(chosen, null, enabled = enabled) else Checkbox(chosen, null, enabled = enabled)
    }
}

/**
 * Which chats [agent] can read, and for how long. [permanent]: what the person came for. They can change it here, and keep
 * what they ticked.
 */
@Composable
internal fun ContextPicker(session: AssistantSession, agent: Agent, base: Folders,
                           directory: Map<String, JSONObject>, permanent: Boolean, back: () -> Unit) {
    val scope = rememberCoroutineScope()
    val context = androidx.compose.ui.platform.LocalContext.current.applicationContext
    val colors = MaterialTheme.colorScheme
    val rights = remember { Allowed(context, session.account, agent.id) }
    // What it can read until that is turned off. Before version 55 less was given, so that has to be confirmed first.
    val always = rights.whole(agent.grant).let { if (rights.reads && it.granted) it else Access() }
    val next = remember { session.once.copy(chats = (session.once.chats + session.initial).intersect(directory.keys)) }
    var lasting by remember { mutableStateOf(permanent) }
    var ticked by remember { mutableStateOf(if (permanent) rights.whole(agent.grant) else next) }
    var reach by remember { mutableStateOf(if (ticked.all) Reach.ALL else if (ticked.coversChats || !permanent) Reach.CHOSEN else Reach.NONE) }
    var joined by remember { mutableStateOf(false) }
    var chose by remember { mutableStateOf(false) }
    var query by remember { mutableStateOf("") }
    var tab by remember { mutableIntStateOf(if (ticked.chats.isEmpty() && ticked.folders.isNotEmpty()) 1 else 0) }
    fun length(until: Boolean) {
        if (until == lasting) return
        lasting = until
        val whole = rights.whole(agent.grant)
        // The first time, what already counts for the other length comes along.
        if (!joined) (if (until) whole else next).let {
            ticked = ticked.copy(chats = ticked.chats + it.chats, folders = ticked.folders + it.folders)
        }
        joined = true
        if (chose) return
        // All chats until it is turned off doesn't become all chats for the next message: that would open more than was chosen.
        ticked = ticked.copy(all = next.all || until && whole.all)
        reach = when {
            ticked.all -> Reach.ALL
            ticked.coversChats -> Reach.CHOSEN
            reach == Reach.ALL -> Reach.NONE
            else -> reach
        }
    }
    // For the next message only, what it can read anyway is shown as such and stays as it is.
    val already = if (lasting) Access() else always
    // All chats, but not those of linked apps: the person said so, or wasn't asked yet.
    val partly = always.all && rights.linked != LinkedReach.YES && directory.keys.any(::isAppRef)
    val full = already.all && !partly
    val open = remember(already, directory, base) { already.scope(base, directory).filterTo(mutableSetOf()) {
        !isAppRef(it) || rights.linked == LinkedReach.YES || it in rights.linkedChats
    } }
    val count = remember(ticked, open, directory, base) { (ticked.copy(all = false).scope(base, directory) - open).size }
    val tooMany = reach == Reach.CHOSEN && (ticked.chats.size > 2000 || ticked.folders.size > 512 || count > 2000)
    val picked = Access(chats = ticked.chats - open, folders = ticked.folders - already.folders, titles = true, excerpts = true)
    /** [tapped]: on the line itself, not the check mark. */
    fun save(reach: Reach, tapped: Boolean = false) {
        val given = when {
            // Chats of linked apps that were chosen one by one stay, as long as all chats doesn't mean those.
            reach == Reach.ALL -> Access(all = true, chats = if (lasting && !tapped) rights.linkedChats else emptySet(), titles = true, excerpts = true)
            reach == Reach.CHOSEN && picked.coversChats -> picked
            else -> Access()
        }
        if (!lasting) {
            session.once = given
            back()
        } else scope.launch {
            // Only a tap on All chats, or one more folder, says something about the chats of linked apps. The check mark alone doesn't.
            val wider = given.all && (tapped || !agent.grant.all) || (given.folders - agent.grant.folders).isNotEmpty()
            if (session.allow(agent, rights, given, wider)) {
                session.once = when {
                    // It was shown here together with the rest, so this choice replaces it.
                    joined -> Access()
                    given.all && rights.linked != LinkedReach.YES -> session.once
                    else -> session.once.beyond(given)
                }
                back()
            }
        }
    }
    Column(Modifier.fillMaxSize()) {
        Header("What it can read", agent.name, back) {
            TelegramButton(R.drawable.input_done, "Save", enabled = !session.saving && !tooMany) { if (full) back() else save(reach) }
        }
        Text("How long", Modifier.padding(start = 16.dp, end = 16.dp, top = 12.dp), color = colors.primary, fontSize = 14.sp, fontWeight = FontWeight.SemiBold)
        HowLong("Next message only", lasting, Modifier.padding(horizontal = 16.dp, vertical = 8.dp), !session.saving, ::length)
        session.failure?.let { Text(it, Modifier.padding(horizontal = 16.dp), color = colors.error) }
        if (full) {
            Text("It can already read all your chats. To change that, choose “Until I turn it off”.",
                Modifier.padding(horizontal = 16.dp, vertical = 8.dp), fontSize = 15.sp, lineHeight = 20.sp)
            return@Column
        }
        // One tap for the two that need nothing more.
        Choice("All chats", reach == Reach.ALL, when {
            lasting && partly && rights.linkedCount() > 0 -> "Only ${rights.linkedCount()} from your linked apps now. Tap to include them all"
            lasting && partly -> "Without your linked apps now. Tap to include them"
            lasting -> "Names and messages, also in linked apps and in chats you start later"
            else -> "Names and messages, also in linked apps"
        }, true, !session.saving) { save(Reach.ALL, tapped = true) }
        Choice("Chosen chats", reach == Reach.CHOSEN, when {
            reach != Reach.CHOSEN -> ""
            !picked.coversChats -> "Choose them below, then tap the check mark"
            else -> counted(picked).summary().replaceFirstChar { it.uppercase() }
        }, true, !session.saving) {
            reach = Reach.CHOSEN
            chose = true
            ticked = ticked.copy(all = false)
        }
        if (already.coversChats) Choice("Only what’s already allowed", reach == Reach.NONE,
            rights.summary(already).replaceFirstChar { it.uppercase() } + ", until you turn it off", true) { save(Reach.NONE) }
        else Choice("None of your chats", reach == Reach.NONE, "It can still do everything else", true, !session.saving) { save(Reach.NONE) }
        Text("What it reads goes to OpenRouter and the company that runs the model.", Modifier.padding(horizontal = 16.dp, vertical = 6.dp),
            color = colors.onSurfaceVariant, fontSize = 13.sp, lineHeight = 17.sp)
        if (reach != Reach.CHOSEN) return@Column
        HorizontalDivider(Modifier.padding(top = 6.dp), thickness = .5.dp)
        if (tooMany) Text("Choose up to 2,000 chats and 512 folders.", Modifier.padding(horizontal = 16.dp), color = colors.error, fontSize = 13.sp)
        PrimaryTabRow(tab) {
            listOf("Chats", "Folders").forEachIndexed { index, label ->
                Tab(tab == index, { tab = index }, text = { Text(label) })
            }
        }
        if (tab == 0) ChatPicker(directory, ticked.chats, Modifier.weight(1f), allowed = open) { ticked = ticked.copy(chats = it) }
        else LazyColumn(Modifier.weight(1f)) {
            if (base.items.isEmpty() || lasting) item {
                Text(if (base.items.isEmpty()) "No folders yet." else "It can then also read chats that you add to the folder later" + (if (directory.keys.any(::isAppRef)) ", and those of linked apps in it." else "."),
                    Modifier.padding(16.dp), color = colors.onSurfaceVariant, fontSize = 14.sp)
            }
            item { ListSearch(query, base.items.size, Modifier.padding(horizontal = 16.dp)) { query = it } }
            val shown = base.items.filter { found(query, it.name) }
            if (shown.isEmpty() && base.items.isNotEmpty()) item { NothingFound(Modifier.padding(horizontal = 16.dp)) }
            items(shown, key = { it.id }) { folder ->
                val before = folder.id in already.folders
                Choice(folder.name, before || folder.id in ticked.folders, if (before) "Already allowed" else base.path(folder), enabled = !before) {
                    ticked = ticked.copy(folders = ticked.folders.toggleChat(folder.id))
                }
            }
        }
    }
}

private enum class Reach { ALL, CHOSEN, NONE }
