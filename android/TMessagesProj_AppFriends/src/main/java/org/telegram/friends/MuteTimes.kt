package org.telegram.friends

import android.content.Context
import android.widget.Toast
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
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
    /** Notifies although its folder is muted. */
    val always = folder != null && chat?.optBoolean("always_notify") == true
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

    /** In a muted folder it notifies from now on all the same, unless it goes [withFolder]. */
    suspend fun unmute(chat: String, withFolder: Boolean = false) = set(chat, false) { if (withFolder) put("with_folder", true) }

    /** As it was when [was] was read. */
    suspend fun restore(chat: String, was: Hush) = when {
        was.itself -> mute(chat, was.itselfUntil?.coerceAtLeast(System.currentTimeMillis() + 1000))
        else -> unmute(chat, withFolder = !was.always)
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

/** For how long. [choose] gets the end, or null for always. [folder]: its name, for a chat that can be muted with it. */
@Composable
internal fun MuteChoices(close: () -> Unit, title: String = "Mute notifications", note: String = "", folder: String? = null,
                         withFolder: () -> Unit = {}, choose: (Long?) -> Unit) {
    val now = remember { System.currentTimeMillis() }
    val morning = remember { LocalDate.now().plusDays(1).atTime(8, 0).atZone(ZoneId.systemDefault()).toInstant().toEpochMilli() }
    AlertDialog(onDismissRequest = close, title = { Text(title) }, text = {
        Column {
            if (note.isNotEmpty()) Text(note, Modifier.padding(bottom = 8.dp), fontSize = 15.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
            if (folder != null) ChatOption(R.drawable.msg_folders, "With “$folder”", withFolder)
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
        hush.always && !hush.muted -> "Always notifies"
        hush.muted && !hush.itself && folder != null -> "Muted with “$folder”"
        hush.until != null -> mutedUntil(hush.until)
        else -> ""
    }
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
    if (asking) MuteChoices({ asking = false }, folder = folder.takeIf { hush.always }, withFolder = {
        asking = false
        change { MuteTimes.unmute(chat, withFolder = true) }
    }) { until ->
        asking = false
        change { MuteTimes.mute(chat, until) }
    }
}
