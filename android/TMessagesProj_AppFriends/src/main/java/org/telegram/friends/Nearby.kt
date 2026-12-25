package org.telegram.friends

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.animateContentSize
import androidx.compose.animation.core.tween
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import app.shenzhen.friends.plugin.FriendsException
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.launch
import org.json.JSONObject

@Composable
internal fun NearbyContent(inbox: JSONObject, feed: NearbySession, openChat: (String) -> Unit = {},
                           top: @Composable () -> Unit = {}, open: (String) -> Unit) {
    val nearby = feed.data
    var query by remember { mutableStateOf("") }
    var answered by remember { mutableStateOf(emptySet<String>()) }
    var error by remember { mutableStateOf<String?>(null) }
    val pending = remember { mutableStateMapOf<String, String>() }
    val cards = remember { mutableStateMapOf<String, JSONObject>() }
    var accepted by remember { mutableStateOf(emptySet<String>()) }
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val people = remember(nearby, inbox, answered) { nearbyPeople(inbox, nearby, answered) }
    LaunchedEffect(people) {
        // An answer can arrive after the other person stops advertising.
        val contacts = people.filter { it.request || it.id in answered && it.state == NearbyState.Chat }.map { it.id }.toSet()
        if (contacts != answered) answered = contacts
    }
    val shown = remember(people, query) { people.filter { found(query, it.name) } }
    val requests = people.filter { it.request }
    val others = shown.filterNot { it.request }
    fun run(person: NearbyPerson?, action: String, settings: String = "") {
        val key = person?.key ?: "control"
        if (key in pending) return
        error = null
        pending[key] = action
        scope.launch {
            try {
                feed.act(person, action, settings)
                if (person != null && action in setOf("accept_request", "decline_request")) MessageNotifications.withdraw(context, person.id)
                if (person != null && action == "accept_request") {
                    if (person.app != null) accepted += person.id else answered += person.id
                }
            } catch (_: TimeoutCancellationException) {
                error = "No response. Try again."
            } catch (cancel: CancellationException) { throw cancel }
            catch (e: Exception) {
                error = when ((e as? FriendsException)?.code) {
                    "stale", "not_found", "already_friends", "blocked" -> "This request is no longer available."
                    else -> "Couldn’t complete that action. Try again."
                }
            } finally { pending.remove(key) }
        }
    }
    // What the app says about each request, and the chat to open once one is accepted here.
    for (id in people.filter { it.app != null }.map { it.id }.toSet() + accepted) key(id) {
        LaunchedEffect(feed) {
            try {
                feed.appRequest(id) { view ->
                    cards[id] = view.optJSONObject("request") ?: JSONObject()
                    val chat = view.string("open_conversation_id")
                    if (chat.isNotBlank() && id in accepted) { accepted -= id; openChat(chat) }
                }
            } catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { accepted -= id }
        }
    }
    val controls: (JSONObject) -> Unit = { run(null, it.string("action"), it.string("settings_target")) }
    Column(Modifier.fillMaxSize()) {
        error?.let { message ->
            Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(message, Modifier.weight(1f).semantics { liveRegion = LiveRegionMode.Polite },
                    color = MaterialTheme.colorScheme.error)
                TextButton({ error = null }) { Text("Dismiss") }
            }
        }
        LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 24.dp)) {
            if (requests.isNotEmpty()) item("requests") { Section("Friend requests") }
            items(requests, key = { it.key }) { person ->
                PersonRow(person, feed, person.key !in pending, { run(person, it) }, open,
                    Modifier.animateItem(fadeInSpec = tween(115), placementSpec = tween(175), fadeOutSpec = tween(80)), cards[person.id])
            }
            item("top") { top() }
            item("discovery") {
                if (feed.failure) TextButton(feed::retry, Modifier.padding(horizontal = 12.dp)) { Text("Look for people nearby again") }
                if (nearby != null) DiscoveryControls(nearby, "control" !in pending, controls)
            }
            item("search") { ListSearch(query, people.size - requests.size, Modifier.padding(12.dp), "Search people") { query = it } }
            if (others.isNotEmpty()) item("nearby") {
                Section(if (others.any { it.id in answered && it.found == null }) "People" else "People nearby",
                    nearby?.optJSONObject("status")?.string("label").orEmpty())
            }
            items(others, key = { it.key }) { person ->
                PersonRow(person, feed, person.key !in pending, { run(person, it) }, open,
                    Modifier.animateItem(fadeInSpec = tween(115), placementSpec = tween(175), fadeOutSpec = tween(80)))
            }
            if (others.isEmpty() && query.isNotBlank()) item { NothingFound(Modifier.padding(horizontal = 18.dp)) }
            else if (others.isEmpty()) nearby?.optJSONObject("empty")?.let { empty ->
                item("empty") {
                    Column(Modifier.fillMaxWidth().padding(horizontal = 18.dp, vertical = 20.dp)) {
                        Text(empty.string("title"), fontWeight = FontWeight.SemiBold)
                        if (empty.string("body").isNotBlank()) Quiet(empty.string("body"))
                    }
                }
            }
        }
    }
}

