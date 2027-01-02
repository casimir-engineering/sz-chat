package org.telegram.friends

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.snap
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.LocalIndication
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.interaction.MutableInteractionSource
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
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.json.JSONObject

// What the library says about a message without naming anyone. Its other labels can hold a name.
private val interfaceWords = setOf("Sending…", "Sent", "Not sent", "Delivered", "Cancelled", "Not delivered", "Accept", "Decline", "Try again",
    "Open", "Share…", "Locate", "Download", "Download here", "Get again")

internal fun String.asKnownLabel() = if (this in interfaceWords) asLabel() else this

@Composable
internal fun QuotedText(text: String, limit: Int = 4, sender: String = "", outgoing: Boolean? = null, open: (() -> Unit)? = null, menu: () -> Unit = {}) {
    val ink = LocalContentColor.current
    val color = when (outgoing) { null -> ink; true -> Tones.quoteOut.now; false -> Tones.quoteIn.now }
    val named = when (outgoing) { null -> ink; true -> Tones.quoteNameOut.now; false -> Tones.quoteNameIn.now }
    Row(Modifier.height(IntrinsicSize.Min).clip(RoundedCornerShape(6.dp)).background(color.copy(alpha = .09f))
        .then(if (open == null) Modifier else Modifier.combinedClickable(onClickLabel = "Show this message",
            onLongClickLabel = "Message options", onLongClick = menu, onClick = open)),
        verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.width(3.dp).fillMaxHeight().background(color))
        Column(Modifier.padding(horizontal = 8.dp, vertical = 5.dp)) {
            if (sender.isNotBlank()) Text(sender, color = named, fontSize = 14.sp, lineHeight = 18.sp, fontWeight = Texts.strong,
                maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(remember(text) { previewWords(text) }, fontSize = 14.sp, lineHeight = 18.sp, maxLines = limit, overflow = TextOverflow.Ellipsis)
        }
    }
}

// Whoever reacts can send any text for it. Only a short one is shown.
internal fun reactionLabel(reaction: JSONObject): String? {
    val emoji = previewWords(reaction.string("emoji")).filterNot(Char::isWhitespace).ifEmpty { return null }
    val short = if (emoji.any { it.isLetterOrDigit() } && emoji.length > 14) emoji.take(13) + "…" else emoji
    return if (reaction.optInt("count") > 1) "$short ${reaction.optInt("count")}" else short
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
            // The button of a voice message shows that it is coming.
            key == "status_label" && (voice && item.string("state") == "receiving" || notSent(item) ||
                // The clock beside the time says so.
                item.string("direction") == "out" && line == "Sending…") ||
            key == "status_label" && here && (pictured || name.isNotEmpty() || item.string("direction") == "out")) continue
        Text(line, fontSize = 13.sp)
    }
    item.optJSONObject("progress")?.let { progress ->
        if (!voice && !pictured && progress.optBoolean("determinate")) {
            LinearProgressIndicator(progress = { progress.optDouble("fraction", 0.0).toFloat().coerceIn(0f, 1f) },
                modifier = Modifier.width(180.dp).padding(vertical = 6.dp), color = LocalContentColor.current)
        }
    }
}

// The library leaves the time out where one message soon follows another.
private fun timeOf(item: JSONObject) = item.string("time_label").ifEmpty { item.optLong("sent_ms").let { if (it > 0) clockLabel(it) else "" } }

/** Under a message: whether it arrived, unless a sign says so ([told]), and when it was sent. */
internal fun messageDetail(item: JSONObject, told: Boolean = true): String {
    // A sent photo or voice note says so beside its time, like a sent text.
    val sent = if (item.string("direction") == "out" && item.string("kind") == "transfer" && item.string("state") == "delivered" &&
        (mediaName(item).isNotEmpty() || isPhotoOrVideo(item) && messagePicture(item, thumbnailSizeFirst = true) != null))
        item.string("status_label") else ""
    // What didn't go out has a line of its own under the message.
    val status = if (told && !notSent(item)) item.optJSONObject("status")?.string("label").orEmpty().ifBlank { sent } else ""
    return listOf(if (item.optBoolean("edited")) "Edited" else "", status, timeOf(item)).filter { it.isNotBlank() }.joinToString("  ")
        .let { if (status.isBlank() || status in interfaceWords) it.asLabel() else it }
}

