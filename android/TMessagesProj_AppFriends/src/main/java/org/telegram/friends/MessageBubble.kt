package org.telegram.friends

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.snap
import androidx.compose.animation.core.spring
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.json.JSONObject

// What the library says about a message without naming anyone. Its other labels can hold a name.
private val interfaceWords = setOf("Sending…", "Sent", "Not sent", "Delivered", "Cancelled", "Not delivered", "Accept", "Decline", "Try again",
    "Open", "Share…", "Locate", "Download", "Download here", "Get again")

private fun String.asKnownLabel() = if (this in interfaceWords) asLabel() else this

@Composable
internal fun QuotedText(text: String, limit: Int = 4, sender: String = "", open: (() -> Unit)? = null) {
    val color = LocalContentColor.current
    Row(Modifier.height(IntrinsicSize.Min).clip(RoundedCornerShape(6.dp)).background(color.copy(alpha = .09f))
        .then(if (open == null) Modifier else Modifier.clickable(onClickLabel = "Show this message", onClick = open)),
        verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.width(3.dp).fillMaxHeight().background(color.copy(alpha = .8f), CircleShape))
        Column(Modifier.padding(horizontal = 8.dp, vertical = 5.dp)) {
            if (sender.isNotBlank()) Text(sender, fontSize = 14.sp, lineHeight = 18.sp, fontWeight = FontWeight.SemiBold,
                maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(text, fontSize = 14.sp, lineHeight = 18.sp, maxLines = limit, overflow = TextOverflow.Ellipsis)
        }
    }
}

@Composable
private fun FileContent(item: JSONObject, pictured: Boolean, voice: Boolean) {
    // Under its picture, a photo that is here says nothing more.
    val name = mediaName(item)
    val here = item.string("state") in setOf("received", "delivered")
    if (!pictured && !voice) Text(name.ifBlank { item.optJSONObject("file")?.string("name").orEmpty() }, fontWeight = FontWeight.SemiBold,
        fontSize = LocalAppearance.current.textSize.sp, maxLines = 3, overflow = TextOverflow.Ellipsis)
    for (key in listOf("meta_label", "status_label")) {
        val line = item.string(key)
        if (line.isBlank() || key == "meta_label" && (pictured || name.isNotEmpty()) ||
            key == "status_label" && here && (pictured || name.isNotEmpty())) continue
        Text(line, fontSize = 13.sp)
    }
    item.optJSONObject("progress")?.let { progress ->
        if (!voice && !pictured && progress.optBoolean("determinate")) {
            LinearProgressIndicator(progress = { progress.optDouble("fraction", 0.0).toFloat().coerceIn(0f, 1f) },
                modifier = Modifier.width(180.dp).padding(vertical = 6.dp), color = LocalContentColor.current)
        }
    }
}

