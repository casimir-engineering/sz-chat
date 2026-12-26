package org.telegram.friends

import android.content.Context
import android.widget.Toast
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.lifecycleScope
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.*
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import org.json.JSONObject
import java.time.LocalDate
import java.time.ZoneId

/** Whether a folder can be muted. */
internal fun folderMutes() = "chat.folders.mute" in FriendsHost.helperCapabilities()

/** Whether a chat can be told to always notify before a folder of it is muted. */
internal fun notifiesAhead() = "chat.notify.always" in FriendsHost.helperCapabilities()

/** What a chat's row or page says of its mute. */
internal class Hush(chat: JSONObject?) {
    val muted = chat?.optBoolean("muted") == true
    /** Until when it is quiet, for whichever reason. */
    val until = chat?.optLong("muted_until_ms")?.takeIf { muted && it > 0 }
    /** The muted folder that it is in. */
    val folder = chat?.string("folder_muted")?.ifEmpty { null }
    /** The chat itself is muted, not only its folder. */
    val itself = if (folder == null) muted else chat?.optBoolean("muted_itself") == true
    val itselfUntil = if (folder == null) until else chat?.optLong("muted_itself_until_ms")?.takeIf { it > 0 }
    /** Notifies although its folder is muted, now or once it is. */
    val always = chat?.optBoolean("always_notify") == true
}

/** Mutes chats. The library ends a mute by itself; older versions of the app did that, and left a file of the ends. */
internal object MuteTimes {
    fun install(context: Context) {
        val app = context.applicationContext
        CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate).launch {
            FriendsHost.list.map { it?.optJSONObject("footer")?.string("friends_id").orEmpty() }.filter { it.isNotBlank() }
                .distinctUntilChanged().collectLatest { handOver(SealedFile(app, "szchat.index.1", "MuteTimes", "szchat.mutes.1/$it")) }
        }
    }

    private val lock = Mutex()
    private var file: SealedFile? = null

    /** Gives the library the ends that this app was to keep. What fails is tried again twice, then with the next start. */
    private suspend fun handOver(old: SealedFile) {
        file = old
        for (wait in longArrayOf(0, 30_000, 300_000)) {
            delay(wait)
            for (chat in ends(old).keys) lock.withLock {
                // Not when the person chose something else meanwhile.
                val end = ends(old)[chat] ?: return@withLock
                if (handOver(chat, end)) forget(old, chat)
            }
            if (ends(old).isEmpty()) return
        }
    }

    private suspend fun handOver(chat: String, end: Long): Boolean = try {
        val facts = if (!chat.startsWith("group/")) snapshotOf("conversation_preview", JSONObject().put("conversation_id", chat))
            else snapshotOf("groups")?.entries("groups")?.find { groupKey(it.string("group_id")) == chat }
        val hush = Hush(facts)
        // Not when it was unmuted by hand meanwhile, or has an end that the library knows.
        if (hush.itself && hush.itselfUntil == null) {
            val later = end > System.currentTimeMillis() + 1000
            send(chat, later) { if (later) put("until_ms", end) else put("with_folder", true) }
        }
        facts?.has("muted") == true
    } catch (cancel: CancellationException) { throw cancel } catch (_: Exception) { false }

    /** Empty also for a file that can't be read now. */
    private suspend fun ends(old: SealedFile): Map<String, Long> = withContext(Dispatchers.IO) {
        runCatching {
            val json = JSONObject(String(old.read() ?: return@runCatching emptyMap()))
            json.keys().asSequence().associate { listed(it) to json.getLong(it) }
        }.getOrDefault(emptyMap())
    }

    /** The person's own groups have two names: "group/" in the list, "group:" in the library and for the Assistant. */
    private fun listed(chat: String) = if (chat.startsWith("group:")) "group/" + chat.removePrefix("group:") else chat

    private suspend fun forget(old: SealedFile, chat: String) = withContext(NonCancellable + Dispatchers.IO) {
        val ends = ends(old)
        if (listed(chat) in ends) runCatching {
            if (ends.size == 1) old.delete() else old.write(JSONObject(ends - listed(chat)).toString().toByteArray())
        }
    }

    /** What the person chose, instead of an older end. */
    private suspend fun set(chat: String, muted: Boolean, more: JSONObject.() -> Unit) = lock.withLock {
        send(chat, muted, more)
        file?.let { forget(it, chat) }
        Unit
    }

    private suspend fun send(chat: String, muted: Boolean, more: JSONObject.() -> Unit) {
        val id = if (chat.startsWith("group/")) "group:" + chat.removePrefix("group/") else chat
        FriendsHost.call("set_muted", JSONObject().put("conversation_id", id).put("muted", muted).apply(more))
    }

    /** [until] null: for good. */
    suspend fun mute(chat: String, until: Long?) = set(chat, true) { until?.let { put("until_ms", it) } }

    /** In a muted folder it notifies from now on all the same. */
    suspend fun unmute(chat: String) = set(chat, false) { }

    /** Whether it notifies also while its folder is muted, now or later. Ends its own mute. */
    suspend fun always(chat: String, on: Boolean) = set(chat, false) {
        if (!on) put("with_folder", true) else if (notifiesAhead()) put("always_notify", true)
    }

    /** As it was when [was] was read. */
    suspend fun restore(chat: String, was: Hush) = when {
        was.itself -> mute(chat, was.itselfUntil?.coerceAtLeast(System.currentTimeMillis() + 1000))
        else -> always(chat, was.always)
    }
}

