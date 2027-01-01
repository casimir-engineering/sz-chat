package org.telegram.friends

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import org.json.JSONArray
import org.json.JSONObject

@Composable
internal fun GroupRoster(data: JSONObject, feed: GroupSession, heading: String, modifier: Modifier = Modifier.heightIn(max = 460.dp),
                        list: LazyListState = rememberLazyListState(), above: (@Composable () -> Unit)? = null) {
    val showPerson = LocalShowPerson.current
    val inbox by FriendsHost.list.collectAsState()
    val contacts = remember(inbox) { inbox?.entries("rows")?.associateBy { it.string("conversation_id") }.orEmpty() }
    // Where people can be mentioned, everybody sees those who are in the group, or at least those the library knows of.
    val named = distributed(data) && !data.optBoolean("is_creator") && groupMentions(data)
    val guest = distributed(data) && !data.optBoolean("is_creator") && !named
    val first = remember(data) { firstGroupMembers(data) }
    var changes by remember(feed) { mutableIntStateOf(0) }
    var removing by remember(feed) { mutableStateOf<JSONObject?>(null) }
    removing?.let { member ->
        AskFirst(member.getJSONObject("remove_confirm"), "Couldn’t remove this person. Try again.", { removing = null }) {
            feed.changeMembers(remove = listOf(member.string("conversation_id")))
            changes++
        }
    }
    // Dropping the old scope also cancels pending pages after a roster change.
    key(changes, data.string("group_id"), guest, data.optInt("joined_count"), data.optInt("member_count"),
        data.optBoolean("has_more_members"), first.size) {
        val scope = rememberCoroutineScope()
        val extra = remember { mutableStateListOf<JSONObject>() }
        var filter by remember { mutableStateOf("") }
        var more by remember { mutableStateOf(!guest && distributed(data) && data.optBoolean("has_more_members")) }
        var loading by remember { mutableStateOf(false) }
        var failed by remember { mutableStateOf(false) }
        val rows = remember(first, extra.size, filter) {
            val people = first + extra
            people.filter { !it.optBoolean("left") && found(filter, if (it.optBoolean("self")) "You" else it.string("name").ifBlank { "Member" }) }
        }
        suspend fun load() {
            if (loading) return
            loading = true
            try {
                val offset = first.size + extra.size
                val page = feed.members(offset)
                val next = groupPageOffset(page, offset)
                val entries = page.entries("members")
                check(next - offset == entries.size)
                extra.addAll(entries)
                more = page.optBoolean("has_more_members") && entries.isNotEmpty()
                failed = false
            } catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { failed = true }
            finally { loading = false }
        }
        // A search covers everyone, so it loads the members not shown yet.
        LaunchedEffect(filter.isNotBlank(), loading) {
            if (filter.isNotBlank() && more && !failed && !loading) scope.launch { load() }
        }
        val page = above != null
        LazyColumn(Modifier.fillMaxWidth().then(modifier), list, PaddingValues(bottom = if (page) 20.dp else 0.dp)) {
            above?.let { item { it() } }
            item { Column(if (page) Modifier.padding(horizontal = 30.dp).padding(bottom = 8.dp) else Modifier) {
                if (heading.isNotEmpty()) Text(heading, fontSize = 19.sp, fontWeight = FontWeight.SemiBold)
                Text(if (groupOver(data)) groupNotice(data).orEmpty() else groupExplanation(data), Modifier.padding(top = 8.dp), fontSize = 15.sp, lineHeight = 20.sp)
                data.string("members_note").takeIf { it.isNotBlank() }?.let { Text(it, Modifier.padding(top = 4.dp), fontSize = 15.sp, lineHeight = 20.sp) }
                if (guest) Text("Only the creator sees the full list.", Modifier.padding(top = 4.dp),
                    color = MaterialTheme.colorScheme.onSurface.copy(alpha = .78f), fontSize = 14.sp)
                if (data.string("state") == "invited" && groupsOnOneDevice()) Text(GROUP_DEVICE_LIMIT, Modifier.padding(top = 6.dp), fontSize = 14.sp)
                if (!page) TranslateChat(data.string("group_id"), data.optJSONObject("translate"), Modifier.padding(vertical = 10.dp))
                ListSearch(filter, if (more) maxOf(data.optInt("member_count"), first.size + extra.size) else first.size + extra.size,
                    Modifier.padding(vertical = 6.dp), "Search members") { filter = it }
                if (rows.isEmpty() && filter.isNotBlank() && (!more || failed)) NothingFound()
                if (named && filter.isBlank() && !more && rows.size < data.optInt("member_count")) Text("Some people aren’t listed here yet.",
                    Modifier.padding(vertical = 4.dp), color = MaterialTheme.colorScheme.onSurface.copy(alpha = .78f), fontSize = 14.sp)
            } }
            itemsIndexed(rows) { index, member ->
                val row = contacts[member.string("conversation_id")]
                GroupMember(if (page) Modifier.cardPart(index == 0, index == rows.lastIndex) else Modifier.fillMaxWidth(), if (page) 11.dp else 0.dp, member, row, inbox, if ("remove" in feed.membership && member.optBoolean("can_remove") && member.optJSONObject("remove_confirm") != null)
                    ({ removing = member }) else null) {
                    showPerson(PersonRef("group:" + data.string("group_id"), if (member.optBoolean("self")) "you" else member.string("conversation_id"),
                        if (member.optBoolean("self")) "You" else member.string("name").ifBlank { "Member" }, it))
                }
            }
            if (more) item {
                TextButton(enabled = !loading, onClick = { scope.launch { load() } }) { Text(when { loading -> "Loading members…"; failed -> "Retry loading members"; else -> "Load more members" }) }
            }
        }
    }
}

