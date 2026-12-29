package org.telegram.friends

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import org.json.JSONObject

// The page of a person, a group or a chat, as Telegram's ProfileActivity has it: picture, name and what can be done
// in the middle, then cards on gray.

/** The gray page. Its bar shows [name] once the name on the page has been scrolled away. */
@Composable
internal fun ProfilePage(name: String, away: Boolean, back: (() -> Unit)?, actions: @Composable RowScope.() -> Unit = {},
                         content: @Composable ColumnScope.() -> Unit) =
    Column(Modifier.fillMaxSize().background(Tones.page.now)) {
        CompositionLocalProvider(LocalHeaderLine provides false) { Header(if (away) name else "", back = back, actions = actions) }
        content()
    }

/** Picture, name, a line about them, and the [buttons]. [about] is for what else belongs right below the name. */
@Composable
internal fun ProfileTop(name: String, line: String = "", buttons: (@Composable RowScope.() -> Unit)? = null,
                        about: @Composable ColumnScope.() -> Unit = {}, picture: @Composable () -> Unit) =
    Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally) {
        picture()
        Text(name.legible(), Modifier.padding(start = Sizes.dialogSide, end = Sizes.dialogSide, top = 10.dp).semantics { heading() },
            style = Texts.profileName, color = Tones.text.now, textAlign = TextAlign.Center)
        Column(Modifier.padding(horizontal = Sizes.dialogSide), Arrangement.spacedBy(4.dp), Alignment.CenterHorizontally) {
            if (line.isNotBlank()) ProfileLine(line)
            about()
        }
        if (buttons != null) Row(Modifier.fillMaxWidth().height(IntrinsicSize.Max).padding(start = 14.dp, end = 14.dp, top = 16.dp),
            Arrangement.spacedBy(7.dp), content = buttons)
    }

/** A gray line below the name. */
@Composable
internal fun ProfileLine(text: String, modifier: Modifier = Modifier) =
    Text(text, modifier, style = Texts.headerSubtitle, color = Tones.textGray.now, textAlign = TextAlign.Center)

/** What can be done with somebody, with its sign and one word. By day the sign is drawn in lines, at night it is filled. */
internal enum class ProfileSign(val day: Int, val night: Int) {
    MESSAGE(R.drawable.outline_profile_message_24, R.drawable.filled_profile_message_24),
    MUTE(R.drawable.outline_profile_mute_24, R.drawable.filled_profile_mute_24),
    UNMUTE(R.drawable.outline_profile_unmute_24, R.drawable.filled_profile_unmute_24),
    CALL(R.drawable.outline_profile_call_24, R.drawable.filled_profile_call_24),
    ADD(R.drawable.outline_profile_member_24, R.drawable.filled_profile_member_24),
    PHOTO(R.drawable.outline_profile_photo, R.drawable.filled_profile_photo),
    CODE(R.drawable.msg_qrcode, R.drawable.msg_qrcode),
    EDIT(R.drawable.outline_profile_edit_24, R.drawable.filled_profile_edit_24),
}

/** [first]: the one that the page is most often opened for. */
@Composable
internal fun RowScope.ProfileButton(sign: ProfileSign, word: String, enabled: Boolean = true, first: Boolean = false, press: () -> Unit) {
    val color = if (first) MaterialTheme.colorScheme.onPrimary else Tones.profileButton.now
    Column(Modifier.weight(1f).fillMaxHeight().heightIn(min = Sizes.profileButton).clip(RoundedCornerShape(Sizes.cardCorner)).background(if (first) MaterialTheme.colorScheme.primary else Tones.card.now)
        .findable(word).clickable(enabled, role = Role.Button, onClick = press).alpha(if (enabled) 1f else .5f).padding(horizontal = 1.dp, vertical = 7.dp),
        Arrangement.spacedBy(2.dp, Alignment.CenterVertically), Alignment.CenterHorizontally) {
        Icon(painterResource(if (LocalAppearance.current.dark) sign.night else sign.day), null, Modifier.size(24.dp), tint = color)
        Text(word, style = Texts.profileButton, color = color, textAlign = TextAlign.Center, maxLines = 2, overflow = TextOverflow.Ellipsis)
    }
}

/** Calls somebody. Only there while they can be called. */
@Composable
internal fun RowScope.ProfileCall(row: JSONObject?) {
    val client = BackgroundCalls.client ?: return
    if (row == null || !callablePeer(row)) return
    ProfileButton(ProfileSign.CALL, "Call", !inCall) { client.confirm = DialRequest(row.string("conversation_id"), row.string("title")) }
}

/** Calls the group. Only there while it can be called. */
@Composable
internal fun RowScope.ProfileGroupCall(id: String, feed: GroupSession?) {
    val client = BackgroundCalls.client ?: return
    val data = feed?.data ?: return
    if (!client.groupsEnabled || feed.failure || !callableGroup(data, id)) return
    ProfileButton(ProfileSign.CALL, "Call", !inCall) { client.confirm = DialRequest(id, data.string("title"), group = feed) }
}

/** A row of a long list as part of one card: the [first] one has the corners on top, the [last] one those at the bottom. */
@Composable
internal fun Modifier.cardPart(first: Boolean, last: Boolean): Modifier {
    val top = if (first) Sizes.cardCorner else 0.dp
    val bottom = if (last) Sizes.cardCorner else 0.dp
    return fillMaxWidth().padding(horizontal = Sizes.cardSide).clip(RoundedCornerShape(top, top, bottom, bottom)).background(Tones.card.now)
}
