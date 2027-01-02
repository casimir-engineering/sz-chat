package org.telegram.friends

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.TextAutoSize
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.zIndex
import org.json.JSONObject

/**
 * An open chat. Its background and its messages go to all edges of the screen, also behind the clock; [content] keeps clear of
 * them. What stands above the messages belongs in [OverChatTop], what stands below them in [OverChatColumn].
 */
@Composable
internal fun ChatPage(over: OverChat, content: @Composable ColumnScope.() -> Unit) {
    val density = LocalDensity.current
    over.clock = with(density) { WindowInsets.safeDrawing.getTop(density).toDp() }
    over.edge = with(density) { WindowInsets.navigationBars.getBottom(density).toDp() }
    Box(Modifier.fillMaxSize().chatBackground()) {
        ChatPattern()
        ClockOnPhoto(over)
        // safeDrawing includes the animated IME inset as well as system bars and the cutout.
        Column(Modifier.fillMaxSize().safeDrawingPadding(), content = content)
    }
}

/** Floats over the upper end of the messages, which begin below it and can be moved behind it. */
@Composable
internal fun OverChatTop(over: OverChat, content: @Composable ColumnScope.() -> Unit) =
    Column(Modifier.zIndex(1f).fillMaxWidth().layout { measurable, room ->
        val placeable = measurable.measure(room)
        over.top = placeable.height.toDp()
        layout(placeable.width, placeable.height) { placeable.place(0, 0) }
    }, content = content)

@Composable
private fun narrow() = LocalConfiguration.current.screenWidthDp < 380

/** On a small screen, or with large text on a phone, one button more would leave no room for the name. */
@Composable
private fun tight() = LocalConfiguration.current.screenWidthDp / LocalDensity.current.fontScale < 330

/** With large text, a long line gets smaller before it is cut, but never smaller than it is with ordinary text. */
@Composable
private fun smallerIfLong(size: TextUnit): TextAutoSize? {
    val density = LocalDensity.current
    return if (density.fontScale > 1.05f) TextAutoSize.StepBased(with(density) { size.value.dp.toSp() }, size) else null
}

/** The round parts of [ChatHeader], beside each other. */
@Composable
internal fun ChatBar(gap: Dp = Sizes.capsuleGap, content: @Composable RowScope.() -> Unit) = CompositionLocalProvider(
    // Keep room for the name when several buttons share a narrow screen.
    LocalButtonWidth provides if (narrow()) 40.dp else 44.dp
) {
    Row(Modifier.fillMaxWidth().keepClear().height(headerHeight()).padding(horizontal = gap),
        Arrangement.spacedBy(gap), Alignment.CenterVertically, content = content)
}

/** One of the parts that float over a chat. It grows with large text. */
@Composable
internal fun Capsule(modifier: Modifier = Modifier, side: Dp = 0.dp, content: @Composable RowScope.() -> Unit) {
    val shape = RoundedCornerShape(Sizes.capsuleCorner)
    Row(modifier.height(headerHeight() - 10.dp).floating(shape, Tones.topPanel.now).clip(shape).padding(horizontal = side),
        verticalAlignment = Alignment.CenterVertically, content = content)
}

@Composable
internal fun BackCapsule(says: String, back: () -> Unit) = Capsule {
    CompositionLocalProvider(LocalButtonWidth provides Sizes.capsule) { TelegramButton(R.drawable.msg_arrow_back, says, onClick = back) }
}

