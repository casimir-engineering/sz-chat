package org.telegram.friends

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.shenzhen.friends.plugin.FriendsException
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.conflate
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import org.json.JSONObject
import java.io.File

/** Somebody in a chat, with the name and picture shown where they were tapped. [chat] is a conversation, or "group:" and a group. */
internal data class PersonRef(val chat: String, val member: String, val name: String, val avatar: JSONObject?)

/** Opens somebody's profile from wherever they are named. */
internal val LocalShowPerson = compositionLocalOf<(PersonRef) -> Unit> { {} }

private val withoutProfile = setOf("unknown_command", "unavailable", "not_found")

internal class PersonProfile(private val chat: String, private val member: String?) {
    var facts by mutableStateOf<JSONObject?>(null)
        private set
    var failed by mutableStateOf(false)
        private set

    private var asked = 0
    private var shown = 0

    /** Quietly: what is on screen stays if it fails. */
    suspend fun load(quietly: Boolean = false) {
        val turn = ++asked
        if (!quietly) failed = false
        try {
            val answer = FriendsHost.call("person", JSONObject().put("conversation_id", chat).putOpt("member_id", member))
            // A slower answer to an earlier question never replaces a newer one.
            if (turn > shown) {
                shown = turn
                facts = answer
                failed = false
            }
        } catch (late: kotlinx.coroutines.TimeoutCancellationException) { if (!quietly && shown < turn) failed = true }
        catch (cancel: CancellationException) { throw cancel }
        // Nothing more is known about them. The name and picture are already there.
        catch (none: FriendsException) { if (!quietly && shown < turn) failed = none.code !in withoutProfile }
        catch (_: Exception) { if (!quietly && shown < turn) failed = true }
    }
}

@Composable
internal fun rememberProfile(chat: String, member: String?, wanted: Boolean): PersonProfile {
    val profile = remember(chat, member) { PersonProfile(chat, member) }
    LaunchedEffect(profile, wanted) { if (wanted && profile.facts == null) profile.load() }
    // A better picture, or more about them, may come while they are on screen.
    LaunchedEffect(profile, wanted) {
        if (wanted && isAppRef(chat)) FriendsHost.list.map { it?.opt("plugins_revision") }.distinctUntilChanged().drop(1).conflate().collect {
            profile.load(quietly = true)
            delay(250)
        }
    }
    return profile
}

/** Somebody's picture. A photo opens in full size. */
@Composable
internal fun PersonPicture(avatar: JSONObject?, name: String, size: Dp) {
    val shown = avatar ?: remember(name) { initialsAvatar(name) }
    val path = shown.string("path").takeIf { shown.string("kind") == "image" }.orEmpty()
    var open by remember(name) { mutableStateOf(false) }
    Box(Modifier.clip(CircleShape).then(if (path.isBlank()) Modifier else Modifier.clickable(onClickLabel = "Show picture") { open = true })) {
        FriendsAvatar(shown, size)
    }
    if (open && path.isNotBlank()) PrivateImageViewer(File(path), name) { open = false }
}

/** What else is known about them, each with Copy. */
@Composable
internal fun PersonFacts(facts: JSONObject?) {
    val context = LocalContext.current
    val list by FriendsHost.list.collectAsState()
    // One's own ID is not shown before it is confirmed.
    val hidden = facts?.optBoolean("self") == true && !idReady(list?.optJSONObject("footer"))
    val rows = listOf("Friends ID" to "friends_id", "Username" to "username", "Phone" to "phone")
        .map { (label, field) -> label to facts?.string(field).orEmpty() }.filter { (label, value) -> value.isNotBlank() && !(hidden && label == "Friends ID") }
    if (rows.isNotEmpty()) ContactSection {
        for ((label, value) in rows) ContactRow(value, label, trailing = "Copy", clickLabel = "Copy") { copyPrivateText(context, label, value) }
    }
}

