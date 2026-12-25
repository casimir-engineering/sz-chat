package org.telegram.friends

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.media.AudioDeviceInfo
import android.media.AudioManager
import android.os.SystemClock
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.currentStateAsState
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.security.MessageDigest

/** One call this phone made or was offered. [seconds] is null when nobody was on the line, or when Android ended the app
 *  during the call: then only [answered] is known. [elsewhere]: another device of the person's took it. */
internal data class PastCall(
    val id: String, val peer: String, val name: String, val group: Boolean, val outgoing: Boolean,
    val at: Long, val seconds: Long? = null, val missed: Boolean = false, val video: Boolean = false,
    val answered: Boolean = false, val elsewhere: Boolean = false,
) {
    /** The chat it belongs to. */
    val chat get() = if (group) "group:$peer" else peer

    val label get() = when {
        missed -> "Missed"
        elsewhere -> "Answered on another device"
        seconds == null && !answered -> if (outgoing) "Not answered" else "Declined"
        else -> (if (outgoing) "Outgoing" else "Incoming") + (if (video) " video call" else " call".takeIf { seconds == null }.orEmpty()) +
            seconds?.let { ", " + callLength(it) }.orEmpty()
    }

    fun json() = JSONObject().put("id", id).put("peer", peer).put("name", name).put("group", group).put("outgoing", outgoing)
        .put("at", at).put("seconds", seconds ?: JSONObject.NULL).put("missed", missed).put("video", video)
        .put("answered", answered).put("elsewhere", elsewhere)

    companion object {
        fun of(row: JSONObject) = PastCall(row.string("id"), row.string("peer"), row.string("name"), row.optBoolean("group"),
            row.optBoolean("outgoing"), row.optLong("at"), if (row.isNull("seconds")) null else row.optLong("seconds"),
            row.optBoolean("missed"), row.optBoolean("video"), row.optBoolean("answered"), row.optBoolean("elsewhere"))
    }
}

internal fun callLength(seconds: Long) = when {
    seconds < 60 -> "$seconds s"
    seconds < 3600 -> "${seconds / 60} min"
    else -> "${seconds / 3600} h ${seconds % 3600 / 60} min"
}

private fun callMoment(ms: Long): String {
    val day = chatDay(ms) ?: return ""
    return if (day == java.time.LocalDate.now()) clockLabel(ms) else "${dayLabel(day)}, ${clockLabel(ms)}"
}

/** The calls of this phone, newest first. They stay on it. Main thread only. */
internal object CallHistory {
    private const val MOST = 200
    private var account = ""
    var calls by mutableStateOf(emptyList<PastCall>())
        private set
    private var file: File? = null
    /** Missed calls from before this aren't looked for in the chats: the list is from then, or was cleared. */
    private var since = 0L
    /** Calls that the person removed from the list. */
    private var removed = emptyList<String>()
    /** How new each chat was when it was last looked through. */
    private val looked = HashMap<String, Long>()

    /** Another account on this phone starts with an empty list, and the old one's is gone. */
    fun open(context: Context, id: String) {
        if (id == account || id.isBlank()) return
        account = id
        val place = File(context.noBackupFilesDir, "calls.json").also { file = it }
        val saved = runCatching { JSONObject(place.readText()) }.getOrNull()?.takeIf { it.string("account") == id }
        calls = saved?.entries("calls").orEmpty().map(PastCall::of)
        removed = saved?.strings("removed").orEmpty()
        since = saved?.optLong("since") ?: 0
        looked.clear()
        if (saved == null) place.delete()
        if (since == 0L) {
            since = System.currentTimeMillis()
            save(calls)
        }
    }

    private fun save(next: List<PastCall>) {
        calls = next.take(MOST)
        val text = JSONObject().put("account", account).put("calls", JSONArray(calls.map { it.json() }))
            .put("since", since).put("removed", JSONArray(removed)).toString()
        val place = file ?: return
        runCatching {
            val fresh = File(place.path + ".new")
            fresh.writeText(text)
            if (!fresh.renameTo(place)) fresh.delete()
        }
    }

    private fun change(id: String, change: (PastCall) -> PastCall) {
        if (calls.any { it.id == id }) save(calls.map { if (it.id == id) change(it) else it })
    }

    /** Until it is answered or declined, a call that comes in is a missed one, also if Android ends the app meanwhile. */
    fun began(call: DirectCall) {
        if (calls.any { it.id == call.key.id }) return
        save(listOf(PastCall(call.key.id, call.key.peer, call.name, call.key.conference, call.phase != Phase.Incoming,
            System.currentTimeMillis(), missed = call.phase == Phase.Incoming)) + calls)
    }

