package org.telegram.friends

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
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

/** What can be put on a message of this chat. Null: any emoji. In a linked chat only what the other app is known to take. */
internal fun reactionsIn(chat: String, view: JSONObject?): List<String>? = when {
    view?.string("reaction_choices") == "any" -> null
    view?.optJSONArray("reaction_choices") != null -> view.strings("reaction_choices")
    isLinkedRef(chat) -> quick
    else -> null
}

private fun own(item: JSONObject) = item.entries("reactions").filter { it.optBoolean("mine") }.map { it.string("emoji") }

/** A double tap: puts the first reaction on a message, or takes it off again. */
internal fun firstReaction(item: JSONObject, choices: List<String>?, react: ((String) -> Unit)?): (() -> Unit)? {
    val emoji = quick.firstOrNull { choices == null || it in choices } ?: choices?.firstOrNull() ?: return null
    return if (react == null) null else ({ react(if (emoji in own(item)) "" else emoji) })
}

/** Over the menu of a message. [more] shows all the others. */
@Composable
internal fun QuickReactions(item: JSONObject, choices: List<String>?, more: () -> Unit, react: (String) -> Unit) {
    val mine = own(item)
    val usual = if (choices == null) quick else quick.filter { it in choices }.ifEmpty { choices.take(6) }
    Row(Modifier.padding(horizontal = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        for (emoji in mine.filter { it !in usual && it.length < 24 }.take(1) + usual) Box(Modifier.size(42.dp).clip(CircleShape)
            .background(if (emoji in mine) MaterialTheme.colorScheme.primary.copy(alpha = .18f) else Color.Transparent)
            .clickable { react(if (emoji in mine) "" else emoji) }.semantics { selected = emoji in mine }, Alignment.Center) {
            Text(emoji.asLabel(), fontSize = 22.sp)
        }
        if (choices == null || choices.any { it !in usual }) Box(Modifier.size(38.dp).clip(CircleShape).clickable(onClick = more)
            .semantics { contentDescription = "More reactions" }, Alignment.Center) {
            Icon(painterResource(R.drawable.msg_arrow_back), null, Modifier.size(22.dp).rotate(-90f), tint = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

/** Every emoji there is, or every one of [choices]. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun ReactionPicker(choices: List<String>?, close: () -> Unit, react: (String) -> Unit) {
    fun pick(emoji: String) {
        close()
        react(emoji)
    }
    ModalBottomSheet(onDismissRequest = close, sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = MaterialTheme.colorScheme.surface) {
        val place = Modifier.fillMaxWidth().height(400.dp)
        if (choices == null) EmojiGrid(place, choose = ::pick)
        else LazyVerticalGrid(GridCells.Adaptive(46.dp), place, contentPadding = PaddingValues(10.dp)) {
            items(choices) { emoji ->
                Box(Modifier.size(46.dp).clip(CircleShape).clickable { pick(emoji) }, Alignment.Center) { Text(emoji.asLabel(), fontSize = 27.sp) }
            }
        }
    }
}