@Composable
internal fun PersonScreen(person: PersonRef, ready: Boolean, back: () -> Unit, message: (String) -> Unit) {
    val profile = rememberProfile(person.chat, person.member, ready)
    val facts = profile.facts
    val scope = rememberCoroutineScope()
    var busy by remember { mutableStateOf(false) }
    var said by remember { mutableStateOf<String?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    val colors = MaterialTheme.colorScheme
    // Somebody in a linked app without a chat yet: the app is asked for one, and then it opens.
    val list by FriendsHost.list.collectAsState()
    val change = list?.opt("plugins_revision")
    var starting by remember { mutableStateOf(false) }
    LaunchedEffect(change) { if (facts != null && person.chat.endsWith(":contacts")) profile.load() }
    LaunchedEffect(facts) {
        val chat = facts?.string("conversation_id").orEmpty()
        if (starting && chat.isNotBlank()) message(chat)
        else if (facts?.optBoolean("starting") != true) starting = false
    }
    val name = facts?.string("name").orEmpty().ifBlank { person.name }
    Column(Modifier.fillMaxSize()) {
        Header("Contact info", back = back)
        Column(Modifier.fillMaxWidth().weight(1f).verticalScroll(rememberScrollState()).padding(bottom = 20.dp)) {
            Column(Modifier.fillMaxWidth().padding(horizontal = 24.dp, vertical = 28.dp),
                Arrangement.spacedBy(8.dp), Alignment.CenterHorizontally) {
                PersonPicture(facts?.optJSONObject("avatar") ?: person.avatar, name, 132.dp)
                Text(name, fontSize = 26.sp, lineHeight = 32.sp, fontWeight = FontWeight.SemiBold, textAlign = TextAlign.Center)
                facts?.string("group_name")?.takeIf { it.isNotBlank() }?.let {
                    Text("In this group: $it", color = colors.onSurfaceVariant, fontSize = 14.sp, textAlign = TextAlign.Center)
                }
                val chat = facts?.string("conversation_id").orEmpty()
                val id = facts?.string("friends_id").orEmpty()
                val self = facts?.optBoolean("self") == true
                when {
                    facts == null || self || facts.optBoolean("blocked") -> Unit
                    chat.isNotBlank() -> TextButton({ message(chat) }) { Text("Message") }
                    starting || facts.optBoolean("starting") -> Text("Opening the chat…",
                        Modifier.semantics { liveRegion = LiveRegionMode.Polite }, color = colors.onSurfaceVariant, textAlign = TextAlign.Center)
                    facts.optBoolean("can_start") -> TextButton(enabled = ready && !busy, onClick = {
                        busy = true
                        error = null
                        scope.launch {
                            try {
                                val there = FriendsHost.call("start_chat", JSONObject().put("conversation_id", person.chat).put("member_id", person.member))
                                    .string("conversation_id")
                                if (there.isNotBlank()) message(there) else {
                                    starting = true
                                    profile.load()
                                }
                            } catch (late: kotlinx.coroutines.TimeoutCancellationException) { error = "Couldn’t open the chat. Try again." }
                            catch (cancel: CancellationException) { throw cancel }
                            catch (_: Exception) { error = "Couldn’t open the chat. Try again." }
                            finally { busy = false }
                        }
                    }) { Text("Message") }
                    facts.optBoolean("requested") || said != null -> Text(said ?: "Friend request sent",
                        Modifier.semantics { liveRegion = LiveRegionMode.Polite }, color = colors.onSurfaceVariant, textAlign = TextAlign.Center)
                    id.isNotBlank() -> TextButton(enabled = ready && !busy, onClick = {
                        busy = true
                        error = null
                        scope.launch {
                            try { said = FriendsHost.call("add_by_id", JSONObject().put("friends_id", id)).string("message").ifBlank { "Friend request sent" } }
                            catch (late: kotlinx.coroutines.TimeoutCancellationException) { error = "Couldn’t send the request. Try again." }
                            catch (cancel: CancellationException) { throw cancel }
                            catch (_: Exception) { error = "Couldn’t send the request. Try again." }
                            finally { busy = false }
                        }
                    }) { Text("Add friend") }
                }
                (error ?: facts?.string("error")?.takeIf { it.isNotBlank() })?.let { Text(it, Modifier.semantics { liveRegion = LiveRegionMode.Polite }, color = colors.error, textAlign = TextAlign.Center) }
            }
            Column(Modifier.padding(horizontal = 16.dp)) {
                PersonFacts(facts)
                if (profile.failed) {
                    Text("Couldn’t load this profile.", Modifier.padding(horizontal = 8.dp), color = colors.error)
                    TextButton({ scope.launch { profile.load() } }) { Text("Try again") }
                }
            }
        }
    }
}
