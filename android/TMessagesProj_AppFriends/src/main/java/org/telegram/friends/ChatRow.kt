package org.telegram.friends

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.nestedscroll.NestedScrollConnection
import androidx.compose.ui.input.nestedscroll.NestedScrollSource
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import org.json.JSONObject

// A chat in the list, as Telegram's DialogCell draws it, and the round pencil button over the list.

@Composable
@OptIn(androidx.compose.foundation.ExperimentalFoundationApi::class)
internal fun DialogRow(row: JSONObject, modifier: Modifier = Modifier, pinned: Boolean = false, marked: Boolean = false,
    draft: Draft? = null, checked: Boolean = false, options: (() -> Unit)? = null, badge: Boolean = true,
    face: (() -> Unit)? = null, peek: (() -> Unit)? = null, tagMatch: String? = null, open: () -> Unit) {
    val touch = if (options == null) Modifier.clickable(onClick = open) else
        Modifier.combinedClickable(onClick = open, onLongClick = options, onLongClickLabel = "Select chat")
    val unread = row.optInt("unread_count")
    val muted = row.optBoolean("muted")
    ChatLine(modifier.then(if (checked) Modifier.background(Tones.chatSelected.now) else if (pinned) Modifier.background(Tones.chatPinned.now) else Modifier)
        .then(touch), picture = {
        Box {
            Box(if (face == null) Modifier else Modifier.clearAndSetSemantics { }) {
                if (row.string("kind") == "folder") FolderPicture(row.string("picture"), Sizes.chatPicture, badge = true)
                else ChatAvatar(row, Sizes.chatPicture, badge)
            }
            // Over the picture, not around it: its round edge would cut off the mark at the corner.
            if (face != null) Box(Modifier.matchParentSize().clip(CircleShape).combinedClickable(role = Role.Button, onClick = face,
                onLongClick = peek ?: options, onLongClickLabel = if (peek != null) "Show messages" else if (options == null) null else "Select chat").semantics { contentDescription = faceLabel(row) })
            CheckSign(checked, Modifier.align(Alignment.BottomEnd).offset(3.dp, 3.dp))
        }
    }, title = {
        val name = Modifier.weight(1f, fill = false)
        Text(row.string("title"), if (row.string("kind") == "folder") name.folderName(row.string("title")) else name, style = Texts.chatName, color = Tones.chatName.now,
            maxLines = 1, overflow = TextOverflow.Ellipsis)
        if (muted) Icon(painterResource(R.drawable.list_mute), "Muted", Modifier.padding(start = 6.dp).size(12.dp), tint = Tones.chatMute.now)
    }, time = {
        NewestState(row.string("newest_state"))
        Text(row.string("time_label").asLabel(), style = Texts.chatTime, color = Tones.chatDate.now, maxLines = 1)
    }, message = {
        val typing = typingLabel(row)
        if (typing != null) {
            TypingDots(Tones.chatAction.now, Modifier.align(Alignment.CenterVertically).padding(end = 3.dp))
            Text(typing, style = Texts.chatMessage, color = Tones.chatAction.now, maxLines = 1, overflow = TextOverflow.Ellipsis)
        } else if (tagMatch != null && row.isNull("waiting")) {
            Text("Tag · $tagMatch", style = Texts.chatMessage, color = Tones.chatAction.now, maxLines = 1, overflow = TextOverflow.Ellipsis)
        } else if (draft != null && row.isNull("waiting")) {
            Text("Draft: ", style = Texts.chatMessage, color = Tones.chatDraft.now)
            Text(remember(draft.body) { previewWords(draft.body.take(300)) }.ifBlank { draft.files.firstOrNull()?.let(::fileLabel) ?: if (draft.pending.isNotEmpty()) "Pending message" else "Reply" },
                style = Texts.chatMessage, maxLines = 1, overflow = TextOverflow.Ellipsis, color = Tones.chatMessage.now)
        } else Text(MaterialTheme.colorScheme.primary.let { blue -> remember(row, blue) {
            withFound(previewWords(row.string("subtitle")), row.string("found"), row.optInt("found_after"), blue)
        } }, style = Texts.chatMessage, color = Tones.chatMessage.now, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }) {
        connection(row.optJSONObject("route"), row.optJSONObject("found"))?.let { RouteIndicator(it) }
        val quiet = row.optInt("quiet_count")
        if (unread > 0 && row.optBoolean("mentioned")) Badge("@", false)
        if (row.string("kind") == "folder" && unread + quiet > 0) UnreadBadges(unread, quiet)
        else if (unread > 0) Badge(unread.toString(), muted, Modifier.semantics {
            contentDescription = if (unread == 1) "1 unread message" else "$unread unread messages"
        }) else if (marked || row.optBoolean("unread")) Badge("", muted, Modifier.semantics { contentDescription = "Unread" })
        else if (pinned) Icon(painterResource(R.drawable.list_pin), "Pinned", Modifier.size(23.dp), tint = Tones.chatPin.now)
    }
}

/** The archive, as the first line of the list. */
@Composable
internal fun ArchiveRow(names: String, open: () -> Unit) = ChatLine(Modifier.clickable(onClick = open), picture = {
    Box(Modifier.size(Sizes.chatPicture).background(Tones.chatArchive.now, CircleShape), Alignment.Center) {
        Icon(painterResource(R.drawable.chats_archive), null, tint = Color.White)
    }
}, title = { Text("Archived Chats", style = Texts.chatName, color = Tones.chatName.now) }, time = {}, message = {
    Text(names, style = Texts.chatMessage, color = Tones.chatMessage.now, maxLines = 1, overflow = TextOverflow.Ellipsis)
}) {}

/** The places of a line in the list. It is 70 high and grows with the text size of the phone. */
@Composable
private fun ChatLine(modifier: Modifier, picture: @Composable () -> Unit, title: @Composable RowScope.() -> Unit,
    time: @Composable RowScope.() -> Unit, message: @Composable RowScope.() -> Unit, signs: @Composable RowScope.() -> Unit) = Column(modifier) {
    Row(Modifier.fillMaxWidth().heightIn(min = Sizes.chatRow).padding(start = Sizes.chatPictureStart, end = Sizes.chatTextEnd),
        verticalAlignment = Alignment.CenterVertically) {
        picture()
        Column(Modifier.weight(1f).padding(start = Sizes.chatTextStart - Sizes.chatPictureStart - Sizes.chatPicture, top = 6.dp, bottom = 6.dp),
            verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Row(Modifier.weight(1f).padding(end = 8.dp), verticalAlignment = Alignment.CenterVertically, content = title)
                time()
            }
            Row(Modifier.heightIn(min = Sizes.chatBadge), verticalAlignment = Alignment.CenterVertically) {
                Row(Modifier.weight(1f).padding(end = 8.dp), content = message)
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp), content = signs)
            }
        }
    }
    HorizontalDivider(Modifier.padding(start = Sizes.chatTextStart), Dp.Hairline, Tones.divider.now)
}

