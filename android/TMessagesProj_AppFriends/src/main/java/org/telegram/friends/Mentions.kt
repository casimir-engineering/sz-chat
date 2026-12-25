package org.telegram.friends

import android.widget.EditText
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import org.json.JSONObject

// What is written after an @ up to the cursor. Not within an e-mail address. Chinese keyboards have a wide @.
private val mention = Regex("""(?<![A-Za-z0-9._%+-])[@＠]([^\s@＠]{0,40})$""")

/** Somebody chosen from the list: "@[name]" is at [at] in the draft's body. */
data class Mention(val id: String, val name: String, val at: Int) {
    val end get() = at + 1 + name.length
    /** It is still that name there, not the beginning of a longer one. */
    fun stands(body: String) = body.startsWith("@$name", at) && body.getOrNull(end)?.let { it in 'a'..'z' || it in 'A'..'Z' || it in '0'..'9' } != true
}

/** Where the [mentions] are once the text changed from [before] to [now]. One that was changed itself is gone. */
internal fun moved(mentions: List<Mention>, before: String, now: String): List<Mention> {
    if (mentions.isEmpty()) return mentions
    val start = before.commonPrefixWith(now).length
    val end = before.length - before.drop(start).commonSuffixWith(now.drop(start)).length
    return mentions.mapNotNull {
        when {
            it.end <= start -> it
            it.at >= end -> it.copy(at = it.at + now.length - before.length)
            else -> null
        }
    }
}

/** The people in a group, of a linked app or SZ Chat's own. */
private class Mentionable(private val id: String, private val group: GroupSession?) {
    /** Everybody but the person themselves, as far as they are known. */
    var people by mutableStateOf<List<JSONObject>>(emptyList())
        private set
    var complete by mutableStateOf(false)
        private set

    private fun show(rows: List<JSONObject>) {
        people = rows.filter { !it.optBoolean("self") && !it.optBoolean("left") && it.string("name").isNotBlank() }
    }

    suspend fun load() {
        if (complete && people.isNotEmpty()) return
        try {
            if (group == null) {
                val members = ChatMembers(id)
                while (members.more && !members.failed) { members.load(); show(members.people) }
                complete = !members.failed
            } else {
                val data = group.data ?: return
                val told = groupMentions(data)
                fun there(rows: List<JSONObject>) = show(if (!told) rows else rows.filter { it.optBoolean("joined") }.map {
                    // What somebody who is no friend calls themselves.
                    JSONObject(it.toString()).put("id", it.string("conversation_id")).put("called", it.string("alias"))
                })
                var rows = if (told) data.entries("members") else firstGroupMembers(data)
                there(rows)
                val everybody = told || data.optBoolean("is_creator")
                // In some groups only the creator is told who is there. The others know those who wrote something.
                if (distributed(data) && !everybody) {
                    val names = rows.mapTo(HashSet()) { it.string("name") }
                    rows = rows + data.entries("messages").filter { !it.optBoolean("outgoing") && names.add(it.string("sender")) }
                        .map { JSONObject().put("name", it.string("sender")) }
                    there(rows)
                }
                var more = distributed(data) && everybody && data.optBoolean("has_more_members")
                while (more) {
                    val page = group.members(rows.size)
                    groupPageOffset(page, rows.size)
                    val next = page.entries("members")
                    rows = rows + next
                    there(rows)
                    more = page.optBoolean("has_more_members") && next.isNotEmpty()
                }
                complete = true
            }
        } catch (cancel: CancellationException) { throw cancel }
        catch (_: Exception) { /* Those already known are shown. */ }
    }
}

/** What stands after the @ for them. */
private fun written(person: JSONObject) = person.string("called").ifBlank { person.string("name") }

/** Those whose name has what is written after the @ at the [cursor]. A tap puts the name there. */
@Composable
internal fun MentionChoices(id: String, group: GroupSession?, body: String, cursor: Int, editor: EditText?, chosen: (Mention) -> Unit) {
    val members = remember(id, group, group?.data?.let { listOf(it.opt("member_count"), it.opt("joined_count"), groupMentions(it)) }) { Mentionable(id, group) }
    val at = if (cursor in 1..body.length) mention.find(body.substring(0, cursor)) else null
    LaunchedEffect(members, at != null) { if (at != null) members.load() }
    val typed = at?.groupValues?.get(1) ?: return
    val matches = remember(members.people, typed) {
        val start = " " + plain(typed)
        // First those with a name that begins like it.
        members.people.filter { found(typed, written(it)) }.sortedBy { start !in " " + plain(written(it)) }
    }
    if (typed.isEmpty() && members.complete && members.people.isEmpty())
        Text("No members found", Modifier.padding(horizontal = 16.dp, vertical = 10.dp), color = MaterialTheme.colorScheme.onSurfaceVariant)
    if (matches.isNotEmpty()) LazyColumn(Modifier.fillMaxWidth().heightIn(max = 190.dp)) {
        items(matches) { person ->
            val name = written(person)
            val shown = if (person.string("called").isBlank() || members.people.count { written(it) == name } == 1) name else person.string("name")
            Row(Modifier.fillMaxWidth().clickable {
                if (editor?.putMention(name, at.range.first, cursor) == true) chosen(Mention(person.string("id"), name, at.range.first))
            }
                .padding(horizontal = 16.dp, vertical = 7.dp), verticalAlignment = Alignment.CenterVertically) {
                FriendsAvatar(person.optJSONObject("avatar") ?: remember(name) { initialsAvatar(name) }, 32.dp)
                Text(shown, Modifier.padding(start = 12.dp), maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
        }
    }
}

/** Puts [name] in place of what is written from the @ to the cursor, with one space after it. */
private fun EditText.putMention(name: String, from: Int, to: Int): Boolean {
    if (to > length()) return false
    beginBatchEdit()
    try {
        clearComposingText()
        val spaced = text.getOrNull(to) == ' '
        text.replace(from, to, if (spaced) "@$name" else "@$name ")
        setSelection(from + name.length + 2)
    } finally { endBatchEdit() }
    return true
}
