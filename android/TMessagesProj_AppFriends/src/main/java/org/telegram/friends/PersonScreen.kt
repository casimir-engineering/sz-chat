package org.telegram.friends

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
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

/** Somebody in a chat, with the name and picture shown where they were tapped. [chat] is a conversation, or "group:" and a group. */
internal data class PersonRef(val chat: String, val member: String, val name: String, val avatar: JSONObject?, val tagRef: String = "")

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
    GrowingPicture(photoPath(shown), name) { FriendsAvatar(shown, size) }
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
    // What a linked app says beyond that, in its own order: a region, a signature.
    val more = facts?.entries("details").orEmpty().map { it.string("label").trim() to it.string("value").trim() }
        .filter { (label, value) -> label.isNotEmpty() && value.isNotEmpty() }.take(12)
    if (rows.isNotEmpty() || more.isNotEmpty()) ContactSection {
        for ((label, value) in rows) ContactRow(value, label, trailing = "Copy", clickLabel = "Copy", leftToRight = true) { copyPrivateText(context, label, value) }
        for ((label, value) in more) ContactRow(value, label, trailing = "Copy", clickLabel = "Copy") { copyPrivateText(context, label, value) }
    }
}

@Composable
internal fun PersonScreen(person: PersonRef, ready: Boolean, back: () -> Unit, begin: Boolean = false, message: (String) -> Unit) {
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
    // [begin]: that was done just before, on the page that led here.
    var starting by remember { mutableStateOf(begin) }
    LaunchedEffect(change) { if (facts != null && person.chat.endsWith(":contacts")) profile.load() }
    LaunchedEffect(facts) {
        val chat = facts?.string("conversation_id").orEmpty()
        if (starting && chat.isNotBlank()) message(chat)
        else if (facts != null && !facts.optBoolean("starting")) starting = false
    }
    val name = facts?.string("name").orEmpty().ifBlank { person.name }
    val scroll = rememberScrollState()
    val nameEnd = with(LocalDensity.current) { (Sizes.profilePicture + 36.dp).roundToPx() }
    ProfilePage(name, remember(nameEnd) { derivedStateOf { scroll.value > nameEnd } }.value, back) {
        Column(Modifier.fillMaxWidth().weight(1f).verticalScroll(scroll).padding(bottom = 20.dp)) {
            ProfileTop(name, facts?.string("group_name")?.takeIf { it.isNotBlank() }?.let { "In this group: $it" }.orEmpty(), {
                val chat = facts?.string("conversation_id").orEmpty()
                val id = facts?.string("friends_id").orEmpty()
                val self = facts?.optBoolean("self") == true
                when {
                    // The place of the button that comes as soon as we know which one.
                    facts == null && !profile.failed -> Spacer(Modifier.height(Sizes.profileButton))
                    facts == null || self || facts.optBoolean("blocked") -> Unit
                    chat.isNotBlank() -> ProfileButton(ProfileSign.MESSAGE, "Message") { message(chat) }
                    (starting || facts.optBoolean("starting")) && !profile.failed -> Text("Opening the chat…",
                        Modifier.fillMaxWidth().semantics { liveRegion = LiveRegionMode.Polite }, color = colors.onSurfaceVariant, textAlign = TextAlign.Center)
                    // Also when nobody can say any more what became of it. Asking again starts nothing twice.
                    facts.optBoolean("can_start") || facts.optBoolean("starting") -> ProfileButton(ProfileSign.MESSAGE, "Message", ready && !busy) {
                        busy = true
                        error = null
                        scope.launch {
                            try {
                                val there = FriendsHost.call("start_chat", JSONObject().put("conversation_id", person.chat).put("member_id", person.member))
                                    .string("conversation_id")
                                if (there.isNotBlank()) message(there) else {
                                    starting = true
                                    profile.load()
                                    // No answer: the text would stay for good.
                                    if (profile.facts === facts) {
                                        starting = false
                                        error = "Couldn’t open the chat. Try again."
                                    }
                                }
                            } catch (late: kotlinx.coroutines.TimeoutCancellationException) { error = "Couldn’t open the chat. Try again." }
                            catch (cancel: CancellationException) { throw cancel }
                            catch (_: Exception) { error = "Couldn’t open the chat. Try again." }
                            finally { busy = false }
                        }
                    }
                    facts.optBoolean("requested") || said != null -> Text(said ?: "Friend request sent",
                        Modifier.fillMaxWidth().semantics { liveRegion = LiveRegionMode.Polite }, color = colors.onSurfaceVariant, textAlign = TextAlign.Center)
                    id.isNotBlank() -> ProfileButton(ProfileSign.ADD, "Add friend", ready && !busy) {
                        busy = true
                        error = null
                        scope.launch {
                            try { said = FriendsHost.call("add_by_id", JSONObject().put("friends_id", id)).string("message").ifBlank { "Friend request sent" } }
                            catch (late: kotlinx.coroutines.TimeoutCancellationException) { error = "Couldn’t send the request. Try again." }
                            catch (cancel: CancellationException) { throw cancel }
                            catch (_: Exception) { error = "Couldn’t send the request. Try again." }
                            finally { busy = false }
                        }
                    }
                    person.chat.startsWith("group:") -> Text("You can write to them once you’re friends. Ask them for their Friends ID or QR code.",
                        Modifier.fillMaxWidth(), color = colors.onSurfaceVariant, textAlign = TextAlign.Center)
                }
            }, {
                (error ?: facts?.string("error")?.takeIf { it.isNotBlank() })?.let { Text(it, Modifier.semantics { liveRegion = LiveRegionMode.Polite }, color = colors.error, textAlign = TextAlign.Center) }
            }) { PersonPicture(facts?.optJSONObject("avatar") ?: person.avatar, name, Sizes.profilePicture) }
            Column(Modifier.padding(top = Sizes.cardGap)) {
                PersonFacts(facts)
                if (facts != null && !facts.optBoolean("self")) {
                    val contactTag = facts.string("tag_ref")
                    if (person.tagRef.isBlank() || person.tagRef == contactTag) {
                        ChatTagsRow(contactTag.ifBlank { facts.string("conversation_id") }, ready, contact = contactTag.isNotBlank())
                    }
                }
                if (profile.failed) {
                    Text("Couldn’t load this profile.", Modifier.padding(horizontal = 30.dp), color = colors.error)
                    TextButton({ scope.launch { profile.load() } }, Modifier.padding(horizontal = Sizes.rowSide)) { Text("Try again") }
                }
            }
        }
    }
}
