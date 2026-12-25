package org.telegram.friends

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.shenzhen.friends.embed.SZFriends
import app.shenzhen.friends.plugin.FriendsHost
import app.shenzhen.friends.plugin.FriendsException
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import org.json.JSONObject
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException

private val contactIntents = setOf(
    "accept_request", "decline_request", "cancel_request", "mark_verified",
    "accept_key_change", "delete_history", "remove_friend", "block", "unblock",
)

private suspend fun watchDetails(id: String, onDetails: (JSONObject) -> Unit) {
    val fields = JSONObject().put("view", "details").put("params", JSONObject().put("conversation_id", id))
    val subscription = withContext(NonCancellable) {
        val result = FriendsHost.request(FriendsHost.HOST, "subscribe", fields)
        val sub = result.reply.optJSONObject("result")?.string("subscription")
        check(!sub.isNullOrBlank()) { "These contact details aren’t available." }
        fun receive(frame: JSONObject) {
            frame.optJSONObject("data")?.takeIf { it.string("conversation_id") == id }?.let(onDetails)
        }
        FriendsHost.watch(sub, ::receive)
        result.snapshot?.let(::receive)
        sub
    }
    try {
        awaitCancellation()
    } finally {
        withContext(NonCancellable) {
            FriendsHost.unwatch(subscription)
            runCatching { FriendsHost.call("unsubscribe", JSONObject().put("subscription", subscription)) }
        }
    }
}

private val codeIntents = setOf("mark_verified", "accept_key_change")

/** What was tapped, and the comparison code that was on the screen then. */
private class ContactChoice(val action: JSONObject, val code: String)

internal fun contactActionFields(id: String, action: JSONObject, deleteHistory: Boolean, code: String = ""): JSONObject? {
    val kind = action.string("action")
    if (id.isBlank() || kind !in contactIntents) return null
    return JSONObject().put("conversation_id", id).apply {
        if (kind == "remove_friend" && deleteHistory &&
            action.optJSONObject("confirm")?.optJSONObject("option")?.string("field") == "delete_history"
        ) put("delete_history", true)
        if (kind in codeIntents && code.isNotBlank()) put("comparison_code", code)
    }
}