@Composable
internal fun MessageBubble(
    item: JSONObject,
    more: () -> Unit,
    live: Boolean,
    canReply: Boolean,
    onReply: (String) -> Unit,
    onForward: (Forwarded) -> Unit,
    onAction: (JSONObject) -> Unit,
    modifier: Modifier = Modifier,
    onInfo: (() -> Unit)? = null,
    onQuote: ((String) -> Unit)? = null,
    onReact: ((String) -> Unit)? = null,
    onDelete: (() -> Unit)? = null,
    onSelect: (() -> Unit)? = null,
    // Whether it is chosen, while messages are being chosen.
    selected: Boolean? = null,
    // Shows who wrote it.
    onSender: (() -> Unit)? = null,
    onCard: ((CardTap) -> Unit)? = null,
    // More for its menu.
    extra: List<MenuChoice> = emptyList(),
    // The private chat it is in, for the text of its voice messages.
    chat: String = "",
    // Asks again for a translation that didn't work.
    onTranslate: (() -> Unit)? = null,
    // What else belongs to this message, above its time.
    footer: (@Composable ColumnScope.() -> Unit)? = null,
    // Opens its file.
    onFile: (() -> Unit)? = null,
    // What it quotes, in the reader's language.
    quoteInYours: String = "",
) {
    val outgoing = item.string("direction") == "out"
    val file = item.string("kind") == "transfer"
    val colors = MaterialTheme.colorScheme
    if (!file && item.string("kind") != "message") {
        val label = item.string("label")
        Text((if (item.string("kind") == "day") label.asLabel() else label).ifBlank { item.string("text") }, modifier.fillMaxWidth().padding(8.dp),
            textAlign = TextAlign.Center, fontSize = 13.sp, color = colors.onSurfaceVariant)
        return
    }
    val messageSize = LocalAppearance.current.textSize
    val picture = remember(item) { messagePicture(item) }
    // A sent photo or voice note says so beside its time, like a sent text.
    val sent = if (outgoing && file && item.string("state") == "delivered" && (picture != null && isPhotoOrVideo(item) || mediaName(item).isNotEmpty()))
        item.string("status_label") else ""
    val status = item.optJSONObject("status")?.string("label").orEmpty().ifBlank { sent }
    val detail = listOf(if (item.optBoolean("edited")) "Edited" else "", status, item.string("time_label")).filter { it.isNotBlank() }.joinToString("  ")
        .let { if (status.isBlank() || status in interfaceWords) it.asLabel() else it }
    val highlight = if (item.optBoolean("highlighted") || selected == true) Modifier.background(colors.primary.copy(alpha = .15f)) else Modifier
    val quote = remember(item) { splitReply(item.string("text")) }
    val excerpt = remember(item) { replyExcerpt(item) }
    val forward = forwarded(item).takeIf { live }
    val replyAction: (() -> Unit)? = if (canReply && excerpt.isNotBlank()) ({ onReply(excerpt) }) else null
    val forwardAction: (() -> Unit)? = forward?.let { { onForward(it) } }
    val actions = item.entries("actions")
    val choices = supportedActions(item).size + transferOptions(item).size
    val hasMenu = extra.isNotEmpty() || copyText(item).isNotBlank() || onDelete != null || onReact != null || onInfo != null || replyAction != null || forwardAction != null || choices > 0
    var menu by remember { mutableStateOf(false) }
    val haptic = LocalHapticFeedback.current
    val currentReply by rememberUpdatedState(replyAction)
    var distance by remember { mutableFloatStateOf(0f) }
    var dragging by remember { mutableStateOf(false) }
    val offset by animateFloatAsState(distance, if (dragging) snap() else spring(), label = "Reply gesture")
    val gesture = if (replyAction == null) Modifier else Modifier.pointerInput(item.string("item_id")) {
        val threshold = 57.dp.toPx()
        detectHorizontalDragGestures(
            onDragStart = { dragging = true },
            onHorizontalDrag = { change, dx ->
                val before = distance
                distance = (distance - dx).coerceIn(0f, threshold * 1.35f)
                if (before < threshold && distance >= threshold) haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                if (distance > 0) change.consume()
            },
            onDragCancel = { dragging = false; distance = 0f },
            onDragEnd = {
                if (distance >= threshold) currentReply?.invoke()
                dragging = false
                distance = 0f
            },
        )
    }
    val quoted = item.optJSONObject("quote")
    val answered = quoted?.string("item_id").orEmpty()
    val pictured = picture != null && isPhotoOrVideo(item)
    val card = remember(item) { sharedCard(item) }
    val voice = remember(item) { isVoice(item) }
    val sticker = picture != null && isSticker(item)
    val words = if (file) item.string("caption").ifEmpty { voiceWords(item) } else if (card != null) card.string("caption") else quote?.body ?: item.string("text")
    val translation = item.optJSONObject("translation")
    val inYours = remember(item) { translated(item) }
    val both = translation?.optBoolean("uncertain") == true
    var original by remember(item.string("item_id")) { mutableStateOf(false) }
    val read = if (inYours.isEmpty() || both || original) words else inYours
    val quotedWords = quoted?.string("text").orEmpty().ifBlank { quote?.quote.orEmpty() }
    val links = remember(read) { messageLinks(read) }
    val context = androidx.compose.ui.platform.LocalContext.current
    val opening = actions.firstOrNull { canRunInline(it) && it.string("action") in setOf("open", "open_file", "accept_offer") }
    val reactions = item.entries("reactions")
    Box(modifier.fillMaxWidth().then(highlight).then(if (selected == null) gesture else Modifier),
        contentAlignment = if (outgoing) Alignment.CenterEnd else Alignment.CenterStart) {
        if (offset > 0) {
            Icon(painterResource(R.drawable.msg_reply_small), null, Modifier.align(Alignment.CenterEnd)
                .alpha((offset / 100f).coerceIn(0f, 1f)).padding(end = 10.dp).size(30.dp)
                .background(colors.surface, CircleShape).padding(5.dp), tint = colors.primary)
        }
        Box(Modifier.graphicsLayer { translationX = -offset }) {
            Surface(shape = bubbleShape(outgoing),
                color = if (sticker) androidx.compose.ui.graphics.Color.Transparent else if (outgoing) colors.primaryContainer else colors.surfaceVariant,
                contentColor = if (outgoing) colors.onPrimaryContainer else colors.onSurface) {
                Column(Modifier.widthIn(max = 310.dp)
                    .semantics {
                        customActions = listOfNotNull(
                            onInfo?.let { CustomAccessibilityAction("Info") { it(); true } },
                            replyAction?.let { CustomAccessibilityAction("Reply") { it(); true } },
                            forwardAction?.let { CustomAccessibilityAction("Forward") { it(); true } },
                        ) + links.map { CustomAccessibilityAction("Open ${it.address}") { openLink(context, it.address); true } }
                    }
                    .combinedClickable(enabled = hasMenu, onClickLabel = if (onFile != null && !voice && !sticker) "Open" else "Message options",
                        onLongClickLabel = "Message options", onLongClick = { menu = true },
                        onClick = { if (onFile != null && !voice && !sticker) onFile() else menu = true })
                    .padding(horizontal = 12.dp, vertical = 7.dp)) {
                    item.string("sender").takeIf { it.isNotBlank() }?.let { name ->
                        Text(name, if (onSender == null) Modifier else Modifier.clickable(onClickLabel = "Show profile", onClick = onSender),
                            fontWeight = FontWeight.SemiBold, color = colors.primary, fontSize = 14.sp,
                            maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                    if (quoted != null || quote != null) QuotedText(
                        if (quoteInYours.isEmpty() || both || original) quotedWords else quoteInYours, sender = quoted?.string("sender").orEmpty(),
                        open = if (answered.isEmpty() || onQuote == null) null else ({ onQuote(answered) }))
                    if (file) {
                        if (sticker) StickerContent(picture!!) { menu = hasMenu }
                        else if (picture != null) PictureContent(item, picture, opening?.let { { onAction(it) } } ?: onFile) { menu = hasMenu }
                        if (voice) VoiceContent(item, outgoing, opening?.takeIf { it.string("action") == "accept_offer" }?.let { { onAction(it) } })
                        // A sticker comes by itself and quickly, so nothing needs saying meanwhile.
                        if (!sticker || item.optJSONObject("progress") == null) FileContent(item, pictured, voice)
                        if (read.isNotBlank()) MessageWords(read, links, messageSize, outgoing) { menu = hasMenu }
                    } else {
                        if (read.isNotEmpty()) {
                            if (quoted != null || quote != null) Spacer(Modifier.height(5.dp))
                            MessageWords(read, links, messageSize, outgoing) { menu = hasMenu }
                        }
                        if (card != null) SharedCard(item, card, onCard) { menu = hasMenu }
                    }
                    if (both && inYours.isNotEmpty()) {
                        HorizontalDivider(Modifier.padding(vertical = 6.dp), thickness = .5.dp, color = LocalContentColor.current.copy(alpha = .3f))
                        MessageWords(inYours, remember(inYours) { messageLinks(inYours) }, messageSize, outgoing) { menu = hasMenu }
                    }
                    if (translation != null) TranslationLine(translation, original, { original = !original }) { onTranslate?.invoke() }
                    if (voice && chat.isNotEmpty()) VoiceLine(chat, item)
                    // Keep the main task visible. Destructive choices stay in
                    // the menu and go through the same confirmation logic.
                    val primary = actions.filter { canRunInline(it) &&
                        !((pictured || voice) && it.string("action") in setOf("open", "open_file")) }
                    if (primary.isNotEmpty()) {
                        Row(horizontalArrangement = Arrangement.spacedBy(18.dp)) {
                            primary.forEach { entry ->
                                Text(entry.string("label").asKnownLabel(), fontWeight = FontWeight.SemiBold,
                                    modifier = Modifier.clickable { onAction(entry) }.padding(vertical = 9.dp))
                            }
                            if (primary.any { it.string("action") == "accept_offer" }) {
                                supportedActions(item).firstOrNull { it.string("action") == "decline_offer" }?.let { entry ->
                                    Text(entry.string("label").asKnownLabel(), modifier = Modifier.clickable { onAction(entry) }.padding(vertical = 9.dp))
                                }
                            }
                        }
                    }
                    if (reactions.isNotEmpty()) FlowRow(Modifier.padding(top = 5.dp, bottom = 3.dp), Arrangement.spacedBy(6.dp), Arrangement.spacedBy(5.dp)) {
                        for (reaction in reactions) {
                            val mine = reaction.optBoolean("mine")
                            val emoji = reaction.string("emoji")
                            Text(if (reaction.optInt("count") > 1) "$emoji ${reaction.optInt("count")}" else emoji, Modifier
                                .clip(CircleShape).background(if (mine) colors.primary.copy(alpha = .28f)
                                    else LocalContentColor.current.copy(alpha = .1f))
                                .then(if (onReact == null) Modifier else Modifier.clickable { onReact(if (mine) "" else emoji) })
                                .padding(horizontal = 9.dp, vertical = 3.dp), fontSize = 14.sp)
                        }
                    }
                    footer?.invoke(this)
                    Row(Modifier.align(Alignment.End).then(if (sticker) Modifier.background(colors.surface.copy(alpha = .7f), CircleShape)
                        .padding(horizontal = 8.dp, vertical = 1.dp) else Modifier), verticalAlignment = Alignment.CenterVertically) {
                        if (detail.isNotBlank()) Text(detail, Modifier.weight(1f, fill = false), fontSize = 12.sp,
                            color = LocalContentColor.current.copy(alpha = .82f))
                        // What every sent message can do needs no sign. A long press shows it.
                        if (supportedActions(item).count { it.string("action") !in setOf("recall_message", "edit_message") } +
                            transferOptions(item).size > primary.size && !pictured) {
                            Icon(painterResource(R.drawable.ic_ab_other), if (file) "File options" else "Message options",
                                Modifier.padding(start = 4.dp).size(22.dp))
                        }
                    }
                }
            }
            ActionMenu(menu, { menu = false }, item, replyAction, forwardAction, onAction, more, onInfo, onReact, onDelete, onSelect,
                if (inYours.isEmpty()) extra else listOf(MenuChoice("Copy translation", R.drawable.msg_copy) { copyPrivateText(context, "Message", inYours) }) + extra)
        }
        // Over everything, so that no link or picture opens meanwhile.
        if (selected != null) Box(Modifier.matchParentSize().semantics { contentDescription = excerpt }.toggleable(selected) { onSelect?.invoke() })
    }
}
