package org.telegram.friends

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import org.json.JSONObject

internal fun peopleLabel(count: Int) = if (count == 1) "1 member" else "$count members"

/**
 * Says that more people belong to a group than are listed yet. In a large one the two numbers may never quite meet:
 * nothing is said when only a few percent are missing.
 */
internal fun membersSoFar(listed: Int, withSelf: Boolean, count: Int): String? {
    val missing = count - listed - if (withSelf) 0 else 1
    return if (missing <= 0 || missing * 20 <= count) null
        else if (listed == 0) "The $count members aren’t listed yet" else "$listed of $count members so far"
}

/** Everyone in a chat, read page by page. */
internal class ChatMembers(private val id: String) {
    var people by mutableStateOf<List<JSONObject>>(emptyList())
        private set
    var more by mutableStateOf(true)
        private set
    var loading by mutableStateOf(false)
        private set
    var failed by mutableStateOf(false)
        private set

    // People may be added while the pages are read, and somebody on a page before then comes once more on the next.
    private var read = 0

    suspend fun load() {
        if (loading || !more) return
        loading = true
        failed = false
        try {
            val page = FriendsHost.call("conversation_members", JSONObject().put("conversation_id", id).put("offset", read))
            val next = page.entries("members")
            read += next.size
            people = (people + next).distinctBy { it.string("id") }
            more = page.optBoolean("more") && next.isNotEmpty()
        } catch (cancel: CancellationException) { throw cancel }
        catch (_: Exception) { failed = true }
        finally { loading = false }
    }

    /** More people may be known by now. What is listed stays until the new list is there. */
    suspend fun refresh() {
        if (loading || more) return
        loading = true
        try {
            val next = mutableListOf<JSONObject>()
            var left = true
            while (left && next.size <= people.size) {
                val page = FriendsHost.call("conversation_members", JSONObject().put("conversation_id", id).put("offset", next.size))
                val found = page.entries("members")
                next += found
                left = page.optBoolean("more") && found.isNotEmpty()
            }
            read = next.size
            people = next.distinctBy { it.string("id") }
            more = left
        } catch (cancel: CancellationException) { throw cancel }
        catch (_: Exception) { /* The next change tries again. */ }
        finally { loading = false }
    }
}