@Composable
internal fun ConversationDetails(
    id: String,
    row: JSONObject?,
    request: JSONObject?,
    ready: Boolean,
    back: () -> Unit,
    message: () -> Unit,
    removed: () -> Unit,
    preview: (String) -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var details by remember(id, ready) { mutableStateOf<JSONObject?>(null) }
    var error by remember(id) { mutableStateOf<String?>(null) }
    var pending by remember(id) { mutableStateOf<ContactChoice?>(null) }
    var busy by remember(id) { mutableStateOf(false) }
    var retry by remember(id) { mutableIntStateOf(0) }
    LaunchedEffect(id, ready, retry) {
        if (!ready) return@LaunchedEffect
        try {
            watchDetails(id) { details = it }
        } catch (failure: CancellationException) {
            throw failure
        } catch (failure: Exception) {
            error = failure.message ?: "Couldn’t load contact details."
        }
    }

    val translate = chatTranslation(id, ready && request == null)
    val data = details
    val title = data?.string("title").orEmpty().ifBlank { row?.string("title").orEmpty().ifBlank { "Contact" } }
    val route = connection(data?.optJSONObject("route") ?: row?.optJSONObject("route"), row?.optJSONObject("found"))
    val verification = data?.optJSONObject("verification")
    val keyChange = data?.optJSONObject("key_change")
    // Two people may be comparing a code when another one takes its place. A tap meant for the
    // old code must not confirm the new one, so its button waits a moment, and the page says why.
    val code = verification?.string("comparison_code").orEmpty()
    var settledCode by remember(id) { mutableStateOf("") }
    var codeChanged by remember(id) { mutableStateOf(false) }
    val codeSettled = code == settledCode
    LaunchedEffect(id, code) {
        if (code.isBlank() || code == settledCode) return@LaunchedEffect
        if (settledCode.isNotBlank()) {
            codeChanged = true
            delay(2_000)
        }
        settledCode = code
    }
    val automatic = data?.optJSONObject("auto_accept")
    val received = data?.optJSONObject("received")
    val requestActions = request?.entries("actions").orEmpty()
    val actions = data?.entries("actions").orEmpty().filterNot {
        it.string("action") == "block" &&
            (requestActions.any { action -> action.string("action") == "block" } || keyChange != null)
    }

    fun run(kind: String, fields: JSONObject, onSuccess: () -> Unit = {}) {
        if (!ready || busy) return
        busy = true
        error = null
        scope.launch {
            try {
                FriendsHost.call(kind, fields)
                if (kind in setOf("accept_request", "decline_request", "block", "remove_friend")) MessageNotifications.withdraw(context, id)
                onSuccess()
            } catch (failure: CancellationException) {
                throw failure
            } catch (failure: Exception) {
                if (kind in codeIntents && (failure as? FriendsException)?.code == "stale") codeChanged = true
                else error = failure.message ?: "Couldn’t perform that action."
            } finally {
                busy = false
            }
        }
    }

    fun runAction(action: JSONObject, shown: String, deleteHistory: Boolean = false) {
        val kind = action.string("action")
        if (kind == "show_file") {
            val path = action.string("path")
            if (path.isNotBlank() && FriendsHost.wasOffered(path)) preview(path)
            else error = "This file is no longer available."
            return
        }
        val fields = contactActionFields(id, action, deleteHistory, shown) ?: return
        val current = details
        val offered = requestActions + current?.entries("actions").orEmpty() +
            current?.optJSONObject("key_change")?.entries("actions").orEmpty() +
            listOfNotNull(current?.optJSONObject("verification")?.optJSONObject("action"))
        if (offered.none { it.toString() == action.toString() }) {
            error = "This action is no longer available."
            return
        }
        run(kind, fields) {
            when (kind) {
                "remove_friend", "decline_request", "cancel_request" -> removed()
                "accept_request" -> back()
            }
        }
    }

    fun choose(action: JSONObject, shown: String = "") {
        if (!ready || busy) return
        // The same question as in the list of chats.
        if (action.string("action") == "delete_history" && row != null && canDeleteChats()) {
            deleteChats(listOf(row), removed)
            return
        }
        if (action.optJSONObject("confirm") != null || action.optJSONObject("arm") != null ||
            action.string("action") == "accept_key_change"
        ) pending = ContactChoice(action, shown)
        else runAction(action, shown)
    }

    pending?.let { choice ->
        ContactConfirmation(choice.action, title, { pending = null }) { deleteHistory ->
            pending = null
            runAction(choice.action, choice.code, deleteHistory)
        }
    }

    val colors = MaterialTheme.colorScheme
    val codeInWarning = keyChange != null && code.isNotBlank()
    val codeAndAnswer: @Composable (JSONObject) -> Unit = { item ->
        if (code.isNotBlank()) ComparisonCode(code, item.string("comparison_code_accessibility_label"))
        if (codeInWarning) ContactNotes("", "", item.string("body"))
        if (codeChanged && item.string("state") != "verified") Text("The code has changed. Compare it again.",
            Modifier.padding(horizontal = 16.dp, vertical = 4.dp), fontSize = 13.sp, color = colors.error)
        val answer = item.optJSONObject("action")
        if (answer != null) ContactAction(answer, ready && !busy && (codeSettled || answer.string("action") !in codeIntents)) { choose(answer, code) }
        else if (code.isNotBlank()) Spacer(Modifier.height(12.dp))
    }
    Column(Modifier.fillMaxSize()) {
        Header("Contact info", back = back)
        Column(Modifier.fillMaxWidth().weight(1f).verticalScroll(rememberScrollState()),
            horizontalAlignment = Alignment.CenterHorizontally) {
            Column(Modifier.fillMaxWidth().padding(horizontal = 24.dp, vertical = 28.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(8.dp)) {
                PersonPicture(data?.optJSONObject("avatar") ?: row?.optJSONObject("avatar"), title, 132.dp)
                Text(title, fontSize = 26.sp, lineHeight = 32.sp, fontWeight = FontWeight.SemiBold, textAlign = TextAlign.Center)
                route?.let {
                    Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                        Text(it.label, color = colors.onSurfaceVariant, fontSize = 14.sp)
                        RouteIndicator(it)
                    }
                }
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    TextButton(onClick = message) { Text("Message") }
                    if (ready) DirectCallButton(row)
                }
            }

            Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp)) {
                if (error != null) Text(requireNotNull(error), color = colors.error, modifier = Modifier.padding(8.dp))
                if (data == null && request == null) {
                    if (error != null) TextButton(onClick = { error = null; retry++ }) { Text("Try again") }
                    else if (ready) LinearProgressIndicator(Modifier.fillMaxWidth())
                    else Text("Connecting…", color = colors.onSurfaceVariant, modifier = Modifier.padding(8.dp))
                }
                // First on the page, with the code before the answers: nobody should have to look for it.
                keyChange?.let { alert ->
                    ContactSection {
                        ContactRow(alert.string("title"), alert.string("body"), tint = colors.error)
                        if (codeInWarning) verification?.let { item ->
                            codeAndAnswer(item)
                        }
                        alert.entries("actions").forEach { ContactAction(it, ready && !busy) { choose(it, code) } }
                    }
                }
                data?.let { snapshot ->
                    val friendsId = snapshot.string("friends_id")
                    if (friendsId.isNotBlank()) ContactSection {
                        val confirmed = snapshot.string("id_confirmed_label").takeIf { snapshot.optBoolean("id_confirmed") }
                        ContactRow(friendsId, listOfNotNull("Friends ID", confirmed).joinToString(" · "),
                            trailing = "Copy", clickLabel = snapshot.string("copy_id_accessibility_label").ifBlank { "Copy Friends ID" }, leftToRight = true,
                            onClick = {
                                context.getSystemService(ClipboardManager::class.java)
                                    ?.setPrimaryClip(ClipData.newPlainText("Friends ID", friendsId))
                            })
                    }
                }
                if (request == null && data != null) SharedMediaRow(id, title)
                if (row?.has("muted") == true && request == null) ContactSection {
                    MuteSwitch(id, row.optBoolean("muted"), ready && !busy) { error = it }
                }
                translate?.takeIf { canTranslateChats() }?.let { ContactSection {
                    TranslateChat(id, it, Modifier.padding(horizontal = 16.dp, vertical = 12.dp))
                } }
                request?.let { card ->
                    ContactSection {
                        ContactRow(card.string("title"), card.string("subtitle"))
                        ContactNotes(card.string("code_prompt"), card.string("comparison_code"), card.string("footnote"))
                        requestActions.forEach { ContactAction(it, ready && !busy) { choose(it) } }
                    }
                }
                if (!codeInWarning) verification?.let { item ->
                    ContactSection {
                        ContactRow(item.string("label"), item.string("body"))
                        codeAndAnswer(item)
                    }
                }
                if (automatic?.optBoolean("available") == true) ContactSection {
                    val enabled = automatic.optBoolean("enabled")
                    val toggle: (Boolean) -> Unit = {
                        run("set_auto_accept", JSONObject().put("conversation_id", id).put("enabled", it))
                    }
                    Row(Modifier.fillMaxWidth().toggleable(enabled, enabled = ready && !busy, role = Role.Switch,
                        onValueChange = toggle).padding(horizontal = 16.dp, vertical = 12.dp),
                        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                        Column(Modifier.weight(1f)) {
                            Text(automatic.string("title"), fontSize = 16.sp)
                            Text(automatic.string("body"), fontSize = 13.sp, color = colors.onSurfaceVariant)
                        }
                        Switch(enabled, onCheckedChange = null, enabled = ready && !busy)
                    }
                }
                received?.let { item ->
                    ContactSection {
                        ContactRow(item.string("label"))
                        item.optJSONObject("action")?.let { ContactAction(it, ready && !busy) { choose(it) } }
                    }
                }
                if (actions.isNotEmpty()) ContactSection {
                    actions.forEach { ContactAction(it, ready && !busy) { choose(it) } }
                }
                Spacer(Modifier.height(12.dp))
            }
        }
    }
}