/** What is new in a folder or a linked app: [heard] in chats that notify, and in grey after it [quiet] in muted ones. */
@Composable
internal fun UnreadBadges(heard: Int, quiet: Int) {
    fun short(count: Int) = if (count > 999) "999+" else count.toString()
    if (heard > 0) Badge(short(heard), false, Modifier.semantics {
        contentDescription = if (heard == 1) "1 unread message" else "$heard unread messages"
    })
    if (quiet > 0) Badge(short(quiet), true, Modifier.semantics {
        contentDescription = if (quiet == 1) "1 unread message in a muted chat" else "$quiet unread messages in muted chats"
    })
}

@Composable
private fun Badge(text: String, quiet: Boolean, modifier: Modifier = Modifier) = Box(modifier.defaultMinSize(Sizes.chatBadge, Sizes.chatBadge)
    .background(if (quiet) Tones.chatBadgeMuted.now else Tones.chatBadge.now, CircleShape).padding(horizontal = Sizes.chatBadgePad), Alignment.Center) {
    if (text.isNotEmpty()) Text(text.asLabel(), style = Texts.chatBadge, color = Color.White, maxLines = 1)
}

/** What became of one's own newest message. The library leaves it out when somebody else wrote last. */
@Composable
private fun NewestState(state: String) {
    @Composable fun sign(icon: Int, says: String, tone: Tone, size: Dp = 14.dp) =
        Icon(painterResource(icon), says, Modifier.padding(end = 4.dp).height(12.dp).width(size), tint = tone.now)
    when (state) {
        "waiting" -> sign(R.drawable.list_clock, "Waiting", Tones.chatClock, 12.dp)
        "sent" -> sign(R.drawable.list_check, "Sent", Tones.chatCheck)
        "delivered" -> sign(R.drawable.list_check, "Delivered", Tones.chatCheck)
        "read" -> Box(Modifier.padding(end = 4.dp).size(19.5.dp, 12.dp).semantics { contentDescription = "Read" }) {
            Icon(painterResource(R.drawable.list_halfcheck), null, Modifier.align(Alignment.CenterEnd).size(14.dp, 12.dp), tint = Tones.chatCheck.now)
            Icon(painterResource(R.drawable.list_check), null, Modifier.align(Alignment.CenterStart).size(14.dp, 12.dp), tint = Tones.chatCheck.now)
        }
        "failed" -> Box(Modifier.padding(end = 4.dp).size(14.dp).background(Tones.danger.now, CircleShape)
            .semantics { contentDescription = "Not delivered" }, Alignment.Center) { Text("!", style = Texts.chatTime, color = Color.White) }
    }
}