    fun answered(id: String) = change(id) { it.copy(answered = true, missed = false) }

    fun ended(call: DirectCall, startedAt: Long?) = change(call.key.id) { past ->
        past.copy(name = call.name.ifBlank { past.name }, seconds = startedAt?.let { (SystemClock.elapsedRealtime() - it) / 1000 })
    }

    /** One of the two showed a picture. Only then was it a video call, and the chat says the same. */
    fun pictures(id: String) { if (calls.any { it.id == id && !it.video }) change(id) { it.copy(video = true) } }

    /** The person hung up. However else the ringing ends, it stays a missed call. */
    fun declined(id: String) = change(id) { it.copy(missed = false) }

    fun missed(call: DirectCall) = change(call.key.id) { it.copy(missed = true) }

    /** The library says so as soon as the ringing ends. */
    fun elsewhere(id: String, taken: Boolean) = change(id) { it.copy(missed = false, elsewhere = taken) }

    /** The person may have taken or declined it on another device. The chat knows that a moment later, by the ID of the call. */
    suspend fun settle(context: Context) {
        for ((peer, missed) in calls.filter { it.missed && !it.group }.take(20).groupBy { it.peer }) {
            val lines = try { snapshotOf("conversation_preview", JSONObject().put("conversation_id", peer))?.entries("items").orEmpty() }
                catch (cancel: CancellationException) { throw cancel } catch (_: Exception) { continue }
            for (past in missed) {
                val state = lines.firstOrNull { it.string("item_id").let { id -> id == past.id || missedLine(id) == past.id } }?.optJSONObject("call")?.string("state") ?: continue
                if (state == "talked" || state == "declined") change(past.id) { it.copy(missed = false, elsewhere = state == "talked") }
            }
            if (calls.firstOrNull { it.peer == peer && !it.group }?.missed != true) IncomingNotifications.cancelMissed(context, noticeTag(account, peer))
        }
    }

    /** A missed call's line in the chat has an ID of its own, made from the call's. */
    private fun missedLine(call: String) = MessageDigest.getInstance("SHA-256").digest("missed\u0000$call".toByteArray())
        .take(16).joinToString("") { "%02x".format(it) }

    fun knows(line: String) = calls.any { it.id == line || missedLine(it.id) == line }

    private fun add(peer: String, name: String, lines: List<JSONObject>) {
        val new = lines.filterNot { row -> row.string("item_id").let { line -> knows(line) || removed.any { it == line || missedLine(it) == line } } }.map {
            PastCall(it.string("item_id"), peer, name, group = false, outgoing = false, at = it.optLong("timestamp_ms"), missed = true,
                video = it.optJSONObject("call")?.optBoolean("video") == true)
        }
        if (new.isNotEmpty()) save((calls + new).sortedByDescending { it.at })
    }

    private fun missedIn(lines: List<JSONObject>) = lines.filter { it.optJSONObject("call")?.optBoolean("missed") == true }.sortedBy { it.optLong("timestamp_ms") }

    /** Missed calls that nothing told of here: their chat was open, or notifications are off. The chats have them. */
    suspend fun catchUp(rows: Collection<JSONObject>) {
        val owner = account
        for (row in rows.filter {
            callablePeer(it) && it.optLong("timestamp_ms").let { at -> at > since && at != looked[it.string("conversation_id")] }
        }.sortedByDescending { it.optLong("timestamp_ms") }.take(30)) {
            val peer = row.string("conversation_id")
            val now = row.optLong("timestamp_ms")
            val lines = try { snapshotOf("conversation_preview", JSONObject().put("conversation_id", peer))?.entries("items") ?: continue }
                catch (cancel: CancellationException) { throw cancel } catch (_: Exception) { continue }
            if (owner != account) return
            looked[peer] = now
            add(peer, row.string("title"), missedIn(lines).filter { it.optLong("timestamp_ms") > since })
        }
    }

    /** Calls from [peer] that never reached this phone, while it was off for instance: [count] of them, up to [line] in the chat. */
    suspend fun away(peer: String, name: String, line: String, count: Int) {
        val owner = account
        val lines = try { snapshotOf("conversation_preview", JSONObject().put("conversation_id", peer))?.entries("items").orEmpty() }
            catch (cancel: CancellationException) { throw cancel } catch (_: Exception) { return }
        if (owner != account) return
        val missed = missedIn(lines)
        add(peer, name, missed.take(missed.indexOfLast { it.string("item_id") == line } + 1).takeLast(count))
    }

    fun forget(id: String) {
        removed = (removed + id).takeLast(MOST)
        save(calls.filter { it.id != id })
    }