@Composable
private fun ContactConfirmation(action: JSONObject, title: String, cancel: () -> Unit, run: (Boolean) -> Unit) {
    val info = action.optJSONObject("confirm")
    val arm = action.optJSONObject("arm")
    val option = info?.optJSONObject("option")?.takeIf { it.string("field") == "delete_history" }
    var deleteHistory by remember(action) { mutableStateOf(false) }
    val destructive = info?.optBoolean("destructive") == true || action.string("style") == "destructive"
    AlertDialog(onDismissRequest = cancel,
        title = { Text(info?.string("title").orEmpty().ifBlank { action.string("label") }) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(info?.string("body").orEmpty().ifBlank { action.string("note") }.ifBlank {
                    if (arm != null) "Block messages and calls from $title?"
                    else "If somebody else is pretending to be $title, they will get what you write here."
                })
                if (option != null) Row(Modifier.fillMaxWidth().toggleable(deleteHistory, role = Role.Checkbox,
                    onValueChange = { deleteHistory = it }), verticalAlignment = Alignment.CenterVertically) {
                    Checkbox(deleteHistory, onCheckedChange = null)
                    Text(option.string("label"), Modifier.padding(start = 8.dp))
                }
            }
        },
        dismissButton = { TextButton(onClick = cancel) { Text(info?.string("cancel_label").orEmpty().ifBlank { "Cancel" }) } },
        confirmButton = {
            TextButton(onClick = { run(deleteHistory) }) {
                Text(info?.string("confirm_label").orEmpty().ifBlank { action.string("label") },
                    color = if (destructive) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.primary)
            }
        })
}