@OptIn(ExperimentalLayoutApi::class)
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
    // Finds the message it answers, where it doesn't name it.
    findQuote: (suspend (JSONObject) -> String?)? = null,
    quoteUnavailable: (() -> Unit)? = null,
    onReact: ReactTo? = null,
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
    // A tap gets its file without a question.
    oneTap: Boolean = false,
    // Asks again for a translation that didn't work.
    onTranslate: (() -> Unit)? = null,
    // What else belongs to this message, above its time.
    footer: (@Composable ColumnScope.() -> Unit)? = null,
    // Among those that the same person sent in a row.
    place: Place = Place.ALONE,
    // Only its picture, as one of several in the frame of an album.
    inAlbum: Boolean = false,
    // What can be put on it. Null: any emoji.
    choices: ReactionChoices = ReactionChoices(),
    // Opens its file.
    onFile: (() -> Unit)? = null,
    openPicture: ((BubblePicture) -> Unit)? = null,
    // What it quotes, in the reader's language.
    quoteInYours: String = "",
    // What the chat is searched for.
    found: Found? = null,
    // The whole chat is translated: the bar at the top says so, not every message.
    chatTranslated: Boolean = false,
    // What stands below it, outside of its bubble.
    under: (@Composable () -> Unit)? = null,
) {
    val outgoing = item.string("direction") == "out"
    val file = item.string("kind") == "transfer"
    val colors = MaterialTheme.colorScheme
    if (item.string("event") == "call") { CallLine(item, chat.takeIf { live && selected == null }, modifier); return }
    if (!file && item.string("kind") != "message") {
        val label = item.string("label")
        ServiceLine((if (item.string("kind") == "day") label.asLabel() else label).ifBlank { item.string("text") }, modifier)
        return
    }
    val messageSize = LocalAppearance.current.textSize
    val picture = remember(item) { messagePicture(item, thumbnailSizeFirst = true) }
    val marked = item.optBoolean("highlighted")
    // The mark after a jump fades away.
    val mark by animateFloatAsState(if (marked) 1f else 0f, if (marked) snap() else tween(400), label = "Found")
    val highlight = if (mark > 0f || selected == true) Modifier.background(colors.primary.copy(alpha = if (selected == true) .15f else .15f * mark)) else Modifier
    val quote = remember(item) { splitReply(item.string("text")) }
    val excerpt = remember(item) { replyExcerpt(item) }
    val forward = forwarded(item).takeIf { live }
    val replyAction: (() -> Unit)? = if (canReply && excerpt.isNotBlank()) ({ onReply(excerpt) }) else null
    val forwardAction: (() -> Unit)? = forward?.let { { onForward(it) } }
    val actions = remember(item) { item.entries("actions") }
    val supported = remember(item) { supportedActions(item, actions) }
    val extraOptions = remember(item) { transferOptions(item, actions).size }
    val offered = supported.size + extraOptions
    val hasMenu = extra.isNotEmpty() || copyText(item).isNotBlank() || onDelete != null || onReact != null || onInfo != null || replyAction != null || forwardAction != null || offered > 0
    var menu by remember { mutableStateOf(false) }
    var heldPlace by remember { mutableStateOf<MessagePlace?>(null) }
    val hold = { place: MessagePlace -> heldPlace = place; menu = hasMenu }
    val haptic = LocalHapticFeedback.current
    val choose: ((String) -> Unit)? = onReact?.let { action -> { emoji -> action(emoji, choices.local) } }
    val doubleTap: (() -> Unit)? = firstReaction(item, choices, choose)?.let { react ->
        { haptic.performHapticFeedback(HapticFeedbackType.LongPress); react() }
    }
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
    val pictured = picture != null && isPhotoOrVideo(item)
    val card = remember(item) { sharedCard(item) }
    // One that is too big to come has nothing to play or load.
    val voice = remember(item) { isVoice(item) && !item.optBoolean("too_big") }
    val coming = remember(item) { coming(item) }
    val awaited = remember(item) { comingSticker(item) }
    val still = picture ?: awaited
    val sticker = still != null && isSticker(item)
    val drawn = if (sticker) stickerSize(still!!) else null
    val timeOn = drawn != null && fitsOnSticker(item, drawn.height)
    val words = if (coming != null) coming.string("caption") else if (file) item.string("caption").ifEmpty { voiceWords(item) } else if (card != null) card.string("caption") else quote?.body ?: item.string("text")
    val translation = item.optJSONObject("translation")
    val inYours = remember(item) { translated(item) }
    val both = translation?.optBoolean("uncertain") == true
    var chosen by remember(item.string("item_id")) { mutableStateOf(false) }
    // The match shows the text that has the words. Afterwards the message is as it was.
    var searching by remember(item.string("item_id"), found?.terms) { mutableStateOf<Boolean?>(null) }
    val here = found?.item == item.string("item_id")
    val other = remember(item, words, chosen, found) {
        here && !both && inYours.isNotEmpty() && !found!!.within(if (chosen) words else inYours) && found.within(if (chosen) inYours else words)
    }
    val original = (if (found == null) null else searching) ?: (chosen != other)
    fun flip() { if (found == null) chosen = !original else searching = !original }
    val read = if (inYours.isEmpty() || both || original) words else inYours
    // It has just come, and its translation is on the way: for a moment there are lines where the words will be.
    val arriving = translation?.string("state") == "waiting" && translation.optBoolean("new") && !(here && found!!.within(words))
    val quiet = arriving || chatTranslated && !both && translation?.string("state") == "ready"
    val quotedWords = quoted?.string("text").orEmpty().ifBlank { quote?.quote.orEmpty() }
    val key = item.string("item_id")
    val shown = wordsShown(key)
    val places = remember(item) { placesOf(item) }
    val placesInYours = remember(item) { placesOf(translation) }
    val placesRead = if (inYours.isEmpty() || both || original) places else placesInYours
    val links = remember(read, placesRead, shown) { messageParts(read, placesRead).flatMap { part -> part.links.filter { shown || !part.hides(it) } } }
    val context = androidx.compose.ui.platform.LocalContext.current
    val opening = actions.firstOrNull {
        val name = it.string("action")
        canRunInline(it) && (name == "open" || name == "open_file" || name in downloads)
    }
    // A picture opens, or comes first. Its menu is for a long press.
    val seen = pictured || sticker
    val tap: (() -> Unit)? = if (voice || sticker) null else if (picture == null) onFile else opening?.let { { onAction(it) } } ?: onFile
    val resend = if (!notSent(item)) null else actions.firstOrNull { it.string("action") == "retry_item" && canRunInline(it) }?.takeIf { live && selected == null }
        ?.let { { onAction(it) } }
    val remove = onDelete?.takeIf { selected == null }
    if (inAlbum) {
        val asked = LocalAlbumMenu.current
        val place = LocalAlbumPlace.current
        Box {
            val retryLabel = opening?.takeIf {
                picture != null && tap != null && item.string("state") == "failed" && !notSent(item) && it.string("action") in downloads
            }?.let { actionLabel(item, it) }
            AlbumPhoto(item, selected, onSelect, tap, retryLabel, doubleTap, choices, onReact) { menu = hasMenu }
            if (selected == null && notSent(item)) FailedMark(Modifier.align(Alignment.TopEnd).padding(6.dp), resend, remove)
            ActionMenu(menu || hasMenu && asked?.value == key, { menu = false; asked?.value = null; place?.value = null }, item, replyAction, forwardAction, onAction, more, onInfo, onReact, onDelete, onSelect, extra, choices,
                place?.value)
        }
        return
    }
    // A photo or voice message that a tap gets, without a question.
    val waits = item.optJSONObject("get") != null
    val reactions = item.entries("reactions")
    val again = loadAgain(item, actions)
    // What a tap on the empty place or on Play does needs no button.
    fun byTap(action: JSONObject) = when (action.string("action")) {
        "load_item" -> coming != null
        "accept_offer" -> voice && (waits || oneTap)
        "fetch_from_friend", "fetch_from_device" -> voice
        "cancel_transfer" -> voice && !outgoing // Still in its menu.
        "open", "open_file" -> voice
        "retry_item" -> notSent(item) // Under it.
        else -> false
    }
    // Native sticker artwork has no tap-to-get action. Keep its explicit acceptance visible.
    val stickerNeedsAccept = sticker && waits && !outgoing && !hasFile(item) && live && selected == null
    val primary = actions.filter {
        val name = it.string("action")
        canRunInline(it) && (!waits || stickerNeedsAccept && name == "accept_offer") &&
            !byTap(it) && !(pictured && (name == "open" || name == "open_file"))
    }
    // What every sent message can do needs no sign. A long press shows it.
    val offers = supported.count {
        val name = it.string("action")
        name != "recall_message" && name != "edit_message" && !byTap(it)
    } + extraOptions > primary.size && !pictured
    // The time stands on the last line of the words where nothing follows them.
    val call = remember(item, oneTap) { if (oneTap) writtenCall(item) else null }
    val ending = read.isNotBlank() && call == null && !(both && inYours.isNotEmpty()) && (translation == null || quiet) && !(voice && chat.isNotEmpty()) && card == null &&
        primary.isEmpty() && reactions.isEmpty() && footer == null && !offers && item.optJSONObject("partial") == null
    // Or beside the reactions, where those come last.
    val reacted = reactions.isNotEmpty() && footer == null && !offers
    val large = if (file || card != null) null else remember(read) { largeEmoji(read) }
    val bare = sticker || large != null && quoted == null && quote == null
    val failed = notSent(item)
    val named = !outgoing && item.string("sender").isNotBlank()
    WithUnder(modifier, under) {
    Box(Modifier.fillMaxWidth().then(highlight).padding(top = if (place.first) 5.dp else 0.dp).then(if (selected == null) gesture else Modifier),
        contentAlignment = if (outgoing) Alignment.CenterEnd else Alignment.CenterStart) {
        if (offset > 0) {
            Icon(painterResource(R.drawable.msg_reply_small), null, Modifier.align(Alignment.CenterEnd)
                .alpha((offset / 100f).coerceIn(0f, 1f)).padding(end = 10.dp).size(30.dp)
                .background(colors.surface, CircleShape).padding(5.dp), tint = colors.primary)
        }
        if (named && place.last) SenderPicture(item, Modifier.align(Alignment.BottomStart).padding(start = 4.dp), onSender)
        Box(Modifier.padding(start = if (named) SENDER + 4.dp else 0.dp).graphicsLayer { translationX = -offset }) {
            if (failed) FailedMark(Modifier.align(Alignment.BottomStart).offset(x = (-26).dp, y = (-4).dp), resend, remove)
            val touch = remember { MutableInteractionSource() }
            Bubble(bubbleShape(outgoing, place), touch = touch,
                color = if (bare) androidx.compose.ui.graphics.Color.Transparent else if (outgoing) colors.primaryContainer else colors.surfaceVariant,
                ink = if (bare) colors.onSurface else if (outgoing) Tones.messageOut.now else Tones.messageIn.now) {
                // Words may go as far as the original's: up to 80 dp less than the chat is wide.
                Column(Modifier.widthIn(max = if (file || card != null) 310.dp + TAIL else chatWidth() - 80.dp + 22.dp + TAIL - if (named) SENDER + 4.dp else 0.dp)
                    .semantics {
                        customActions = listOfNotNull(
                            onInfo?.let { CustomAccessibilityAction("Info") { it(); true } },
                            replyAction?.let { CustomAccessibilityAction("Reply") { it(); true } },
                            forwardAction?.let { CustomAccessibilityAction("Forward") { it(); true } },
                        ) + links.map { link -> link.place?.let { place -> CustomAccessibilityAction("Open ${place.text} in maps") { openPlace(context, place); true } } ?: link.let { CustomAccessibilityAction(if (it.address.startsWith("tel:")) "Call ${it.address.drop(4)}" else "Open ${doubtful(it.address) ?: it.address}") { openLink(context, it.address); true } } }
                    }
                    .combinedClickable(touch, LocalIndication.current, enabled = hasMenu, onClickLabel = if (tap != null) "Open" else if (seen) null else "Message options",
                        onLongClickLabel = "Message options", onLongClick = { menu = true },
                        onDoubleClick = doubleTap,
                        onClick = { if (tap != null) tap() else if (!seen) menu = true })
                    .padding(bubblePadding(outgoing, sticker))) {
                    val last = remember(read, ending, reacted) { LastLine() }
                    val timed = (ending || reacted) && !bare && large == null
                    val said = @Composable { Box(Modifier.arriving(arriving, messageSize)) {
                        if (call != null) WrittenCallLine(call, outgoing)
                        else if (large != null) Text(large.text, fontSize = large.size.sp)
                        else MessageWords(read, key, messageSize, outgoing, if (ending) last else null, found?.takeIf { it.within(read) }, placesRead, hold) { menu = hasMenu }
                    } }
                    WithTime(if (timed) last else null, { MessageEnd(item, outgoing) }) {
                    item.string("sender").takeIf { it.isNotBlank() && place.first }?.let { name ->
                        OnlyItself { Text(name, if (onSender == null) Modifier else Modifier.clickable(onClickLabel = "Show profile", onClick = onSender),
                            fontWeight = Texts.strong, color = personColor(item), fontSize = 14.sp,
                            maxLines = 1, overflow = TextOverflow.Ellipsis) }
                    }
                    if (quoted != null || quote != null) QuotedText(
                        if (quoteInYours.isEmpty() || both || original) quotedWords else quoteInYours, sender = quoted?.string("sender").orEmpty(), outgoing = outgoing,
                        open = onQuote?.let { quoteTap(item, it, findQuote, quoteUnavailable ?: { menu = hasMenu }) }) { menu = hasMenu }
                    if (drawn != null) Box {
                        StickerContent(item, still!!, drawn, doubleTap, { again?.let(onAction) }) { menu = hasMenu }
                        if (timeOn) TimeOnSticker(item)
                    }
                    if (file) {
                        if (sticker) Unit
                        else if (picture != null) Box {
                            val openFrom = openPicture?.takeIf { tap != null && !voice && !isVideo(item) && hasFile(item) &&
                                (opening == null || opening.string("action") == "open" || opening.string("action") == "open_file") }
                            PictureContent(item, picture, tap, doubleTap, openFrom) { menu = hasMenu }
                        } else if (waits && !voice && opening != null) PlaceToGet(item, doubleTap, { menu = hasMenu }) { onAction(opening) }
                        if (voice) opening?.takeIf { it.string("action") in downloads }.let { get ->
                            VoiceContent(item, outgoing, waits || oneTap || get != null && get.string("action") != "accept_offer", get?.let { { onAction(it) } })
                        }
                        // A sticker comes by itself and quickly, so nothing needs saying meanwhile.
                        if ((!sticker || item.optJSONObject("progress") == null) && !waits) FileContent(item, pictured, voice)
                        if (read.isNotBlank()) said()
                    } else {
                        if (coming != null && !sticker) ComingPicture(coming, again, doubleTap, { again?.let(onAction) }) { menu = hasMenu }
                        if (read.isNotEmpty()) {
                            if (quoted != null || quote != null) Spacer(Modifier.height(5.dp))
                            said()
                            RestOfText(item)
                        }
                        if (card != null) SharedCard(item, card, onCard, doubleTap) { menu = hasMenu }
                    }
                    if (file && isSticker(item) && live && selected == null &&
                        item.string("direction") == "in" && item.string("state") == "receiving") {
                        actions.firstOrNull { it.string("action") == "cancel_transfer" && messageCommand(item, it) != null }?.let { cancel ->
                            TextButton(onClick = { onAction(cancel) }) { Text(actionLabel(item, cancel)) }
                        }
                    }
                    if (both && inYours.isNotEmpty()) {
                        HorizontalDivider(Modifier.padding(vertical = 6.dp), thickness = .5.dp, color = LocalContentColor.current.copy(alpha = .3f))
                        MessageWords(inYours, key, messageSize, outgoing, found = found?.takeIf { it.within(inYours) }, places = placesInYours, hold = hold) { menu = hasMenu }
                    }
                    if (translation != null && !quiet) TranslationLine(translation, original, ::flip) { onTranslate?.invoke() }
                    if (voice && chat.isNotEmpty()) VoiceLine(chat, item)
                    // Keep the main task visible. Destructive choices stay in
                    // the menu and go through the same confirmation logic.
                    if (stickerNeedsAccept && primary.isNotEmpty()) {
                        val accept = primary.first()
                        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                            FilledTonalButton(onClick = { onAction(accept) }) { Text(actionLabel(item, accept)) }
                            supported.firstOrNull { it.string("action") == "decline_offer" }?.let { decline ->
                                OutlinedButton(onClick = { onAction(decline) }, colors = ButtonDefaults.outlinedButtonColors(
                                    containerColor = colors.surface, contentColor = colors.onSurface)) {
                                    Text(actionLabel(item, decline))
                                }
                            }
                        }
                    } else if (primary.isNotEmpty()) {
                        Row(horizontalArrangement = Arrangement.spacedBy(18.dp)) {
                            primary.forEach { entry ->
                                Text(actionLabel(item, entry), fontWeight = FontWeight.SemiBold,
                                    modifier = Modifier.clickable { onAction(entry) }.padding(vertical = 9.dp))
                            }
                            if (primary.any { it.string("action") == "accept_offer" }) {
                                supported.firstOrNull { it.string("action") == "decline_offer" }?.let { entry ->
                                    Text(entry.string("label").asKnownLabel(), modifier = Modifier.clickable { onAction(entry) }.padding(vertical = 9.dp))
                                }
                            }
                        }
                    }
                    if (reactions.isNotEmpty()) ReactionChips(item, choices, onReact,
                        Modifier.then(if (reacted) last.row() else Modifier).padding(top = 5.dp, bottom = 3.dp))
                    }
                    footer?.invoke(this)
                    if (!timed && (offers || hasEnd(item) && !timeOn)) Row(Modifier.align(Alignment.End).then(if (bare) Modifier.timeGround() else Modifier), verticalAlignment = Alignment.CenterVertically) {
                        if (!timeOn) MessageEnd(item, outgoing && !bare, Modifier.weight(1f, fill = false), if (bare) Tones.serviceText.now else null)
                        if (offers) Icon(painterResource(R.drawable.ic_ab_other), if (file) "File options" else "Message options",
                            Modifier.padding(start = 4.dp).size(22.dp))
                    }
                }
            }
            val turn = MenuChoice(if (original) "Show translation" else "Show original", R.drawable.msg_translate, ::flip)
            ActionMenu(menu, { menu = false; heldPlace = null }, item, replyAction, forwardAction, onAction, more, onInfo, onReact, onDelete, onSelect,
                if (inYours.isEmpty()) listOfNotNull(turn.takeIf { chatTranslated && translation == null && quoteInYours.isNotEmpty() }) + extra else listOfNotNull(MenuChoice("Copy translation", R.drawable.msg_copy) { copyPrivateText(context, "Message", plainWords(inYours)) },
                    if (quiet) turn else null) + extra, choices, heldPlace)
        }
        // Over everything, so that no link or picture opens meanwhile.
        if (selected != null) Box(Modifier.matchParentSize().semantics { contentDescription = excerpt }.toggleable(selected) { onSelect?.invoke() })
    }
    }
}