/** The page behind the title of a channel, or of a chat or group from a linked app. */
@Composable
internal fun ChatInfo(id: String, row: JSONObject?, ready: Boolean, back: () -> Unit, message: () -> Unit, deleted: () -> Unit) {
    var view by remember(id) { mutableStateOf<JSONObject?>(null) }
    LaunchedEffect(id, ready) {
        if (ready) try { watchChat(id, null) { _, data -> view = data } }
        catch (cancel: CancellationException) { throw cancel }
        catch (_: Exception) { /* The row still names the chat. */ }
    }
    val header = view?.optJSONObject("header")
    val facts = view ?: row ?: JSONObject()
    val title = header?.string("title").orEmpty().ifBlank { row?.string("title").orEmpty() }
    val group = facts.optBoolean("group")
    val count = view?.optInt("member_count") ?: 0
    val listed = group && view?.optJSONArray("features")?.let { "members" in view!!.strings("features") } == true
    val profile = rememberProfile(id, null, ready && (view != null || row != null) && !group)
    val showPerson = LocalShowPerson.current
    val members = remember(id) { ChatMembers(id) }
    LaunchedEffect(members, listed) { if (listed && members.people.isEmpty()) members.load() }
    val soFar = if (!listed || members.more) null else membersSoFar(members.people.size, members.people.any { it.optBoolean("self") }, count)
    // A new view comes with every change in the chat.
    LaunchedEffect(members, view) {
        if (soFar != null) {
            kotlinx.coroutines.delay(500)
            members.refresh()
        }
    }
    var filter by remember(id) { mutableStateOf("") }
    val people = remember(members.people, filter) {
        members.people.filter { found(filter, if (it.optBoolean("self")) "You" else it.string("name").ifBlank { "Member" }) }
    }
    // Who searches should find everyone, not only those already shown.
    LaunchedEffect(members, filter.isNotBlank()) {
        while (filter.isNotBlank() && members.more && !members.failed) if (members.loading) kotlinx.coroutines.delay(100) else members.load()
    }
    val scope = rememberCoroutineScope()
    var busy by remember(id) { mutableStateOf(false) }
    var error by remember(id) { mutableStateOf<String?>(null) }
    var deleting by remember(id) { mutableStateOf(false) }
    val channel = isChannelRef(id)
    fun run(kind: String, fields: JSONObject, failure: String, done: () -> Unit = {}) {
        if (busy || !ready) return
        busy = true
        error = null
        scope.launch {
            try { FriendsHost.call(kind, fields.put("conversation_id", id)); done() }
            catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { error = failure }
            finally { busy = false }
        }
    }
    val colors = MaterialTheme.colorScheme
    Column(Modifier.fillMaxSize()) {
        Header(if (channel) "Channel info" else if (group) "Group info" else "Contact info", back = back)
        LazyColumn(Modifier.fillMaxWidth().weight(1f)) {
            item {
                Column(Modifier.fillMaxWidth().padding(horizontal = 24.dp, vertical = 28.dp),
                    Arrangement.spacedBy(8.dp), Alignment.CenterHorizontally) {
                    val face = JSONObject().put("group", group).put("app", facts.optJSONObject("app"))
                        .put("avatar", header?.optJSONObject("avatar") ?: row?.optJSONObject("avatar") ?: initialsAvatar(title))
                    // In a chat of two it is that person's profile.
                    if (channel) ChannelAvatar(132.dp)
                    else if (group) GrowingPicture(photoPath(face.optJSONObject("avatar")), title, sign = { AppBadge(face, 88.dp) }) {
                        ChatAvatar(face, 88.dp, badge = false)
                    }
                    else PersonPicture(profile.facts?.optJSONObject("avatar") ?: face.optJSONObject("avatar"), title, 132.dp)
                    Text(title, fontSize = 26.sp, lineHeight = 32.sp, fontWeight = FontWeight.SemiBold, textAlign = TextAlign.Center)
                    if (group && count > 0) Text(peopleLabel(count).asLabel(), color = colors.onSurfaceVariant, fontSize = 14.sp)
                    TextButton(onClick = message) { Text("Message") }
                }
            }
            item {
                Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp), Arrangement.spacedBy(12.dp)) {
                    error?.let { Text(it, Modifier.padding(horizontal = 8.dp), color = colors.error) }
                    if (!group) PersonFacts(profile.facts)
                    if (ready) SharedMediaRow(id, title)
                    ContactSection {
                        MuteSwitch(id, facts.optBoolean("muted"), ready && !busy) { error = it }
                    }
                    view?.optJSONObject("translate")?.takeIf { canTranslateChats() }?.let { ContactSection {
                        TranslateChat(id, it, Modifier.padding(horizontal = 16.dp, vertical = 12.dp))
                    } }
                    ContactSection {
                        ContactRow(if (channel) "Remove from chats" else "Delete chat", tint = colors.error, enabled = ready && !busy) {
                            if (channel || !canDeleteChats()) deleting = true
                            else deleteChats(listOf(JSONObject().put("conversation_id", id).put("title", title).put("group", group)), deleted)
                        }
                    }
                }
            }
            if (listed) {
                item {
                    Text("Members", Modifier.padding(start = 24.dp, top = 22.dp, bottom = 6.dp), color = colors.primary,
                        fontWeight = FontWeight.Medium)
                    soFar?.let { Text(it.asLabel(), Modifier.padding(start = 24.dp, end = 24.dp, bottom = 6.dp), color = colors.onSurfaceVariant, fontSize = 14.sp) }
                    ListSearch(filter, members.people.size, Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
                        "Search members") { filter = it }
                    if (people.isEmpty() && members.people.isNotEmpty() && !members.loading && !members.more)
                        NothingFound(Modifier.padding(horizontal = 24.dp))
                }
                items(people, key = { it.string("id") }) { person ->
                    val name = if (person.optBoolean("self")) "You" else person.string("name").ifBlank { "Member" }
                    Row(Modifier.fillMaxWidth().clickable(onClickLabel = "Show profile") {
                        showPerson(PersonRef(id, person.string("id"), name, person.optJSONObject("avatar")))
                    }.padding(horizontal = 24.dp, vertical = 7.dp), verticalAlignment = Alignment.CenterVertically) {
                        FriendsAvatar(person.optJSONObject("avatar") ?: remember(name) { initialsAvatar(name) }, 40.dp)
                        Text(name, Modifier.padding(start = 12.dp), fontWeight = FontWeight.Medium, maxLines = 2,
                            overflow = TextOverflow.Ellipsis)
                    }
                }
                if (members.more || members.failed) item {
                    TextButton({ scope.launch { members.load() } }, Modifier.padding(horizontal = 12.dp), enabled = !members.loading) {
                        Text(when { members.loading -> "Loading members…"; members.failed -> "Try again"; else -> "Show more" })
                    }
                }
            }
            item { Spacer(Modifier.height(20.dp)) }
        }
    }
    if (deleting && channel) LeaveChannel(title, { deleting = false }) {
        deleting = false
        busy = true
        error = null
        scope.launch {
            try { ChannelStore().remove(id); deleted() }
            catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { error = "Couldn’t remove it. Please try again." }
            finally { busy = false }
        }
    }
    else if (deleting) AlertDialog(onDismissRequest = { deleting = false }, title = { Text("Delete this chat?") },
        text = { Text("Its messages will be deleted here. The chat comes back when someone writes in it again.") },
        dismissButton = { TextButton({ deleting = false }) { Text("Cancel") } },
        confirmButton = { TextButton({
            deleting = false
            run("delete_history", JSONObject(), "Couldn’t delete this chat. Try again.", deleted)
        }) { Text("Delete", color = colors.error) } })
}