@Composable
internal fun ContactSection(content: @Composable ColumnScope.() -> Unit) {
    Surface(Modifier.fillMaxWidth(), shape = RoundedCornerShape(16.dp),
        color = MaterialTheme.colorScheme.surfaceContainerHighest) {
        Column(content = content)
    }
}

@Composable
internal fun ContactRow(
    title: String,
    subtitle: String? = null,
    tint: androidx.compose.ui.graphics.Color = MaterialTheme.colorScheme.onSurface,
    trailing: String? = null,
    clickLabel: String? = null,
    enabled: Boolean = true,
    leftToRight: Boolean = false,
    onClick: (() -> Unit)? = null,
) {
    val colors = MaterialTheme.colorScheme
    Row(Modifier.fillMaxWidth().then(if (onClick != null) Modifier.clickable(enabled = enabled, role = Role.Button,
        onClickLabel = clickLabel, onClick = onClick) else Modifier)
        .heightIn(min = 56.dp).padding(horizontal = 16.dp, vertical = 12.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Text(title, color = if (enabled) tint else colors.onSurface.copy(alpha = .38f), fontSize = 16.sp,
                style = if (leftToRight) LocalTextStyle.current.leftToRight() else LocalTextStyle.current)
            subtitle?.takeIf { it.isNotBlank() }?.let { Text(it, color = colors.onSurfaceVariant, fontSize = 13.sp, lineHeight = 18.sp) }
        }
        trailing?.let { Text(it, color = colors.primary, fontWeight = FontWeight.Medium) }
    }
}

@Composable
private fun ContactAction(action: JSONObject, enabled: Boolean, run: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    ContactRow(action.string("label"), action.string("note"),
        tint = if (action.string("style") == "destructive") colors.error else colors.primary,
        enabled = enabled, onClick = run)
}

/** Two rows of four groups; rows of two where the person's text is large. */
@Composable
private fun ComparisonCode(code: String, spoken: String) {
    val groups = code.split(' ')
    val row = if (groups.size < 8) groups.size else if (LocalDensity.current.fontScale > 1.3f) 2 else 4
    Column(Modifier.padding(horizontal = 16.dp, vertical = 4.dp)
        .clearAndSetSemantics { contentDescription = spoken.ifBlank { code } },
        verticalArrangement = Arrangement.spacedBy(4.dp)) {
        groups.chunked(row).forEach {
            Text(it.joinToString(" "), fontFamily = FontFamily.Monospace, fontSize = if (groups.size < 8) 22.sp else 19.sp,
                fontWeight = FontWeight.Medium, maxLines = 1, softWrap = false, color = MaterialTheme.colorScheme.onSurface,
                style = LocalTextStyle.current.leftToRight())
        }
    }
}