    fun clear() {
        since = System.currentTimeMillis()
        removed = emptyList()
        save(emptyList())
    }
}

/** Asks which kind of call. The camera is asked for before anybody's phone rings. */
@Composable
internal fun CallChoice(name: String, cancel: () -> Unit, call: (video: Boolean) -> Unit) {
    val context = LocalContext.current
    val state by LocalLifecycleOwner.current.lifecycle.currentStateAsState()
    var answer by remember { mutableStateOf<Boolean?>(null) }
    var refused by remember { mutableStateOf(false) }
    val camera = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { answer = it }
    LaunchedEffect(answer, state) {
        val allowed = answer ?: return@LaunchedEffect
        if (state != Lifecycle.State.RESUMED) return@LaunchedEffect
        answer = null
        if (allowed) call(true) else refused = true
    }
    AlertDialog(onDismissRequest = cancel,
        title = { Text("Call $name?") },
        text = {
            Text(if (refused) "SZ Chat may not use the camera. You can allow it in Android’s settings, or make a voice call."
                else "This call is encrypted. Your microphone turns on when they answer, and in a video call your camera too.")
        },
        confirmButton = {
            Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                if (!refused) TextButton({
                    if (context.checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) call(true)
                    else runCatching { camera.launch(Manifest.permission.CAMERA) }.onFailure { refused = true }
                }) { Text("Video call") }
                TextButton({ call(false) }) { Text("Voice call") }
            }
        },
        dismissButton = { TextButton(cancel) { Text("Cancel") } })
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
internal fun CallList(back: () -> Unit, open: (PastCall) -> Unit) {
    var clearing by remember { mutableStateOf(false) }
    var held by remember { mutableStateOf<String?>(null) }
    val context = LocalContext.current
    val rows = FriendsHost.list.collectAsState().value?.entries("rows").orEmpty().associateBy { it.string("conversation_id") }
    val colors = MaterialTheme.colorScheme
    val calls = CallHistory.calls
    var query by remember { mutableStateOf("") }
    fun nameOf(past: PastCall) = rows[past.peer]?.string("title").orEmpty().ifBlank { past.name }.ifBlank { if (past.group) "Group call" else "Unknown caller" }
    // Each time one of these chats gets a new line, which may be the call that was taken on another device.
    val missed = calls.filter { it.missed && !it.group }.take(20)
    LaunchedEffect(missed.map { it.id }, missed.map { rows[it.peer]?.string("subtitle") }) { CallHistory.settle(context) }
    LaunchedEffect(rows.values.map { it.optLong("timestamp_ms") }) { CallHistory.catchUp(rows.values) }
    Column(Modifier.fillMaxSize()) {
        Header("Calls", back = back) {
            if (calls.isNotEmpty()) TelegramButton(R.drawable.msg_delete, "Clear the list") { clearing = true }
        }
        if (calls.isEmpty()) Box(Modifier.fillMaxSize(), Alignment.Center) { Text("No calls yet", color = colors.onSurfaceVariant) }
        else LazyColumn(Modifier.fillMaxSize()) {
            val shown = if (query.isBlank()) calls else calls.filter { found(query, nameOf(it)) }
            item(key = "search") { ListSearch(query, calls.size, Modifier.padding(horizontal = 12.dp, vertical = 4.dp), "Search calls") { query = it } }
            if (shown.isEmpty()) item(key = "none") { NothingFound(Modifier.padding(horizontal = 16.dp)) }
            items(shown, key = { it.id }) { past ->
                val row = rows[past.peer]
                val name = nameOf(past)
                Box {
                    Row(Modifier.fillMaxWidth().combinedClickable(onLongClickLabel = "More", onLongClick = { held = past.id }, onClickLabel = "Open the chat") { open(past) }
                        .heightIn(min = Sizes.personRow).padding(start = 12.dp, end = 6.dp, top = 6.dp, bottom = 6.dp), Arrangement.spacedBy(Sizes.personTextStart - Sizes.personPicture), Alignment.CenterVertically) {
                        val picture = if (past.group) GroupPictures.of(past.peer) else row?.optJSONObject("avatar")
                        if (past.group && picture == null) GroupAvatar(Sizes.personPicture)
                        else FriendsAvatar(picture ?: remember(name) { initialsAvatar(name) }, Sizes.personPicture)
                        Column(Modifier.weight(1f), Arrangement.spacedBy(2.dp)) {
                            Text(name, style = Texts.personName, maxLines = 1, overflow = TextOverflow.Ellipsis,
                                color = if (past.missed) Tones.danger.now else Tones.chatName.now)
                            Row(horizontalArrangement = Arrangement.spacedBy(4.dp), verticalAlignment = Alignment.CenterVertically) {
                                Icon(painterResource(if (past.outgoing) R.drawable.chat_calls_outgoing else R.drawable.chat_calls_incoming), null,
                                    Modifier.size(16.dp), tint = if (past.missed) Tones.danger.now else Tones.accent.now)
                                Text("${past.label} · ${callMoment(past.at)}", style = Texts.personDetail, color = Tones.textGray.now, maxLines = 1, overflow = TextOverflow.Ellipsis)
                            }
                        }
                        if (!past.group) DirectCallButton(row)
                    }
                    DropdownMenu(held == past.id, { held = null }) {
                        DropdownMenuItem({ Text("Remove from the list") }, { held = null; CallHistory.forget(past.id) })
                    }
                }
            }
        }
    }
    if (clearing) AlertDialog({ clearing = false }, title = { Text("Clear the list of calls?") },
        text = { Text("Your chats stay as they are.") },
        confirmButton = { TextButton({ clearing = false; CallHistory.clear() }) { Text("Clear", color = colors.error) } },
        dismissButton = { TextButton({ clearing = false }) { Text("Cancel") } })
}

