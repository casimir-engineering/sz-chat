package org.telegram.friends

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.grid.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.json.JSONObject

private val quick = listOf("👍", "❤️", "😂", "😮", "😢", "🙏")
private val channelQuick = listOf("👀", "✅", "👍", "❤️", "😂", "🎉")
private const val privateNote = "Only on this device"

/** Null [allowed] means any emoji. A local mark and a reaction visible to others have distinct actions. */
internal class ReactionChoices(val allowed: List<String>? = null, val local: Boolean = false, channel: Boolean = false) {
    val usual = (if (channel) channelQuick else quick).filter { allowed == null || it in allowed }
    fun mine(item: JSONObject) = item.entries("reactions").filter { it.optBoolean("mine") && it.optBoolean("local") == local }
        .map { it.string("emoji") }
}

internal fun reactionsIn(chat: String, view: JSONObject?): ReactionChoices {
    val allowed = when {
        view?.string("reaction_choices") == "any" -> null
        view?.optJSONArray("reaction_choices") != null -> view.strings("reaction_choices").filter(String::isNotBlank).distinct()
        isLinkedRef(chat) -> quick
        else -> null
    }
    return ReactionChoices(allowed, view?.optBoolean("reactions_local") == true, isChannelRef(chat))
}

/** A double tap: puts the first reaction on a message, or takes it off again. */
internal fun firstReaction(item: JSONObject, choices: ReactionChoices, react: ((String) -> Unit)?): (() -> Unit)? {
    val emoji = choices.usual.firstOrNull() ?: choices.allowed?.firstOrNull() ?: return null
    return if (react == null) null else ({ react(if (emoji in choices.mine(item)) "" else emoji) })
}

/** Keep the expand button inside the popup on small screens, even after picking an unusual reaction. */
@Composable
internal fun QuickReactions(item: JSONObject, choices: ReactionChoices, more: () -> Unit, react: (String) -> Unit) {
    val mine = choices.mine(item)
    val all = choices.allowed
    val width = (chatWidth() - 36.dp).coerceIn(120.dp, 280.dp)
    val slots = (width.value / 40).toInt()
    val expand = all == null || all.size > slots
    val visible = (mine.filter { it.length < 24 && (all == null || it in all) } + choices.usual + all.orEmpty())
        .distinct().take(slots - if (expand) 1 else 0)
    if (visible.isEmpty() && !expand) return
    Row(Modifier.width(width).padding(horizontal = 4.dp), verticalAlignment = Alignment.CenterVertically) {
        for (emoji in visible) Box(Modifier.weight(1f).height(44.dp).clip(CircleShape)
            .background(if (emoji in mine) MaterialTheme.colorScheme.primary.copy(alpha = .18f) else Color.Transparent)
            .clickable(onClickLabel = if (emoji in mine) "Remove reaction" else "React") { react(if (emoji in mine) "" else emoji) }
            .semantics { selected = emoji in mine }, Alignment.Center) {
            Text(emoji.asLabel(), fontSize = 22.sp, maxLines = 1)
        }
        if (expand) Box(Modifier.weight(1f).height(44.dp).clip(CircleShape).clickable(onClick = more)
            .semantics { contentDescription = "More reactions" }, Alignment.Center) {
            Icon(painterResource(R.drawable.msg_arrow_back), null, Modifier.size(22.dp).rotate(-90f), tint = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
    if (choices.local) Text(privateNote, Modifier.padding(horizontal = Sizes.menuSide, vertical = 4.dp),
        style = Texts.rowDetail, color = MaterialTheme.colorScheme.onSurfaceVariant)
}

internal typealias ReactTo = (emoji: String, local: Boolean) -> Unit

internal fun canReactTo(item: JSONObject): Boolean =
    item.string("kind") in setOf("message", "transfer") && item.string("item_id").isNotBlank() &&
        !item.optBoolean("mark") && !notSent(item) && !waitingToSend(item) &&
        item.entries("actions").none { it.string("action") == "retry_item" }

@Composable
internal fun ReactionChips(item: JSONObject, choices: ReactionChoices, react: ReactTo?, modifier: Modifier, photo: Boolean = false) {
    val reactions = item.entries("reactions")
    if (reactions.isEmpty()) return
    val colors = MaterialTheme.colorScheme
    val chips = @Composable {
        for (entry in reactions) {
            val label = reactionLabel(entry) ?: continue
            val mine = entry.optBoolean("mine")
            val local = entry.optBoolean("local")
            val emoji = entry.string("emoji")
            val enabled = react != null && (local || !choices.local && (mine || choices.allowed == null || emoji in choices.allowed))
            val background = when {
                mine -> colors.primary
                photo -> Color.Black.copy(alpha = .66f)
                else -> LocalContentColor.current.copy(alpha = .1f)
            }
            val ink = if (mine) colors.onPrimary else if (photo) Color.White else LocalContentColor.current
            val what = if (local) "$label · $privateNote" else label
            Text(if (local && photo) "$label 🔒" else what, Modifier.clip(CircleShape).background(background)
                .semantics { selected = mine; if (local && photo) contentDescription = what }
                .then(if (!enabled) Modifier else Modifier.clickable(onClickLabel = if (mine) "Remove reaction" else "React") {
                    react?.invoke(if (mine) "" else emoji, local)
                }).padding(horizontal = 8.dp, vertical = 4.dp),
                color = ink, fontSize = if (local || photo) 13.sp else 15.sp, maxLines = 1)
        }
    }
    if (photo) Row(modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(4.dp)) { chips() }
    else FlowRow(modifier, Arrangement.spacedBy(6.dp), Arrangement.spacedBy(5.dp)) { chips() }
}

/** Every emoji there is, or every one of [choices]. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun ReactionPicker(item: JSONObject, options: ReactionChoices, close: () -> Unit, react: (String) -> Unit) {
    val choices = options.allowed
    val mine = options.mine(item)
    fun pick(emoji: String) {
        close()
        react(if (emoji in mine) "" else emoji)
    }
    ModalBottomSheet(onDismissRequest = close, sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = MaterialTheme.colorScheme.surface) {
        if (options.local) Text(privateNote, Modifier.padding(horizontal = 16.dp, vertical = 4.dp), style = Texts.rowDetail)
        val place = Modifier.fillMaxWidth().height(400.dp)
        if (choices == null) EmojiGrid(place, choose = ::pick)
        else LazyVerticalGrid(GridCells.Adaptive(46.dp), place, contentPadding = PaddingValues(10.dp)) {
            items(choices) { emoji ->
                Box(Modifier.size(46.dp).clip(CircleShape).clickable { pick(emoji) }, Alignment.Center) { Text(emoji.asLabel(), fontSize = 27.sp) }
            }
        }
    }
}
