package org.telegram.friends

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material3.*
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/** What the person can turn off for an agent. All of it is on until they do. The same [key] and [tools] on every platform. */
internal enum class Ability(val key: String, val label: String, val note: String, val tools: Set<String>) {
    READ("read", "Read chats you choose", "None until you choose them.",
        setOf("read_chat", "read_last", "search_messages", "ask_access", "friend_requests")),
    WRITE("write", "Write and change messages", "Also delete messages and chats, call, and block or remove friends. It asks you first, unless you allowed it for good.",
        setOf("write_message", "write_draft", "message_react", "message_edit", "message_forward", "message_delete", "message_action", "chat_action", "call",
            "group_create", "group_rename", "group_answer", "friend_add", "friend_answer", "visible_nearby", "my_name", "channel_leave", "channel_done")),
    SORT("sort", "Folders and pictures", "Also tag, pin, mute, archive, translate and mark chats as read.",
        setOf("folder_create", "folder_plan", "folder_chats", "folder_rename", "folder_move", "folder_delete", "chat_change", "chat_tags_change", "folder_picture", "group_picture", "my_picture")),
    WEB("web", "Look things up on the web", "What it searches for goes to DuckDuckGo or Bing.", setOf("web_search", "web_page")),
    SETTINGS("settings", "Change settings of the app", "", setOf("list_settings", "change_setting", "device_name", "check_update", "write_feedback"));

    companion object {
        /** The fields of the picture tools that get something from the web. */
        val webFields = setOf("website", "search", "address")
    }
}

/** For the model: what it can't do because the person turned it off. */
internal fun turnedOff(off: Set<Ability>) = if (off.isEmpty()) "" else
    " The person turned off for you: ${Ability.entries.filter { it in off }.joinToString { it.label.replaceFirstChar(Char::lowercase) }}." +
        " If a task needs that, say that they can turn it on in the Assistant settings."

/** One switch for each. [reads]: what an agent that is there already can read, in place of the line for a new one. */
@Composable
internal fun AbilitySwitches(off: Set<Ability>, reads: String?, enabled: Boolean, change: (Set<Ability>) -> Unit) {
    val colors = MaterialTheme.colorScheme
    Text("What it can do", Modifier.padding(top = 12.dp, bottom = 2.dp).semantics { heading() }, color = colors.primary, fontSize = 14.sp, fontWeight = FontWeight.SemiBold)
    for (ability in Ability.entries) {
        val on = ability !in off
        val note = if (ability != Ability.READ || reads == null) ability.note else if (on) reads else ""
        Row(Modifier.fillMaxWidth().toggleable(on, enabled = enabled, role = Role.Switch) { change(if (it) off - ability else off + ability) }
            .heightIn(min = 52.dp).padding(vertical = 5.dp), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f).padding(end = 12.dp)) {
                Text(ability.label, color = colors.onSurface, fontSize = 16.sp, lineHeight = 21.sp)
                if (note.isNotEmpty()) Text(note, color = colors.onSurfaceVariant, fontSize = 13.sp, lineHeight = 17.sp)
            }
            Switch(on, null, enabled = enabled)
        }
    }
}
