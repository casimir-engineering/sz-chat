package org.telegram.friends

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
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
    val group = row.string("kind") == "group" ||
        row.optBoolean("group") && row.optJSONObject("avatar")?.string("kind") != "image"
    val app = row.optJSONObject("app")
    Box(Modifier.size(size)) {
        if (group) GroupAvatar(size) else FriendsAvatar(row.optJSONObject("avatar"), size)
        if (app != null && badge) Box(Modifier.align(Alignment.BottomEnd).size(size * .4f + 3.dp)
            .background(MaterialTheme.colorScheme.surface, CircleShape), contentAlignment = Alignment.Center) {
            AppIcon(app.string("source"), app.string("name"), size * .4f, label = app.string("name"), icon = app.string("icon"))
        }
    }
}