/** The green sign at the picture of a selected chat. */
@Composable
private fun CheckSign(checked: Boolean, modifier: Modifier) {
    val size by animateFloatAsState(if (checked) 1f else 0f, tween(200, easing = Motion.easeOutBack), label = "Selected")
    if (size > 0) Box(modifier.graphicsLayer { scaleX = size; scaleY = size }.size(24.dp).background(Tones.card.now, CircleShape).padding(2.dp)
        .background(Tones.check.now, CircleShape), Alignment.Center) {
        Icon(painterResource(R.drawable.msg_check_s), "Selected", Modifier.size(18.dp), tint = Color.White)
    }
}

/** Whether something that floats over a list shows: it leaves when the list is read downwards and comes back on the way up. */
internal class Floating : NestedScrollConnection {
    var shown by mutableStateOf(true)
    private var way = 0f
    override fun onPostScroll(consumed: Offset, available: Offset, source: NestedScrollSource): Offset {
        if (consumed.y == 0f) return Offset.Zero
        way = if (way * consumed.y > 0) way + consumed.y else consumed.y
        if (way < -12) shown = false else if (way > 12) shown = true
        return Offset.Zero
    }
}

@Composable
internal fun PencilButton(shown: Boolean, modifier: Modifier = Modifier, click: () -> Unit) {
    val at by animateFloatAsState(if (shown) 1f else 0f, tween(Motion.SHOW_MS, easing = Motion.easeOutQuint), label = "New message")
    if (at > 0) Box(modifier.graphicsLayer { alpha = at; translationY = (1 - at) * 40.dp.toPx() }.size(Sizes.pencil).shadow(2.dp, CircleShape)
        .background(Tones.pencil.now, CircleShape).clip(CircleShape).clickable(shown, role = Role.Button, onClick = click), Alignment.Center) {
        Icon(painterResource(R.drawable.filled_fab_compose_32), "New message", Modifier.size(32.dp), tint = Color.White)
    }
}
