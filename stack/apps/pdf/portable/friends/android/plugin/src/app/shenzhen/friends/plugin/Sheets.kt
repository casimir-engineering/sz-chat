package app.shenzhen.friends.plugin

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Share
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CheckboxDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.RectangleShape
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import coil3.compose.AsyncImage
import coil3.request.ImageRequest
import coil3.svg.SvgDecoder
import org.json.JSONObject
import java.io.File

/** A row of the Friends list as an app's own screens use it (Send to a friend, Share with friends). */
data class FriendsPerson(
    /** The conversation's id: what [FriendsHost.sendFiles] takes. */
    val id: String,
    val name: String,
    /** The person's own devices ("You"). */
    val you: Boolean,
    /** As the list draws it: `kind` animal, image or initials, `color`, `initials`. */
    val avatar: JSONObject?,
    /** Connected now: nearby or online. */
    val reachable: Boolean,
    /** Takes files (friends and the person's own devices; not requests or people blocked). */
    val takesFiles: Boolean,
)

internal fun friendsPeople(list: JSONObject?): List<FriendsPerson> {
    val rows = list?.optJSONArray("rows") ?: return emptyList()
    val out = ArrayList<FriendsPerson>()
    for (i in 0 until rows.length()) {
        val r = rows.optJSONObject(i) ?: continue
        val kind = r.optJSONObject("route")?.optString("kind")
        out += FriendsPerson(
            id = r.optString("conversation_id"),
            name = r.optString("title"),
            you = r.optString("kind") == "you",
            avatar = r.optJSONObject("avatar"),
            reachable = kind == "local" || kind == "online",
            takesFiles = !r.isNull("drop_label") && !r.optBoolean("blocked"),
        )
    }
    // The person's own devices first, then friends in the list's order.
    return out.sortedBy { if (it.you) 0 else 1 }
}

private fun FriendsTheme.avatarShape(): Shape = when (shapes.avatar) {
    FriendsAvatarShape.Circle -> CircleShape
    FriendsAvatarShape.Rounded -> RoundedCornerShape(shapes.m)
    FriendsAvatarShape.Square -> RectangleShape
}

@Composable
private fun Dp.sp(): TextUnit = with(LocalDensity.current) { toSp() }

/** The body text size, as the panel shows it. */
@Composable
private fun FriendsTheme.body(): TextUnit = (type.fontSize ?: 14.dp).sp()

/** A person's avatar as the Friends list draws it: their animal, their photo, or initials on their colour. */
@Composable
fun FriendsAvatar(avatar: JSONObject?, size: Dp, ring: Boolean = false, theme: FriendsTheme = FriendsTheme.fromMaterial()) {
    val context = LocalContext.current
    val shape = theme.avatarShape()
    val color = runCatching { Color(android.graphics.Color.parseColor(avatar?.optString("color"))) }.getOrDefault(Color(0xFF7A8C92))
    val ringMod = if (ring) Modifier.border(1.5.dp, theme.colors.accent, shape).padding(3.dp) else Modifier
    Box(ringMod.size(size)) {
        val inner = if (ring) size - 6.dp else size
        val kind = avatar?.optString("kind")
        val svg = remember(avatar?.toString()) {
            if (kind == "animal") Animals.svg(avatar!!.optInt("set"), avatar.optInt("index"))?.toByteArray() else null
        }
        Box(
            Modifier.size(inner).clip(shape).background(if (svg != null) color.copy(alpha = 0.25f) else color),
            contentAlignment = Alignment.Center,
        ) {
            when {
                svg != null -> AsyncImage(
                    model = ImageRequest.Builder(context).data(svg).decoderFactory(SvgDecoder.Factory()).build(),
                    contentDescription = null, modifier = Modifier.size(inner * 0.8f),
                )
                kind == "image" && File(avatar!!.optString("path")).isFile -> AsyncImage(
                    model = File(avatar.optString("path")), contentDescription = null, modifier = Modifier.size(inner).clip(shape),
                )
                else -> Text(
                    avatar?.optString("initials").orEmpty(),
                    style = TextStyle(color = theme.colors.onColor, fontWeight = FontWeight.SemiBold, fontSize = (inner * 0.38f).sp()),
                )
            }
        }
    }
}

