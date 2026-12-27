package org.telegram.friends

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.json.JSONObject

/** A request in a linked app: somebody's to this person, or, [sentRequest], this person's to somebody. */
internal fun sentRequest(row: JSONObject) = isAppRequest(row.string("conversation_id")) && row.string("request_direction") == "outgoing"

/** The open requests of the linked app [app], in both directions. */
internal fun appRequests(list: JSONObject?, app: String) = dialogs(list, null)
    .filter { it.string("conversation_id").startsWith("request:$app:") && (incomingRequest(it) || sentRequest(it)) }

/** One of them under Contacts, with what is going on. */
@Composable
internal fun AppRequestRow(row: JSONObject, open: () -> Unit) =
    Row(Modifier.fillMaxWidth().clickable(onClick = open).heightIn(min = 58.dp).padding(start = 56.dp, end = 16.dp, top = 5.dp, bottom = 5.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(11.dp)) {
        ChatAvatar(row, 46.dp, badge = false)
        Column(Modifier.weight(1f)) {
            Text(row.string("title"), fontSize = 16.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
            row.string("subtitle").takeIf { it.isNotBlank() }?.let {
                Text(it, fontSize = 14.sp, color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
        }
    }

/** A request that this person sent in a linked app. [accepted] opens the chat, once there is one. */
@Composable
internal fun SentRequest(id: String, list: JSONObject?, ready: Boolean, back: () -> Unit, accepted: (String) -> Unit) {
    val scope = rememberCoroutineScope()
    var view by remember { mutableStateOf<JSONObject?>(null) }
    var gone by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val colors = MaterialTheme.colorScheme
    // What the list says is there at once, and stays while the row itself goes.
    val now = remember(list) { list?.entries("rows")?.firstOrNull { it.string("conversation_id") == id } }
    var row by remember { mutableStateOf(now) }
    LaunchedEffect(now) { if (now != null) row = now }
    val leave by rememberUpdatedState(back)
    val open by rememberUpdatedState(accepted)
    LaunchedEffect(id, ready) {
        if (!ready) return@LaunchedEffect
        try {
            watchChat(id, null) { _, next ->
                view = next
                gone = false
                next.string("open_conversation_id").takeIf { it.isNotBlank() }?.let { open(it) }
            }
        } catch (cancel: CancellationException) { throw cancel }
        catch (_: Exception) { gone = true }
    }
    // Removed on another device. An accepted one opens its chat first.
    LaunchedEffect(now == null, ready, list != null) {
        if (ready && list != null && now == null && row != null) { delay(2_000); leave() }
    }
    FeedbackWithoutPicture()
    val card = view?.optJSONObject("request")
    val name = card?.string("title").orEmpty().ifBlank { row?.string("title").orEmpty() }
    ProfilePage(name, false, back) {
        Column(Modifier.fillMaxWidth().weight(1f).verticalScroll(rememberScrollState()).padding(bottom = 20.dp)) {
            if (name.isNotBlank()) {
                val face = remember(card?.optJSONObject("avatar"), row, name) {
                    JSONObject().put("avatar", card?.optJSONObject("avatar") ?: row?.optJSONObject("avatar") ?: initialsAvatar(name))
                        .putOpt("app", row?.optJSONObject("app") ?: view?.optJSONObject("app"))
                }
                ProfileTop(name, card?.string("subtitle").orEmpty().ifBlank { row?.string("subtitle").orEmpty() }) {
                    GrowingPicture(photoPath(face.optJSONObject("avatar")), name, sign = { AppBadge(face, Sizes.profilePicture) }) {
                        FriendsAvatar(face.optJSONObject("avatar"), Sizes.profilePicture)
                    }
                }
            }
            val lines = listOf("text", "footnote").mapNotNull { card?.string(it)?.takeIf(String::isNotBlank) }
            // Only what is known here is offered: nothing is ever taken back over there.
            val actions = card?.entries("actions").orEmpty().filter { it.string("action") == "dismiss_request" }
            val said = error ?: card?.string("error")?.takeIf { it.isNotBlank() }
            Column(Modifier.padding(top = Sizes.cardGap).semantics { liveRegion = LiveRegionMode.Polite }, verticalArrangement = Arrangement.spacedBy(Sizes.cardGap)) {
                if (gone && view == null) Text("This request is no longer there.", Modifier.padding(horizontal = 30.dp), color = colors.onSurfaceVariant)
                if (said != null) Text(said, Modifier.padding(horizontal = 30.dp), color = colors.error)
                if (lines.isNotEmpty()) ContactSection {
                    for (line in lines) Text(line, Modifier.padding(horizontal = Sizes.rowSide, vertical = 12.dp), style = Texts.row)
                }
                if (actions.isNotEmpty()) ContactSection {
                    for (action in actions) ContactRow(action.string("label"), action.string("note"), tint = colors.primary, enabled = ready && !busy) {
                        busy = true
                        error = null
                        scope.launch {
                            try {
                                FriendsHost.call("dismiss_request", JSONObject().put("conversation_id", id))
                                leave()
                            } catch (_: TimeoutCancellationException) { error = "Couldn’t remove it. Try again." }
                            catch (cancel: CancellationException) { throw cancel }
                            catch (_: Exception) { error = "Couldn’t remove it. Try again." }
                            finally { busy = false }
                        }
                    }
                }
            }
        }
    }
}