private const val HOUR = 3_600_000L

/** "14:32", or "tomorrow, 08:00". */
private fun endLabel(until: Long): String = when (val day = chatDay(until)) {
    null, LocalDate.now() -> clockLabel(until)
    LocalDate.now().plusDays(1) -> "tomorrow, ${clockLabel(until)}"
    else -> "${dayLabel(day)}, ${clockLabel(until)}"
}

internal fun mutedUntil(until: Long) = "Muted until ${endLabel(until)}".asLabel()

/** For how long. [choose] gets the end, or null for always. [first] stands above the times. */
@Composable
internal fun MuteChoices(close: () -> Unit, title: String = "Mute notifications", note: String = "", first: @Composable () -> Unit = {},
                         choose: (Long?) -> Unit) {
    val now = remember { System.currentTimeMillis() }
    val morning = remember { LocalDate.now().plusDays(1).atTime(8, 0).atZone(ZoneId.systemDefault()).toInstant().toEpochMilli() }
    AlertDialog(onDismissRequest = close, title = { Text(title) }, text = {
        Column {
            if (note.isNotEmpty()) Text(note, Modifier.padding(bottom = 8.dp), fontSize = 15.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
            first()
            ChatOption(R.drawable.msg_mute_1h, "For 1 hour") { choose(now + HOUR) }
            ChatOption(R.drawable.msg_mute_period, "For 8 hours") { choose(now + 8 * HOUR) }
            ChatOption(R.drawable.msg_mute_period, "Until ${endLabel(morning)}") { choose(morning) }
            ChatOption(R.drawable.msg_mute, "Always") { choose(null) }
        }
    }, confirmButton = { TextButton(close) { Text("Cancel") } })
}

/** The name of a folder by its ID, for the pages of a chat. */
internal val LocalFolderName = compositionLocalOf<(String) -> String?> { { null } }

/** What the page of a chat says of it: until when, by which folder, or that it notifies in spite of that. */
@Composable
internal fun muteLine(hush: Hush): String {
    val folder = hush.folder?.let { LocalFolderName.current(it) }
    return when {
        hush.always && hush.folder != null && !hush.muted -> "Always notifies"
        hush.muted && !hush.itself && folder != null -> "Muted with “$folder”"
        hush.until != null -> mutedUntil(hush.until)
        else -> ""
    }
}

/** The folder of a chat that "Always notify" is about, by the chat's ID in the list. */
internal val LocalFolderAround = compositionLocalOf<(String) -> String?> { { null } }

/** The name of the folder that [chat] can always notify in spite of. Null: it is in none, or this can't be chosen now. */
@Composable
internal fun quietFolder(chat: String, hush: Hush): String? {
    if (!folderMutes() || hush.folder == null && !notifiesAhead()) return null
    return hush.folder?.let { LocalFolderName.current(it) } ?: LocalFolderAround.current(chat)
}

/** "Always notify" as it is now, and what changes it. While that is on its way, it already shows what was chosen. */
@Composable
private fun rememberAlways(chat: String, hush: Hush): Pair<Boolean, (Boolean) -> Unit> {
    // The menu may be closed before it is done.
    val scope = LocalLifecycleOwner.current.lifecycleScope
    val context = LocalContext.current
    var wanted by remember(chat, hush.always, hush.itself) { mutableStateOf<Boolean?>(null) }
    var busy by remember(chat) { mutableStateOf(false) }
    return (wanted ?: hush.always) to change@{ on ->
        if (busy) return@change
        busy = true
        wanted = on
        scope.launch {
            try { MuteTimes.always(chat, on) }
            catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) {
                wanted = null
                Toast.makeText(context, "Couldn’t change this. Try again.", Toast.LENGTH_SHORT).show()
            } finally { busy = false }
        }
    }
}