/**
 * Send to a friend: the person's own devices and their friends (a ring on those connected now), then Other apps.
 * Tapping a person closes the sheet and calls [onPick]; the app sends with [FriendsHost.sendFiles].
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun FriendsSendSheet(
    title: String,
    onPick: (FriendsPerson) -> Unit,
    onDismiss: () -> Unit,
    theme: FriendsTheme = FriendsTheme.fromMaterial(),
    otherApps: (() -> Unit)? = null,
    /** Shown when nobody takes files yet. */
    emptyText: String = "Add friends in Friends to send them files.",
    /** With [emptyText]: a button that opens Friends. */
    onOpenFriends: (() -> Unit)? = null,
) {
    val people by FriendsHost.people.collectAsState()
    val ready by FriendsHost.ready.collectAsState()
    val who = people.filter { it.takesFiles }
    val c = theme.colors
    val body = theme.body()
    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = c.sheet ?: c.surface, contentColor = c.ink, tonalElevation = 0.dp,
        shape = RoundedCornerShape(topStart = theme.shapes.xl, topEnd = theme.shapes.xl),
    ) {
        Column(Modifier.navigationBarsPadding().padding(bottom = 8.dp)) {
            Text(
                title, style = MaterialTheme.typography.titleLarge, color = c.ink, maxLines = 1, overflow = TextOverflow.Ellipsis,
                modifier = Modifier.padding(start = 24.dp, end = 24.dp, bottom = 16.dp),
            )
            Text(
                "Friends and your devices", style = MaterialTheme.typography.titleSmall, color = c.secondary,
                modifier = Modifier.padding(horizontal = 24.dp, vertical = 4.dp),
            )
            if (who.isEmpty()) {
                Column(Modifier.padding(horizontal = 24.dp, vertical = 8.dp)) {
                    Text(if (ready) emptyText else "Starting Friends…", style = TextStyle(fontSize = body), color = c.secondary)
                    if (ready && onOpenFriends != null) TextButton(
                        onClick = { onDismiss(); onOpenFriends() }, contentPadding = PaddingValues(0.dp),
                    ) { Text("Open Friends", color = c.accent) }
                }
            } else LazyRow(contentPadding = PaddingValues(horizontal = 16.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                items(who, key = { it.id }) { p ->
                    Column(
                        Modifier.width(80.dp).clip(RoundedCornerShape(theme.shapes.m))
                            .clickable { onDismiss(); onPick(p) }.padding(vertical = 8.dp),
                        horizontalAlignment = Alignment.CenterHorizontally,
                    ) {
                        FriendsAvatar(p.avatar, 64.dp, ring = p.reachable, theme = theme)
                        Spacer(Modifier.height(4.dp))
                        Text(
                            if (p.you) "Your devices" else p.name, style = MaterialTheme.typography.labelMedium, color = c.ink,
                            maxLines = 2, textAlign = TextAlign.Center, overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
            }
            if (otherApps != null) {
                Spacer(Modifier.height(8.dp))
                Row(
                    Modifier.fillMaxWidth().heightIn(min = 56.dp).clickable { onDismiss(); otherApps() }.padding(horizontal = 24.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Icon(Icons.Rounded.Share, null, tint = c.secondary)
                    Spacer(Modifier.width(16.dp))
                    Text("Other apps", style = MaterialTheme.typography.bodyLarge, color = c.ink)
                }
            }
        }
    }
}

/**
 * Choose friends (not the person's own devices): e.g. who can open a shared folder. [current] are those chosen
 * already (a ring and [currentNote] under their name); [onConfirm] gets the new choice, [onStop] ends it for all.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun FriendsPeopleSheet(
    title: String,
    onConfirm: (Set<String>) -> Unit,
    onDismiss: () -> Unit,
    theme: FriendsTheme = FriendsTheme.fromMaterial(),
    subtitle: String? = null,
    heading: String = "Who can open it",
    note: String? = null,
    current: Set<String> = emptySet(),
    currentNote: String = "Can open it now",
    confirmLabel: String = "Share",
    stopLabel: String? = "Stop sharing",
    onStop: (() -> Unit)? = null,
    emptyText: String = "Add friends in Friends first.",
    busy: Boolean = false,
) {
    val people by FriendsHost.people.collectAsState()
    val friends = people.filter { !it.you && it.takesFiles }
    var chosen by remember { mutableStateOf(current) }
    val c = theme.colors
    val body = theme.body()
    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = c.sheet ?: c.surface, contentColor = c.ink, tonalElevation = 0.dp,
        shape = RoundedCornerShape(topStart = theme.shapes.xl, topEnd = theme.shapes.xl),
    ) {
        Column(Modifier.navigationBarsPadding().padding(horizontal = 24.dp).padding(bottom = 16.dp)) {
            Text(title, style = MaterialTheme.typography.titleLarge, color = c.ink)
            if (subtitle != null) Text(
                subtitle, style = MaterialTheme.typography.bodySmall.copy(fontFamily = androidx.compose.ui.text.font.FontFamily.Monospace),
                color = c.secondary, maxLines = 1, overflow = TextOverflow.Ellipsis,
            )
            Spacer(Modifier.height(16.dp))
            Text(heading, style = MaterialTheme.typography.titleMedium, color = c.ink, modifier = Modifier.padding(bottom = 4.dp))
            if (friends.isEmpty()) Text(emptyText, style = TextStyle(fontSize = body), color = c.secondary, modifier = Modifier.padding(vertical = 12.dp))
            LazyColumn(Modifier.heightIn(max = 320.dp)) {
                items(friends, key = { it.id }) { p ->
                    val on = p.id in chosen
                    // One row: avatar, name, and its checkbox at the end of the same line (the whole row toggles).
                    Row(
                        Modifier.fillMaxWidth().heightIn(min = 56.dp).clip(RoundedCornerShape(theme.shapes.m))
                            .toggleable(on, role = Role.Checkbox) { chosen = if (it) chosen + p.id else chosen - p.id }
                            .padding(horizontal = 4.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        FriendsAvatar(p.avatar, 40.dp, ring = p.id in current, theme = theme)
                        Spacer(Modifier.width(16.dp))
                        Column(Modifier.weight(1f)) {
                            Text(p.name, style = TextStyle(fontSize = body), color = c.ink, maxLines = 1, overflow = TextOverflow.Ellipsis)
                            if (p.id in current) Text(currentNote, style = MaterialTheme.typography.bodySmall, color = c.accent)
                        }
                        Checkbox(
                            on, onCheckedChange = null,
                            colors = CheckboxDefaults.colors(checkedColor = c.accent, checkmarkColor = c.accentInk, uncheckedColor = c.secondary),
                        )
                    }
                }
            }
            if (note != null) {
                Spacer(Modifier.height(8.dp))
                Text(note, style = MaterialTheme.typography.bodySmall, color = c.secondary)
            }
            Spacer(Modifier.height(16.dp))
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                if (current.isNotEmpty() && stopLabel != null && onStop != null) TextButton(onClick = onStop, enabled = !busy) {
                    Text(stopLabel, color = c.error)
                }
                Spacer(Modifier.weight(1f))
                TextButton(onClick = onDismiss) { Text("Cancel", color = c.accent) }
                Button(
                    onClick = { onConfirm(chosen) },
                    enabled = !busy && chosen != current && (chosen.isNotEmpty() || current.isNotEmpty()),
                    shape = RoundedCornerShape(theme.shapes.button ?: theme.shapes.s),
                    colors = ButtonDefaults.buttonColors(
                        containerColor = c.accent, contentColor = c.accentInk,
                        // Material's disabled button: the text colour at 12 % behind, 38 % for the label, on any sheet colour.
                        disabledContainerColor = c.ink.copy(alpha = 0.12f), disabledContentColor = c.ink.copy(alpha = 0.38f),
                    ),
                ) { Text(confirmLabel) }
            }
        }
    }
}
