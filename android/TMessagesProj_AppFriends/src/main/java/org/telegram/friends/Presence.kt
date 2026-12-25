package org.telegram.friends

import android.content.Context
import android.os.SystemClock
import android.widget.Toast
import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.*
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.launch
import org.json.JSONObject

// What friends see of each other: who is writing, who is here and when they last were, and who has read what.
// The ticks of a message are in MessageTime.kt, those of the list in ChatRow.kt.

private const val PRESENCE = "chats.presence"

/** What a chat or its row says of the friend now, or null. */
private fun presence(chat: JSONObject?) = chat?.optJSONObject("presence")?.takeIf { it.string("label").isNotBlank() }

/** "typing…" for the list, only while it is so. */
internal fun typingLabel(row: JSONObject): String? = presence(row)?.takeIf { it.string("typing").isNotEmpty() }?.string("label")

/** When a friend who isn't here now last was, for a page with room for it: "last seen today at 14:02". */
internal fun lastSeen(row: JSONObject?): String? = presence(row)?.takeIf { it.string("typing").isEmpty() && !it.optBoolean("online") }?.string("label")

// Words for a friend who simply isn't there. Any others say why they can't be reached, and stay.
private val away = setOf("Not connected right now", "Not nearby right now")

/** What stands under the name in place of the words about the connection, or null where those stay. */
internal fun presenceLine(chat: JSONObject?, route: JSONObject?): JSONObject? =
    presence(chat)?.takeIf { it.string("typing").isNotEmpty() || it.optBoolean("online") || route?.string("kind") != "offline" || route.string("label") in away }

@Composable
internal fun RowScope.PresenceLine(line: JSONObject) {
    val typing = line.string("typing").isNotEmpty()
    val color = if (typing || line.optBoolean("online")) Tones.barStatus.now else Tones.barSubtitle.now
    if (typing) TypingDots(color)
    Text(line.string("short").ifBlank { line.string("label") }, Modifier.weight(1f, fill = false), color = color, fontSize = 13.sp,
        maxLines = 1, overflow = TextOverflow.Ellipsis)
}

/** Three dots that swell one after the other, as in Telegram's TypingDotsDrawable. */
@Composable
internal fun TypingDots(color: Color, modifier: Modifier = Modifier) {
    val time by rememberInfiniteTransition(label = "Typing").animateFloat(0f, DOTS_MS.toFloat(),
        infiniteRepeatable(tween(DOTS_MS, easing = LinearEasing)), label = "Dots")
    Canvas(modifier.size(18.dp, 9.dp)) {
        for (dot in 0..2) {
            val at = time - dot * 150
            val swell = when {
                at < 0 || at >= 640 -> 0f
                at < 320 -> eased(at / 320)
                else -> 1 - eased((at - 320) / 320)
            }
            drawCircle(color, (1.33f + swell).dp.toPx(), Offset((3 + 6 * dot).dp.toPx(), center.y))
        }
    }
}

private const val DOTS_MS = 940 + 800
private fun eased(part: Float) = 1 - (1 - part) * (1 - part)

private val choices = listOf("read", "typing", "last_seen")

// Whose answer is on its way, so that the question doesn't show again for a moment.
private var answered by mutableStateOf("")

private fun account() = FriendsHost.list.value?.optJSONObject("footer")?.string("friends_id").orEmpty()

private fun share(context: Context, values: JSONObject) {
    val app = context.applicationContext
    answered = account()
    FriendsHost.scope.launch(Dispatchers.Main) {
        val saved = try { FriendsHost.call("set_privacy", values); true }
            catch (_: TimeoutCancellationException) { false }
            catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { false }
        if (!saved) {
            answered = ""
            Toast.makeText(app, "Couldn’t save what friends can see. Try again.", Toast.LENGTH_SHORT).show()
        }
    }
}

/** The question to show over the list of chats now, or null. */
internal fun presenceQuestion(list: JSONObject?): JSONObject? = list?.optJSONObject("privacy_question")
    ?.takeIf { answered.isEmpty() || answered != list.optJSONObject("footer")?.string("friends_id") }