@Composable
private fun RenameGroup(old: String, close: () -> Unit, save: suspend (String) -> Unit) {
    val scope = rememberCoroutineScope()
    var value by remember { mutableStateOf(old) }
    var busy by remember { mutableStateOf(false) }
    var failed by remember { mutableStateOf(false) }
    val valid = validGroupTitle(value)
    AlertDialog(onDismissRequest = { if (!busy) close() }, title = { Text("Rename group") },
        text = {
            Column {
                OutlinedTextField(value, { value = it.take(250) }, Modifier.fillMaxWidth(), label = { Text("Group name") },
                    singleLine = true, enabled = !busy, isError = value.isNotEmpty() && !valid)
                if (failed) Text("Couldn’t rename the group. Try again.", Modifier.padding(top = 8.dp), color = MaterialTheme.colorScheme.error)
            }
        },
        dismissButton = { TextButton(onClick = close, enabled = !busy) { Text("Cancel") } },
        confirmButton = { TextButton(enabled = valid && !busy && value.trim() != old, onClick = {
            busy = true
            failed = false
            scope.launch {
                try { save(value.trim()); close() }
                catch (cancel: CancellationException) { throw cancel }
                catch (_: Exception) { failed = true }
                finally { busy = false }
            }
        }) { Text("Save") } })
}