@Composable
private fun nearbyButtonColors() = ButtonDefaults.buttonColors(containerColor = nearbyInk(),
    contentColor = if (LocalAppearance.current.dark) androidx.compose.ui.graphics.Color(0xFF092039)
        else androidx.compose.ui.graphics.Color.White)

@Composable
private fun Quiet(text: String, modifier: Modifier = Modifier) {
    Text(text, modifier, fontSize = 14.sp, lineHeight = 19.sp, color = MaterialTheme.colorScheme.onSurface.copy(alpha = .76f))
}

@Composable
private fun Section(title: String, status: String = "") {
    Row(Modifier.fillMaxWidth().padding(start = 18.dp, end = 18.dp, top = 14.dp, bottom = 4.dp),
        verticalAlignment = Alignment.CenterVertically) {
        Text(title, Modifier.weight(1f).semantics { heading() }, fontWeight = FontWeight.SemiBold,
            color = nearbyInk(), fontSize = 15.sp)
        if (status.isNotBlank()) Quiet(status)
    }
}

@Composable
private fun DiscoveryControls(data: JSONObject, enabled: Boolean, perform: (JSONObject) -> Unit) {
    val visibility = data.optJSONObject("visibility")
    val visible = visibility?.string("state") == "visible"
    val action = visibility?.optJSONObject("action")
    Column(Modifier.fillMaxWidth().animateContentSize(tween(160))) {
        if (action != null && nearbyAction(data, action.string("action"))) {
            Surface(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 8.dp),
                shape = MaterialTheme.shapes.large,
                color = MaterialTheme.colorScheme.primary.copy(alpha = .08f).compositeOver(MaterialTheme.colorScheme.surface),
                contentColor = MaterialTheme.colorScheme.onSurface) {
                Column(Modifier.padding(horizontal = 15.dp, vertical = 10.dp)) {
                    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                        Column(Modifier.weight(1f).padding(end = 6.dp)) {
                            Text(if (visible) "Visible nearby" else "Profile visibility", fontWeight = FontWeight.SemiBold)
                            if (visible) Quiet(visibility.string("remaining_label"), Modifier.clearAndSetSemantics {
                                contentDescription = visibility.string("remaining_accessibility_label")
                                    .ifBlank { visibility.string("remaining_label") }
                            })
                        }
                        Button({ perform(action) }, enabled = enabled, colors = nearbyButtonColors()) {
                            Text(if (visible) "Stop" else "Show for 5 min")
                        }
                    }
                    Quiet(if (visible) "People nearby can see your name and photo."
                        else "People nearby will see your name and photo.", Modifier.padding(top = 4.dp))
                }
            }
        } else if (visibility?.string("body")?.isNotBlank() == true) Quiet(visibility.string("body"), Modifier.padding(16.dp))
        val methods = data.entries("methods").filter { it.string("state") == "working" }
        if (methods.isNotEmpty()) Quiet(methods.joinToString(" · ") { it.string("label") },
            Modifier.padding(horizontal = 18.dp, vertical = 4.dp))
        for (key in listOf("alert", "note")) data.optJSONObject(key)?.let { note ->
            Column(Modifier.fillMaxWidth().padding(horizontal = 18.dp, vertical = 8.dp)) {
                if (note.string("title").isNotBlank()) Text(note.string("title"), fontWeight = FontWeight.SemiBold)
                Quiet(note.string("body").ifBlank { note.string("text") })
                note.optJSONObject("action")?.takeIf { nearbyAction(data, it.string("action"), it.string("settings_target")) }?.let {
                    TextButton({ perform(it) }, enabled = enabled) { Text(it.string("label")) }
                }
            }
        }
        HorizontalDivider(Modifier.padding(top = 6.dp))
    }
}