private fun evenWhen(folder: String) = "Even when “$folder” is muted"

/** In the menu of a chat that is in a folder. */
@Composable
internal fun AlwaysOption(chat: String, hush: Hush) {
    val folder = quietFolder(chat, hush) ?: return
    val (on, change) = rememberAlways(chat, hush)
    Row(Modifier.fillMaxWidth().toggleable(on, role = Role.Checkbox, onValueChange = change).heightIn(min = 50.dp).padding(vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically) {
        Icon(painterResource(R.drawable.msg_notifications), null, Modifier.size(24.dp), tint = MaterialTheme.colorScheme.onSurfaceVariant)
        Column(Modifier.padding(start = 18.dp).weight(1f)) {
            Text("Always notify", fontSize = 16.sp, color = MaterialTheme.colorScheme.onSurface)
            Text(evenWhen(folder), fontSize = 13.sp, lineHeight = 17.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        Checkbox(on, null, Modifier.padding(start = 12.dp))
    }
}

/** The same on the page of a person or chat. */
@Composable
internal fun AlwaysSection(chat: String, hush: Hush, enabled: Boolean = true) {
    val folder = quietFolder(chat, hush) ?: return
    val (on, change) = rememberAlways(chat, hush)
    ContactSection { SettingsSwitch("Always notify", on, note = evenWhen(folder), enabled = enabled, set = change) }
}

/** The chats of a folder that is to be muted: which of them notify all the same. [rows] have a mute. */
@Composable
internal fun AlwaysChats(folder: String, rows: List<JSONObject>, close: () -> Unit) {
    var query by remember { mutableStateOf("") }
    val shown = remember(rows, query) { rows.filter { found(query, it.string("title")) } }
    AlertDialog(onDismissRequest = close, title = { Text("Chats that always notify") }, text = {
        Column {
            Text(evenWhen(folder) + ".", Modifier.padding(bottom = 8.dp), fontSize = 15.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
            ListSearch(query, rows.size, Modifier.padding(bottom = 4.dp), "Search chats") { query = it }
            LazyColumn(Modifier.weight(1f, fill = false)) {
                if (shown.isEmpty()) item { NothingFound(Modifier) }
                items(shown, key = { it.string("conversation_id") }) { row ->
                    val hush = remember(row) { Hush(row) }
                    val (on, change) = rememberAlways(row.string("conversation_id"), hush)
                    Row(Modifier.fillMaxWidth().toggleable(on, role = Role.Checkbox, onValueChange = change).padding(vertical = 7.dp),
                        verticalAlignment = Alignment.CenterVertically) {
                        ChatAvatar(row, 40.dp)
                        Text(row.string("title").asLabel(), Modifier.weight(1f).padding(horizontal = 12.dp), fontSize = 16.sp, maxLines = 1,
                            overflow = TextOverflow.Ellipsis)
                        Checkbox(on, null)
                    }
                }
            }
        }
    }, confirmButton = { TextButton(close) { Text("Done") } })
}

/** After "Unmute" for a chat in a muted folder. */
internal fun unmutedNotice(context: Context, folder: String?) {
    if (folder != null) Toast.makeText(context, "This chat now notifies you, even while “$folder” is muted.", Toast.LENGTH_LONG).show()
}

/** Mutes or unmutes from the page of a person or chat. */
@Composable
internal fun RowScope.MuteButton(chat: String, hush: Hush, enabled: Boolean, report: (String?) -> Unit) {
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    val folder = hush.folder?.let { LocalFolderName.current(it) }
    var asking by remember(chat) { mutableStateOf(false) }
    var busy by remember(chat) { mutableStateOf(false) }
    fun change(block: suspend () -> Unit) {
        if (busy) return
        busy = true
        report(null)
        scope.launch {
            try { block() }
            catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { report("Couldn’t change this. Try again.") }
            finally { busy = false }
        }
    }
    ProfileButton(if (hush.muted) ProfileSign.UNMUTE else ProfileSign.MUTE, if (hush.muted) "Unmute" else "Mute", enabled && !busy) {
        if (hush.muted) change {
            MuteTimes.unmute(chat)
            unmutedNotice(context, folder)
        } else asking = true
    }
    if (asking) MuteChoices({ asking = false }) { until ->
        asking = false
        change { MuteTimes.mute(chat, until) }
    }
}