@Composable
private fun GroupMember(modifier: Modifier, side: Dp, member: JSONObject, row: JSONObject?, inbox: JSONObject?, remove: (() -> Unit)?, open: (JSONObject?) -> Unit) {
    val self = member.optBoolean("self")
    val name = if (self) "You" else member.string("name").ifBlank { "Member" }
    val avatar = if (self) inbox?.optJSONObject("footer")?.optJSONObject("avatar") else row?.optJSONObject("avatar")
    Row(modifier.clickable(onClickLabel = "Show profile") { open(avatar) }.heightIn(min = Sizes.personRow).padding(horizontal = side, vertical = 6.dp), verticalAlignment = Alignment.CenterVertically) {
        FriendsAvatar(avatar ?: remember(name) { initialsAvatar(name) }, Sizes.personPicture)
        Column(Modifier.weight(1f).padding(start = 11.dp)) {
            Text(name, maxLines = 2, style = Texts.personName, overflow = TextOverflow.Ellipsis)
            Text(when {
                member.optBoolean("creator") -> "Creator"
                member.optBoolean("declined") -> "Declined"
                member.optBoolean("joined") -> "Joined"
                member.optBoolean("needs_update") -> "Needs to update SZ Chat first"
                else -> "Invited"
            }, fontSize = 13.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        remove?.let { TelegramButton(R.drawable.msg_cancel, "Remove $name from the group", onClick = it) }
    }
}

/** The page behind a group's name and picture. */
@Composable
internal fun GroupInfo(id: String, groups: GroupFeed?, back: () -> Unit, deleted: () -> Unit, message: () -> Unit) {
    val feed = groups(groups != null, groups?.account.orEmpty(), id)
    val data = feed?.data
    val summary = data ?: groups?.data?.entries("groups")?.firstOrNull { it.string("group_id") == id }
    val title = summary?.string("title").orEmpty().ifBlank { "Group" }
    var renaming by remember { mutableStateOf(false) }
    var changing by remember { mutableStateOf(false) }
    var adding by remember { mutableStateOf(false) }
    if (adding && data != null && "add" in feed.membership) {
        AddPeople(data, feed) { adding = false }
        return
    }
    val face = summary?.optJSONObject("avatar")
    val picture: @Composable (Dp) -> Unit = { size ->
        ChatAvatar(remember(face?.toString()) { JSONObject().put("kind", "group").putOpt("avatar", face) }, size)
    }
    val chat = remember(summary) { inboxWithGroups(JSONObject(), JSONObject().put("groups", JSONArray(listOfNotNull(summary))))?.entries("rows").orEmpty() }
    var failed by remember { mutableStateOf<String?>(null) }
    // Then there is nothing left to change or to be quiet about.
    val over = groupOver(summary)
    val changeable = !over && feed != null && "picture" in feed.changeable
    val photo = photoPath(face)
    val large = rememberLargePicture()
    val top: @Composable () -> Unit = {
        Column(Modifier.fillMaxWidth().padding(bottom = Sizes.cardGap), Arrangement.spacedBy(Sizes.cardGap)) {
            // Only there when the library can mute groups.
            val mutes = summary?.has("muted") == true && summary.string("state") !in setOf("invited", "declined") && !over
            val hush = remember(summary) { Hush(summary) }
            ProfileTop(title, summary?.let(::groupSummary).orEmpty(), {
                ProfileButton(ProfileSign.MESSAGE, "Message", press = message)
                if (mutes) MuteButton(groupKey(id), hush, feed != null) { failed = it }
                ProfileGroupCall(id, feed)
            }, { if (mutes) muteLine(hush).takeIf { it.isNotBlank() }?.let { ProfileLine(it) } }) {
                if (photo.isEmpty() && changeable) PictureButton(true, { changing = true }, 32.dp) { picture(Sizes.profilePicture) }
                else GrowingPlace(large, photo, sign = { if (changeable) ChangeSign(32.dp, "Change picture") { changing = true } }) { picture(Sizes.profilePicture) }
            }
            failed?.let { Text(it, Modifier.padding(horizontal = 30.dp), color = MaterialTheme.colorScheme.error) }
            if (mutes) AlwaysSection(groupKey(id), hush, feed != null)
            if (summary?.string("state") in setOf("active", "unavailable")) {
                ChatTagsRow("group:$id", feed != null)
                SharedMediaRow("group:$id", title)
            }
            val delete = { deleteChats(chat, deleted) }.takeIf { chat.any(::deletableChat) }
            if (feed != null && data != null) GroupPeopleActions(feed, data, delete) { adding = true }
            else if (delete != null) ContactSection { ContactRow("Delete chat", tint = MaterialTheme.colorScheme.error, onClick = delete) }
            data?.string("files_note")?.takeIf { it.isNotBlank() }?.let { SettingsNote(it) }
            data?.optJSONObject("translate")?.takeIf { canTranslateChats() }?.let { ContactSection {
                TranslateChat(data.string("group_id"), it, Modifier.padding(horizontal = Sizes.rowSide, vertical = 12.dp))
            } }
        }
    }
    val list = rememberLazyListState()
    ProfilePage(title, remember { derivedStateOf { list.firstVisibleItemIndex > 0 } }.value, back, {
        if (!over && feed != null && "rename" in feed.changeable) TelegramButton(R.drawable.msg_edit, "Rename group") { renaming = true }
    }) {
        if (data != null) GroupRoster(data, feed, "", Modifier.weight(1f), list, top)
        else {
            top()
            if (feed?.failure == true) Button({ feed.revision++ }, Modifier.align(Alignment.CenterHorizontally)) { Text("Retry") }
        }
    }
    // Not inside the list: that is drawn anew when somebody joins.
    LargePictureViewer(large, photo, title, { changing = true }.takeIf { changeable })
    if (feed != null) {
        if (renaming) RenameGroup(title, { renaming = false }) { feed.changeGroup(JSONObject().put("title", it)) }
        if (changing) PictureSheet(PictureUse.group(title), face != null, { changing = false }, {
            feed.changeGroup(JSONObject().put("picture", it ?: JSONObject().put("kind", "none")))
        }, picture)
    }
}