@Composable
private fun PersonRow(person: NearbyPerson, feed: NearbySession, enabled: Boolean,
                      act: (String) -> Unit, open: (String) -> Unit, modifier: Modifier, card: JSONObject? = null) {
    val name = person.name
    val chat = person.state == NearbyState.Chat
    var expanded by remember(person.key, person.state, person.unconfirmed) { mutableStateOf(false) }
    val details = if (person.app != null) Modifier else if (person.request) Modifier.clickable(onClickLabel = "Compare codes") { expanded = !expanded }
        else if (chat) Modifier.clickable(onClickLabel = "Open chat") { open(person.id) } else Modifier
    Column(modifier.fillMaxWidth().animateContentSize(tween(155))) {
        Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically) {
            Row(Modifier.weight(1f).then(details), verticalAlignment = Alignment.CenterVertically) {
                ChatAvatar(remember(person) { JSONObject().put("avatar", person.avatar ?: initialsAvatar(name)).put("app", person.app) }, 45.dp)
                Column(Modifier.weight(1f).padding(horizontal = 12.dp)) {
                    Text(name, fontWeight = FontWeight.SemiBold, maxLines = 2, overflow = TextOverflow.Ellipsis)
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(5.dp)) {
                        connection(null, person.found)?.let { RouteIndicator(it) }
                        if (person.subtitle != card?.string("error")) Quiet(person.subtitle)
                    }
                }
            }
            when (person.state) {
                NearbyState.Invite -> Button({ act("send_request") }, enabled = enabled,
                    colors = nearbyButtonColors(),
                    modifier = Modifier.semantics { contentDescription = "Invite $name" }) { Text("Invite") }
                NearbyState.Chat -> FilledTonalButton({ open(person.id) },
                    colors = ButtonDefaults.filledTonalButtonColors(contentColor = nearbyInk()),
                    modifier = Modifier.semantics { contentDescription = "Chat with $name" }) { Text("Chat") }
                NearbyState.Incoming -> if (person.app == null) TextButton({ expanded = !expanded },
                    colors = ButtonDefaults.textButtonColors(contentColor = nearbyInk())) {
                    Text(if (expanded) "Hide code" else "Compare")
                }
                else -> Unit
            }
        }
        if (person.request) {
            if (person.unconfirmed) Text("Unverified ID. Accept only if both codes match.",
                Modifier.padding(horizontal = 18.dp), color = MaterialTheme.colorScheme.error, fontSize = 14.sp)
            for (line in listOf("text", "error")) card?.string(line)?.takeIf { it.isNotBlank() }?.let {
                Text(it, Modifier.padding(start = 73.dp, end = 16.dp, bottom = 8.dp), fontSize = 15.sp,
                    color = if (line == "error") MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurface)
            }
            if (card?.optBoolean("busy") == true) LinearProgressIndicator(Modifier.fillMaxWidth().padding(start = 73.dp, end = 16.dp, bottom = 10.dp))
            AnimatedVisibility(expanded) { CodeDetails(person, feed) }
            if (person.state == NearbyState.Pending) {
                Row(Modifier.fillMaxWidth().padding(start = 73.dp, end = 16.dp, bottom = 8.dp),
                    horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    OutlinedButton({ act("cancel_request") }, enabled = enabled,
                        modifier = Modifier.weight(1f).semantics { contentDescription = "Withdraw request to $name" },
                        contentPadding = PaddingValues(horizontal = 8.dp), colors = ButtonDefaults.outlinedButtonColors(contentColor = nearbyInk())) {
                        Text("Withdraw")
                    }
                    FilledTonalButton({ expanded = !expanded }, Modifier.weight(1f),
                        contentPadding = PaddingValues(horizontal = 8.dp),
                        colors = ButtonDefaults.filledTonalButtonColors(contentColor = nearbyInk())) {
                        Text(if (expanded) "Hide code" else "Compare")
                    }
                }
            } else if (person.state == NearbyState.Incoming) {
                Row(Modifier.fillMaxWidth().padding(start = 73.dp, end = 16.dp, bottom = 8.dp),
                    horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    if ("decline_request" in person.offers) OutlinedButton({ act("decline_request") },
                        Modifier.weight(1f).semantics { contentDescription = "Decline $name" }, enabled = enabled) { Text("Decline") }
                    if ("accept_request" in person.offers) Button({ act("accept_request") },
                        Modifier.weight(1f).semantics { contentDescription = "Accept $name" }, enabled = enabled,
                        colors = nearbyButtonColors()) { Text("Accept") }
                }
            }
        }
        HorizontalDivider(Modifier.padding(start = 73.dp))
    }
}

@Composable
private fun CodeDetails(person: NearbyPerson, feed: NearbySession) {
    val lifecycle = LocalLifecycleOwner.current
    var request by remember(person.key) { mutableStateOf<JSONObject?>(null) }
    var failure by remember(person.key) { mutableStateOf(false) }
    LaunchedEffect(person.key, person.state, lifecycle) {
        lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) {
            try { feed.requestCard(person) { request = it } }
            catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { failure = true }
            finally { request = null }
        }
    }
    Column(Modifier.padding(start = 73.dp, end = 16.dp, bottom = 10.dp)) {
        val card = request
        if (failure) Quiet("Code unavailable")
        if (card != null) {
            val code = card.string("comparison_code")
            if (code.isNotBlank()) Text(code, Modifier.clearAndSetSemantics {
                contentDescription = card.string("comparison_code_accessibility_label").ifBlank { code }
            }, fontWeight = FontWeight.SemiBold, letterSpacing = 2.sp, fontSize = 22.sp, style = LocalTextStyle.current.leftToRight())
            Quiet(card.string("code_prompt"))
        }
    }
}