@Composable
private fun ContactNotes(before: String, code: String, after: String) {
    val lines = listOf(before, code, after)
    if (lines.none { it.isNotBlank() }) return
    Column(Modifier.padding(horizontal = 16.dp, vertical = 4.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        lines.forEachIndexed { index, line ->
            if (line.isNotBlank()) Text(line,
                fontFamily = if (index == 1) FontFamily.Monospace else FontFamily.Default,
                fontSize = if (index == 1) 22.sp else 13.sp, color = MaterialTheme.colorScheme.onSurfaceVariant,
                style = if (index == 1) LocalTextStyle.current.leftToRight() else LocalTextStyle.current)
        }
    }
}

@Composable
internal fun SharedFilesScreen(
    inbox: JSONObject?,
    back: () -> Unit,
    open: (String) -> Unit,
) {
    var draft by remember { mutableStateOf<Draft?>(null) }
    var selected by remember { mutableStateOf<JSONObject?>(null) }
    var sending by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val attempts = remember { mutableMapOf<String, Draft>() }
    val scope = rememberCoroutineScope()
    LaunchedEffect(Unit) {
        val folder = FriendsHost.newOutgoingFolder()
        try {
            val answer = suspendCancellableCoroutine<String?> { continuation ->
                SZFriends.command("sharedFiles", JSONObject().put("folder", folder.absolutePath)) { result, failure ->
                    if (failure == null) continuation.resume(result)
                    else continuation.resumeWithException(IllegalStateException(failure))
                }
            }
            draft = withContext(Dispatchers.IO) {
                val files = stagedFiles(folder, answer).take(100)
                if (files.isEmpty()) folder.deleteRecursively()
                Draft(files = files)
            }
        } catch (failure: CancellationException) {
            throw failure
        } catch (failure: Exception) {
            error = failure.message ?: "Couldn’t read the shared files."
        }
    }
    var query by remember { mutableStateOf("") }
    selected?.let { recipient ->
        AlertDialog(onDismissRequest = { if (!sending) selected = null },
            title = { Text("Send to ${recipient.string("title")}?") },
            text = { Text(draft?.files.orEmpty().joinToString("\n") { it.name }) },
            dismissButton = { TextButton(enabled = !sending, onClick = { selected = null }) { Text("Cancel") } },
            confirmButton = {
                TextButton(enabled = !sending && draft?.empty == false, onClick = {
                    val shared = draft ?: return@TextButton
                    val id = recipient.string("conversation_id")
                    val transfer = attempts.getOrPut(id) { Draft(files = shared.files) }
                    sending = true
                    error = null
                    scope.launch {
                        try {
                            transfer.send(id)
                            open(id)
                        } catch (failure: CancellationException) {
                            throw failure
                        } catch (failure: Exception) {
                            error = failure.message ?: "Couldn’t send the files."
                            selected = null
                        } finally {
                            sending = false
                        }
                    }
                }) { Text("Send") }
            })
    }
    Column(Modifier.fillMaxSize()) {
        Header("Send files", back = back)
        Column(Modifier.fillMaxWidth().weight(1f).verticalScroll(rememberScrollState()).padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp)) {
            error?.let { Text(it, color = MaterialTheme.colorScheme.error) }
            val files = draft?.files
            when {
                files == null || inbox == null -> if (error == null) LinearProgressIndicator(Modifier.fillMaxWidth())
                files.isEmpty() -> Text("No shared files are available.")
                else -> {
                    Text(files.joinToString("\n") { it.name }, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    val recipients = dialogs(inbox, null).filter {
                        it.string("drop_label").isNotBlank() && !it.optBoolean("blocked") && takesFiles(it.string("conversation_id"), files)
                    }
                    if (recipients.isEmpty()) Text("No conversations can receive these files.")
                    else ListSearch(query, recipients.size, hint = "Search chats") { query = it }
                    val shown = recipients.filter { found(query, it.string("title")) }
                    if (shown.isEmpty() && recipients.isNotEmpty()) NothingFound()
                    else if (shown.isNotEmpty()) ContactSection {
                        shown.forEach { row ->
                            ContactRow(row.string("title"), enabled = !sending, onClick = { selected = row })
                        }
                    }
                }
            }
        }
    }
}

internal fun transferOptions(item: JSONObject): List<Triple<String, String, JSONObject>> {
    val transfer = item.string("transfer_id")
    return item.entries("actions").mapNotNull { action ->
        val name = action.string("action")
        val fields = when (name) {
            "boost_transfer", "skip_boost" -> transfer.takeIf { it.isNotBlank() }
                ?.let { JSONObject().put("transfer_id", it) }
            "add_from_mention" -> if (action.string("friends_id").isNotBlank() && action.string("identity_key").isNotBlank())
                JSONObject().put("friends_id", action.string("friends_id"))
                    .put("identity_key", action.string("identity_key")).apply {
                        action.string("name").takeIf { it.isNotBlank() }?.let { put("name", it) }
                    }
            else null
            else -> null
        }
        fields?.let { Triple(name, action.string("label"), it) }
    }
}

@Composable
internal fun TransferOptions(item: JSONObject, close: () -> Unit, run: (String, JSONObject) -> Unit) {
    val actions = transferOptions(item)
    if (actions.isEmpty()) {
        // The last option can go away while the dialog is open.
        LaunchedEffect(Unit) { close() }
        return
    }
    AlertDialog(onDismissRequest = close,
        title = { Text("File options") },
        text = {
            Column {
                actions.forEach { (name, label, fields) ->
                    TextButton(onClick = { run(name, fields) }) { Text(label) }
                }
            }
        },
        confirmButton = { TextButton(onClick = close) { Text("Close") } })
}