/** A call in the chat, as a message of the one who called. A tap calls [peer] again, after the question. */
@Composable
internal fun CallLine(item: JSONObject, peer: String?, modifier: Modifier = Modifier) {
    val call = item.optJSONObject("call")
    val outgoing = call?.optBoolean("outgoing") == true
    val missed = call?.optBoolean("missed") == true
    val row = FriendsHost.list.collectAsState().value?.entries("rows")?.firstOrNull { it.string("conversation_id") == peer }
    val client = BackgroundCalls.client
    val again = if (client == null || row == null || !callablePeer(row)) null else ({ client.confirm = DialRequest(row.string("conversation_id"), row.string("title")) })
    val colors = MaterialTheme.colorScheme
    Box(modifier.fillMaxWidth().padding(top = 5.dp), if (outgoing) Alignment.CenterEnd else Alignment.CenterStart) {
        Surface(shape = bubbleShape(outgoing, Place.ALONE), color = if (outgoing) colors.primaryContainer else colors.surfaceVariant,
            contentColor = if (outgoing) Tones.messageOut.now else Tones.messageIn.now) {
            Row(Modifier.widthIn(max = 310.dp + TAIL).clickable(enabled = again != null && !inCall, onClickLabel = "Call back") { again?.invoke() }
                .padding(bubblePadding(outgoing)).padding(vertical = 2.dp), Arrangement.spacedBy(10.dp), Alignment.CenterVertically) {
                Icon(painterResource(if (outgoing) R.drawable.chat_calls_outgoing else R.drawable.chat_calls_incoming), null, Modifier.size(18.dp),
                    tint = if (missed) Tones.danger.now else if (outgoing) Tones.checkOut.now else Tones.quoteIn.now)
                Column(Modifier.weight(1f, fill = false)) {
                    Text(item.string("text"), fontSize = LocalAppearance.current.textSize.sp)
                    val at = item.optLong("timestamp_ms")
                    if (at > 0) Text(clockLabel(at), style = Texts.messageTime, color = if (outgoing) Tones.timeOut.now else Tones.timeIn.now)
                }
                Icon(painterResource(if (call?.optBoolean("video") == true) R.drawable.msg_videocall else R.drawable.msg_calls), null, Modifier.size(22.dp),
                    tint = if (outgoing) Tones.checkOut.now else Tones.quoteIn.now)
            }
        }
    }
}

/** A video call: the camera starts as soon as they have answered, and the sound comes from the speaker unless there is a headset. */
@Composable
internal fun StartCamera(client: DirectCalls, controls: VideoActions?) {
    if (!client.camera || controls == null || client.call?.phase != Phase.Active) return
    val context = LocalContext.current
    LaunchedEffect(client) {
        controls.startCamera()
        if (!headset(context)) for (attempt in 1..20) { if (client.loud()) break; delay(200) }
        client.camera = false
    }
}

private fun headset(context: Context) = context.getSystemService(AudioManager::class.java).getDevices(AudioManager.GET_DEVICES_OUTPUTS).any {
    it.type !in setOf(AudioDeviceInfo.TYPE_BUILTIN_EARPIECE, AudioDeviceInfo.TYPE_BUILTIN_SPEAKER, AudioDeviceInfo.TYPE_BUILTIN_SPEAKER_SAFE,
        AudioDeviceInfo.TYPE_TELEPHONY, AudioDeviceInfo.TYPE_REMOTE_SUBMIX)
}
