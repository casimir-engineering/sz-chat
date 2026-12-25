package org.telegram.friends

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import org.json.JSONObject

// The app's own picture, or the first letter of its name.
@Composable
internal fun AppIcon(source: String, name: String, size: Dp, modifier: Modifier = Modifier, label: String? = null, icon: String = "") {
    val spoken = modifier.size(size).clearAndSetSemantics { label?.let { contentDescription = it } }
    val picture = rememberPicture(icon)
    if (picture != null) {
        Image(picture, null, spoken.clip(CircleShape), androidx.compose.ui.layout.ContentScale.Crop)
        return
    }
    val disc = Color(android.graphics.Color.parseColor(initialsAvatar(source).string("color")))
    Box(spoken.background(disc, CircleShape), contentAlignment = Alignment.Center) {
        val letter = with(LocalDensity.current) { (size * .56f).toSp() }
        Text(name.trim().ifEmpty { source }.takeCodePoints(1).uppercase(),
            style = TextStyle(color = Color.White, fontSize = letter, lineHeight = letter, fontWeight = FontWeight.SemiBold))
    }
}

/** A folder's own picture, or the sign for one. With [badge], its own picture is marked as that of a folder. */
@Composable
internal fun FolderPicture(path: String, size: Dp, badge: Boolean = false) {
    val picture = rememberPicture(path)
    if (picture != null) Box(Modifier.size(size)) {
        Image(picture, null, (if (badge) Modifier.folderGap() else Modifier).size(size).clip(CircleShape), androidx.compose.ui.layout.ContentScale.Crop)
        if (badge) FolderBadge(size)
    } else Box(Modifier.size(size).background(MaterialTheme.colorScheme.primary.copy(alpha = .14f), CircleShape), Alignment.Center) {
        Icon(painterResource(R.drawable.msg_folders), null, Modifier.size(size * .52f), tint = MaterialTheme.colorScheme.primary)
    }
}

/** A picture that can be changed: a tap offers what can be done with it. */
@Composable
internal fun ChangeablePicture(own: Boolean, original: String, enabled: Boolean, choose: () -> Unit, remove: () -> Unit, picture: @Composable () -> Unit) {
    var menu by remember { mutableStateOf(false) }
    Box {
        PictureButton(enabled, { if (own) menu = true else choose() }, picture = picture)
        DropdownMenu(menu, { menu = false }) {
            DropdownMenuItem({ Text("Choose photo") }, { menu = false; choose() })
            DropdownMenuItem({ Text(original) }, { menu = false; remove() })
        }
    }
}

/** A picture with the sign that a tap changes it. */
@Composable
internal fun PictureButton(enabled: Boolean, open: () -> Unit, sign: Dp = 18.dp, picture: @Composable () -> Unit) {
    Box {
        Box(Modifier.clip(CircleShape).clickable(enabled, "Change picture", androidx.compose.ui.semantics.Role.Button, onClick = open)
            .semantics { contentDescription = "Picture" }) { Box(Modifier.clearAndSetSemantics { }) { picture() } }
        Box(Modifier.align(Alignment.BottomEnd).size(sign).background(MaterialTheme.colorScheme.primary, CircleShape), Alignment.Center) {
            Icon(painterResource(R.drawable.msg_addphoto), null, Modifier.size(sign * 2 / 3), tint = MaterialTheme.colorScheme.onPrimary)
        }
    }
}

@Composable
internal fun GroupAvatar(size: Dp) {
    Box(Modifier.size(size).background(MaterialTheme.colorScheme.primaryContainer, CircleShape), Alignment.Center) {
        Icon(painterResource(R.drawable.msg_groups), "Group", Modifier.size(size * .54f),
            tint = MaterialTheme.colorScheme.onPrimaryContainer)
    }
}

/** The picture that any chat has. With [badge], also the icon of the app it comes from. */
@Composable
internal fun ChatAvatar(row: JSONObject, size: Dp, badge: Boolean = true) {
    val group = (row.string("kind") == "group" || row.optBoolean("group")) &&
        row.optJSONObject("avatar")?.string("kind") != "image"
    Box(Modifier.size(size)) {
        if (isChannelRef(row.string("conversation_id"))) ChannelAvatar(size)
        else if (group) GroupAvatar(size) else FriendsAvatar(row.optJSONObject("avatar"), size)
        if (badge) AppBadge(row, size)
    }
}

/** The icon of the app that a chat comes from, at the corner of its picture. */
@Composable
internal fun BoxScope.AppBadge(row: JSONObject, size: Dp) {
    val app = row.optJSONObject("app") ?: return
    Box(Modifier.align(Alignment.BottomEnd).size(size * .4f + 3.dp)
        .background(MaterialTheme.colorScheme.surface, CircleShape), contentAlignment = Alignment.Center) {
        AppIcon(app.string("source"), app.string("name"), size * .4f, label = app.string("name"), icon = app.string("icon"))
    }
}
