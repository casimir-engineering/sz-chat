package org.telegram.friends

import android.app.AlarmManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.*
import org.json.JSONObject
import java.time.LocalDate
import java.time.ZoneId

/**
 * Chats that are muted for a time. The library only knows muted or not, so the phone that muted a chat also ends it:
 * with its own clock while the app runs, else an alarm starts the app for a moment.
 */
internal object MuteTimes {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val disk = Dispatchers.IO.limitedParallelism(1)
    private lateinit var app: Context
    private var account = ""
    private var file: SealedFile? = null
    private var timer: Job? = null
    private val seen = mutableSetOf<String>()
    private var ends by mutableStateOf<Map<String, Long>>(emptyMap())

    fun install(context: Context) {
        app = context.applicationContext
        scope.launch {
            FriendsHost.list.collect { list ->
                val now = list?.optJSONObject("footer")?.string("friends_id").orEmpty()
                if (now.isBlank()) return@collect
                if (now != account) open(now)
                notice(list?.entries("rows").orEmpty())
            }
        }
    }

    /** Forgets the end of a chat that was unmuted by hand, here or on another device. */
    suspend fun notice(rows: List<JSONObject>) {
        val muted = rows.filter { it.string("conversation_id") in ends && it.has("muted") }
            .associate { it.string("conversation_id") to it.optBoolean("muted") }
        muted.forEach { (chat, on) -> if (on) seen += chat }
        val gone = muted.filter { (chat, on) -> !on && chat in seen }.keys
        if (gone.isNotEmpty()) keep(ends - gone)
    }

    private suspend fun open(next: String) {
        account = next
        seen.clear()
        val opened = SealedFile(app, "szchat.index.1", "MuteTimes", "szchat.mutes.1/$next")
        file = opened
        ends = withContext(disk) {
            runCatching {
                val json = JSONObject(String(opened.read() ?: return@runCatching emptyMap()))
                json.keys().asSequence().associateWith { json.getLong(it) }
            }.getOrDefault(emptyMap())
        }
        seen += ends.keys
        arm()
    }

    private suspend fun keep(next: Map<String, Long>) {
        ends = next
        seen.retainAll(next.keys)
        val target = file
        withContext(disk) {
            runCatching { if (next.isEmpty()) target?.delete() else target?.write(JSONObject(next).toString().toByteArray()) }
        }
        arm()
    }

    private fun arm() {
        timer?.cancel()
        val manager = app.getSystemService(AlarmManager::class.java)
        val alarm = PendingIntent.getBroadcast(app, 0, Intent(app, MuteEndReceiver::class.java), PendingIntent.FLAG_IMMUTABLE)
        val first = ends.values.minOrNull()
        if (first == null) { manager?.cancel(alarm); return }
        // One that is over already comes again when the first try failed.
        manager?.setAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, maxOf(first, System.currentTimeMillis() + 60_000), alarm)
        timer = scope.launch {
            // Looks at the clock now and then: it stands still while the phone sleeps, and people change it.
            while (System.currentTimeMillis() < first) delay((first - System.currentTimeMillis()).coerceIn(200, 60_000))
            end()
        }
    }

    private suspend fun end() {
        val due = ends.filterValues { it <= System.currentTimeMillis() }.keys
        val done = due.filter { chat ->
            try { set(chat, false); true }
            catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { false }
        }
        // Not in the timer that keep() replaces.
        scope.launch {
            if (done.size < due.size) delay(30_000)
            keep(ends - done.toSet())
        }
    }

    // The list names the person's own groups differently.
    private suspend fun set(chat: String, muted: Boolean) = FriendsHost.call("set_muted", JSONObject()
        .put("conversation_id", if (chat.startsWith("group/")) "group:" + chat.removePrefix("group/") else chat).put("muted", muted))

    /** [until] null: for good. */
    suspend fun mute(chat: String, until: Long?) {
        set(chat, true)
        withContext(NonCancellable) { keep(if (until == null) ends - chat else ends + (chat to until)) }
    }

    suspend fun unmute(chat: String) {
        set(chat, false)
        withContext(NonCancellable) { keep(ends - chat) }
    }

    fun until(chat: String): Long? = ends[chat]

    /** The person looks at the app: a mute that ended while the phone slept is over at once. */
    fun opened() { if (ends.values.any { it <= System.currentTimeMillis() }) scope.launch { end() } }

    /** The app was started for this, or its own clock stood still while the phone slept. */
    fun wake() {
        if (ends.isNotEmpty()) scope.launch { end() }
        PushWake.awake(app, 25_000)
        FriendsHost.startForCallService()
    }
}

class MuteEndReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) = MuteTimes.wake()
}

private const val HOUR = 3_600_000L

/** "14:32", or "tomorrow, 08:00". */
private fun endLabel(until: Long): String = when (val day = chatDay(until)) {
    null, LocalDate.now() -> clockLabel(until)
    LocalDate.now().plusDays(1) -> "tomorrow, ${clockLabel(until)}"
    else -> "${dayLabel(day)}, ${clockLabel(until)}"
}

/** For how long. [choose] gets the end, or null for always. */
@Composable
internal fun MuteChoices(close: () -> Unit, choose: (Long?) -> Unit) {
    val now = remember { System.currentTimeMillis() }
    val morning = remember { LocalDate.now().plusDays(1).atTime(8, 0).atZone(ZoneId.systemDefault()).toInstant().toEpochMilli() }
    AlertDialog(onDismissRequest = close, title = { Text("Mute notifications") }, text = {
        Column {
            ChatOption(R.drawable.msg_mute_1h, "For 1 hour") { choose(now + HOUR) }
            ChatOption(R.drawable.msg_mute_period, "For 8 hours") { choose(now + 8 * HOUR) }
            ChatOption(R.drawable.msg_mute_period, "Until ${endLabel(morning)}") { choose(morning) }
            ChatOption(R.drawable.msg_mute, "Always") { choose(null) }
        }
    }, confirmButton = { TextButton(close) { Text("Cancel") } })
}

/** The switch on the page of a person or chat. */
@Composable
internal fun MuteSwitch(chat: String, muted: Boolean, enabled: Boolean, report: (String?) -> Unit) {
    val scope = rememberCoroutineScope()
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
    Row(Modifier.fillMaxWidth().toggleable(muted, enabled = enabled && !busy, role = Role.Switch) {
        if (it) asking = true else change { MuteTimes.unmute(chat) }
    }.padding(horizontal = 16.dp, vertical = 12.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
        Column(Modifier.weight(1f)) {
            Text("Mute notifications", fontSize = 16.sp)
            MuteTimes.until(chat)?.takeIf { muted }?.let {
                Text("Until ${endLabel(it)}".asLabel(), fontSize = 14.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
        Switch(muted, onCheckedChange = null, enabled = enabled && !busy)
    }
    if (asking) MuteChoices({ asking = false }) { until ->
        asking = false
        change { MuteTimes.mute(chat, until) }
    }
}