/** Asked over the list until it is answered. Until then friends see nothing of it, and going past it is no answer. */
@Composable
internal fun PresenceQuestion(question: JSONObject, choose: () -> Unit) {
    val context = LocalContext.current
    fun answer(all: Boolean) = share(context, JSONObject().apply { choices.forEach { put(it, all) } })
    Card(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 8.dp)) {
        Column(Modifier.padding(start = 16.dp, end = 8.dp, top = 14.dp, bottom = 4.dp)) {
            Text(question.string("text"), Modifier.padding(end = 8.dp), fontSize = 16.sp)
            Row(Modifier.align(Alignment.End)) {
                TextButton({ answer(false) }) { Text(question.string("not_now")) }
                TextButton(choose) { Text(question.string("choose")) }
                TextButton({ answer(true) }) { Text(question.string("allow")) }
            }
        }
    }
}

/** The three switches. As long as the person hasn't answered, all are off, and only what they switch on is shared. */
@Composable
internal fun PresenceSettings(settings: JSONObject?, shown: Boolean, back: () -> Unit) {
    val context = LocalContext.current
    // While the page leaves the screen it still looks as it did.
    val before = remember { arrayOfNulls<JSONObject>(1) }
    val data = settings?.optJSONObject("privacy")?.also { before[0] = it } ?: before[0]
    val asked = data?.optBoolean("asked") == true
    val chosen = remember { mutableStateMapOf<String, Boolean>() }
    fun on(choice: String) = data?.optJSONObject(choice)?.optBoolean("on") == true
    // The first switch touched is an answer already: the page can also close by itself, for a message that is opened.
    fun answer() = share(context, JSONObject().apply { choices.forEach { put(it, chosen[it] == true) } })
    val leave = {
        if (data != null && !asked) answer()
        back()
    }
    BackHandler(shown, leave)
    SettingsPage(data?.string("label").orEmpty().ifBlank { "What friends can see" }, leave) {
        if (data != null) {
            SettingsCard {
                choices.forEachIndexed { place, choice ->
                    val one = data.optJSONObject(choice) ?: return@forEachIndexed
                    if (place > 0) SettingsLine()
                    SettingsSwitch(one.string("label"), if (asked) on(choice) else chosen[choice] == true, note = one.string("note")) {
                        if (asked) share(context, JSONObject().put(choice, it))
                        else { chosen[choice] = it; answer() }
                    }
                }
            }
            data.string("note").takeIf { it.isNotBlank() }?.let { SettingsNote(it) }
        }
    }
}

/** Tells the friend that the person writes or records here, as long as they do. The library knows whether that may be told. */
@Composable
internal fun TellTyping(chat: String, draft: State<Draft>, voice: VoiceInput) {
    if (!FriendsHost.agreed(PRESENCE)) return
    LaunchedEffect(chat, draft, voice) {
        var said = "none"
        var at = 0L
        fun say(what: String) {
            if (what == said && (what == "none" || SystemClock.elapsedRealtime() - at < AGAIN_MS)) return
            said = what
            at = SystemClock.elapsedRealtime()
            // Begun here and now, so that they leave in this order.
            FriendsHost.scope.launch(start = CoroutineStart.UNDISPATCHED) {
                runCatching { FriendsHost.call("set_typing", JSONObject().put("conversation_id", chat).put("what", what)) }
            }
        }
        try {
            coroutineScope {
                launch {
                    snapshotFlow { voice.mode != VoiceInput.Mode.REST }.collectLatest { records ->
                        if (!records) { if (said == "voice") say("none") }
                        else while (true) { say("voice"); delay(AGAIN_MS) }
                    }
                }
                // What stood in the field already isn't being written.
                snapshotFlow { draft.value.body }.drop(1).collectLatest { text ->
                    if (voice.mode != VoiceInput.Mode.REST) return@collectLatest
                    say(if (text.isBlank()) "none" else "text")
                    delay(STOPS_MS)
                    say("none")
                }
            }
        } finally { say("none") }
    }
}

private const val AGAIN_MS = 4000L
private const val STOPS_MS = 5000L