/** What is said and can be done at the top of an open chat, on parts that float over it (ActionBar.setupGlass). */
@Composable
internal fun ChatHeader(title: String, subtitle: String = "", back: () -> Unit, route: Connection? = null, onTitleClick: (() -> Unit)? = null,
                        face: (@Composable () -> Unit)? = null, status: (@Composable RowScope.() -> Unit)? = null,
                        actions: @Composable RowScope.() -> Unit = {}) {
    // Reclaim spacing for the name on compact portrait widths.
    val compact = LocalConfiguration.current.screenWidthDp < 400
    ChatBar(gap = if (compact) 4.dp else Sizes.capsuleGap) {
        BackCapsule("Back", back)
        // As wide as there is room, and not as its words: the name stays where it is when the line below it changes.
        Capsule(Modifier.weight(1f)) {
            Row(Modifier.fillMaxSize().then(if (onTitleClick == null) Modifier
                else Modifier.clickable(onClickLabel = "Conversation details and actions", onClick = onTitleClick))
                .padding(start = if (face == null) 14.dp else 2.dp, end = if (compact) 4.dp else 10.dp), verticalAlignment = Alignment.CenterVertically) {
                face?.invoke()
                val faceGap = when {
                    face == null -> 0.dp
                    compact -> 6.dp
                    else -> Sizes.headerTextStart - Sizes.headerPicture
                }
                Column(Modifier.weight(1f).padding(start = faceGap)) {
                    Text(title.legible(), color = Tones.barTitle.now, style = Texts.headerTitle, maxLines = 1, overflow = TextOverflow.Ellipsis,
                        autoSize = smallerIfLong(Texts.headerTitle.fontSize))
                    if (subtitle.isNotBlank() || route != null) Row(
                        Modifier.offset(y = (-1).dp), Arrangement.spacedBy(5.dp), Alignment.CenterVertically) {
                        val words = route?.label?.ifBlank { subtitle } ?: subtitle
                        if (status != null) status() else Text(words, Modifier.weight(1f, fill = false).then(
                            // The marks beside it say it too.
                            if (route?.description?.contains(words) == true) Modifier.clearAndSetSemantics {} else Modifier),
                            color = Tones.barSubtitle.now, style = Texts.headerSubtitle, maxLines = 1, overflow = TextOverflow.Ellipsis,
                            autoSize = smallerIfLong(Texts.headerSubtitle.fontSize))
                        if (route != null) RouteIndicator(route)
                    }
                }
            }
        }
        Capsule(side = 1.dp) {
            actions()
            LastButton()
        }
    }
}

/** What the call button of a chat does, and its name. */
internal class HeaderCall(val word: String, val start: () -> Unit)

/** To search a chat, to translate it where that is offered here, and to call. Where there is little room they share a menu, so that the name keeps its place. */
@Composable
internal fun SearchAndTranslate(chat: String, translate: JSONObject?, searchable: Boolean, enabled: Boolean, call: HeaderCall?, search: () -> Unit) {
    val calls = call != null && tight()
    if (!searchable || !calls && !(narrow() && translateOffered(translate))) {
        if (searchable) TelegramButton(R.drawable.msg_search, "Search messages", enabled = enabled, onClick = search)
        TranslateButton(chat, translate)
        CallButton(call)
        return
    }
    var menu by remember(chat) { mutableStateOf(false) }
    Box {
        TelegramButton(R.drawable.ic_ab_other, "More options") { menu = true }
        DropdownMenu(menu, { menu = false }) {
            DropdownMenuItem({ Text("Search messages") }, { menu = false; search() }, enabled = enabled,
                leadingIcon = { Icon(painterResource(R.drawable.msg_search), null) })
            if (translateOffered(translate) && someLeft(translate)) DropdownMenuItem({ Text("Translate the rest") }, { menu = false; Translation.start(chat, rest = true) },
                leadingIcon = { Icon(painterResource(R.drawable.msg_translate), null) })
            if (translateOffered(translate)) DropdownMenuItem({ Text(translateWord(translate)) }, { menu = false; switchTranslation(chat, translate) },
                leadingIcon = { Icon(painterResource(R.drawable.msg_translate), null) })
            if (calls && call != null) DropdownMenuItem({ Text(call.word) }, { menu = false; call.start() }, enabled = !inCall,
                leadingIcon = { Icon(painterResource(R.drawable.msg_calls), null) })
        }
    }
    if (!calls) CallButton(call)
}

@Composable
private fun CallButton(call: HeaderCall?) {
    if (call != null) TelegramButton(R.drawable.msg_calls, call.word, enabled = !inCall, onClick = call.start)
}

/** A line of words over a chat that has no field, or above its messages. */
@Composable
internal fun ChatNote(text: String, modifier: Modifier = Modifier) = Text(text,
    modifier.fillMaxWidth().padding(horizontal = Sizes.fieldSide, vertical = 4.dp).floating(RoundedCornerShape(Sizes.fieldCorner), Tones.topPanel.now)
        .padding(horizontal = 16.dp, vertical = 11.dp), color = Tones.barSubtitle.now, style = Texts.note, textAlign = TextAlign.Center)
