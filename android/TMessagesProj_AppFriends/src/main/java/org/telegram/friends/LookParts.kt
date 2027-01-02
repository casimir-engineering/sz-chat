package org.telegram.friends

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.core.Easing
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.minimumInteractiveComponentSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.paneTitle
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.DpOffset
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.window.DialogWindowProvider
import androidx.compose.ui.window.PopupProperties
import kotlin.math.PI
import kotlin.math.cos

// Dialogs, menus, switches and the change of pages as Telegram has them. The first three have the names of Material's:
// a name in this package wins over a star import, so every screen gets these. Don't import Material's by name.

@Composable
internal fun AlertDialog(
    onDismissRequest: () -> Unit, confirmButton: @Composable () -> Unit, modifier: Modifier = Modifier,
    dismissButton: @Composable (() -> Unit)? = null, title: @Composable (() -> Unit)? = null, text: @Composable (() -> Unit)? = null,
    properties: DialogProperties = DialogProperties(),
) = Dialog(onDismissRequest, DialogProperties(properties.dismissOnBackPress, properties.dismissOnClickOutside, properties.securePolicy,
    usePlatformDefaultWidth = false)) {
    val window = (LocalView.current.parent as? DialogWindowProvider)?.window
    SideEffect {
        window?.setDimAmount(.5f)
        window?.setWindowAnimations(R.style.LookDialog)
    }
    MaterialTheme(MaterialTheme.colorScheme.copy(primary = Tones.dialogButton.now, error = Tones.dialogDanger.now),
        typography = MaterialTheme.typography.copy(labelLarge = MaterialTheme.typography.labelLarge.merge(Texts.dialogButton))) {
        Surface(modifier.padding(Sizes.dialogSide).widthIn(max = Sizes.dialogWidth).fillMaxWidth().semantics { paneTitle = "Dialog" },
            shape = RoundedCornerShape(Sizes.dialogCorner), color = Tones.dialog.now, contentColor = Tones.dialogText.now) {
            Column(Modifier.padding(top = 19.dp)) {
                title?.let {
                    Box(Modifier.padding(start = Sizes.dialogSide, end = Sizes.dialogSide, bottom = 10.dp)) {
                        CompositionLocalProvider(LocalTextStyle provides LocalTextStyle.current.merge(Texts.dialogTitle), content = it)
                    }
                }
                text?.let {
                    Box(Modifier.weight(1f, fill = false).padding(start = Sizes.dialogSide, end = Sizes.dialogSide, bottom = 12.dp)) {
                        CompositionLocalProvider(LocalTextStyle provides LocalTextStyle.current.merge(Texts.row), content = it)
                    }
                }
                FlowRow(Modifier.align(Alignment.End).padding(8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.End)) {
                    dismissButton?.invoke()
                    confirmButton()
                }
            }
        }
    }
}

@Composable
internal fun DropdownMenu(
    expanded: Boolean, onDismissRequest: () -> Unit, modifier: Modifier = Modifier, offset: DpOffset = DpOffset.Zero,
    scrollState: ScrollState = rememberScrollState(), properties: PopupProperties = PopupProperties(focusable = true),
    shape: Shape = RoundedCornerShape(Sizes.menuCorner), containerColor: Color = Tones.menu.now, content: @Composable ColumnScope.() -> Unit,
) = androidx.compose.material3.DropdownMenu(expanded, onDismissRequest, modifier, offset, scrollState, properties, shape, containerColor,
    tonalElevation = 0.dp, shadowElevation = 6.dp, content = content)

@Composable
internal fun DropdownMenuItem(
    text: @Composable () -> Unit, onClick: () -> Unit, modifier: Modifier = Modifier,
    leadingIcon: @Composable (() -> Unit)? = null, trailingIcon: @Composable (() -> Unit)? = null, enabled: Boolean = true,
) = Row(modifier.clickable(enabled, onClick = onClick).fillMaxWidth().widthIn(min = 180.dp, max = 320.dp).heightIn(min = Sizes.menuRow)
    .padding(horizontal = Sizes.menuSide, vertical = 6.dp).alpha(if (enabled) 1f else .5f), verticalAlignment = Alignment.CenterVertically) {
    CompositionLocalProvider(LocalContentColor provides Tones.menuText.now, LocalTextStyle provides LocalTextStyle.current.merge(Texts.row)) {
        if (leadingIcon != null) {
            Box(Modifier.size(Sizes.menuIcon), Alignment.Center) { leadingIcon() }
            Spacer(Modifier.width(Sizes.menuText - Sizes.menuIcon))
        }
        Box(Modifier.weight(1f)) { text() }
        if (trailingIcon != null) Box(Modifier.padding(start = 12.dp)) { trailingIcon() }
    }
}

private val gentle = Easing { (cos((it + 1) * PI) / 2 + .5).toFloat() }

@Composable
internal fun Switch(checked: Boolean, onCheckedChange: ((Boolean) -> Unit)?, modifier: Modifier = Modifier, enabled: Boolean = true) {
    val at by animateFloatAsState(if (checked) 1f else 0f, tween(Motion.SWITCH_MS, easing = gentle), label = "Switch")
    val track = lerp(Tones.switchOff.now, Tones.switchOn.now, at)
    val knob = Tones.card.now
    val touch = if (onCheckedChange == null) Modifier else
        Modifier.minimumInteractiveComponentSize().toggleable(checked, enabled = enabled, role = Role.Switch, onValueChange = onCheckedChange)
    Spacer(modifier.then(touch).size(37.dp, 20.dp).alpha(if (enabled) 1f else .5f).drawBehind {
        val wide = 31.dp.toPx()
        val high = 14.dp.toPx()
        val start = (size.width - wide) / 2
        drawRoundRect(track, Offset(start, (size.height - high) / 2), Size(wide, high), CornerRadius(high / 2))
        val along = start + 7.dp.toPx() + 17.dp.toPx() * at
        val middle = Offset(if (layoutDirection == LayoutDirection.Rtl) size.width - along else along, size.height / 2)
        drawCircle(track, 10.dp.toPx(), middle)
        drawCircle(knob, 8.dp.toPx(), middle)
    })
}

/** One page after another: the new one comes in over the old one, and going back takes it away again. Two with the same [key] are one page. */
@Composable
internal fun <S> PageChange(target: S, back: (from: S, to: S) -> Boolean, label: String, key: (S) -> Any? = { it },
                            chatSlide: ((from: S, to: S, back: Boolean) -> Boolean)? = null, page: @Composable (S) -> Unit) {
    val chatSide = if (chatSlide != null && LocalLayoutDirection.current == LayoutDirection.Rtl) -1 else 1
    AnimatedContent(target, transitionSpec = {
        val returning = back(initialState, targetState)
        screenChange(returning, chatSide.takeIf { chatSlide?.invoke(initialState, targetState, returning) == true })
    }, label = label, contentKey = key) { shown ->
        // Nothing of the page below may show through.
        Surface(Modifier.fillMaxSize()) { page(shown) }
    }
}

/** A line between the messages: a date, or what happened. On a pill that lets the background of the chat through. */
@Composable
internal fun ServiceLine(text: String, modifier: Modifier = Modifier) = Box(modifier.fillMaxWidth().padding(vertical = 4.dp, horizontal = 24.dp), Alignment.Center) {
    Text(text, Modifier.background(Tones.service.now, RoundedCornerShape(16.dp)).padding(horizontal = 10.dp, vertical = 5.dp),
        color = Tones.serviceText.now, style = Texts.dateLine, textAlign = TextAlign.Center)
}

/** A round button over the messages, such as the one to the newest message, with how much is new there. */
@Composable
internal fun RoundChatButton(icon: Int, says: String, modifier: Modifier = Modifier, count: Int = 0, click: () -> Unit) =
    Box(modifier.padding(Sizes.capsuleGap)) {
        val dark = LocalAppearance.current.dark
        Box(Modifier.size(Sizes.roundButton).shadow(if (dark) 0.dp else 2.dp, CircleShape).background(Tones.roundButton.now, CircleShape)
            .border(.5.dp, if (dark) Color(0x20FFFFFF) else Color(0x11000000), CircleShape).clip(CircleShape)
            .clickable(role = Role.Button, onClick = click), Alignment.Center) {
            Icon(painterResource(icon), says, tint = Tones.glassIcon.now)
        }
        if (count > 0) Text((if (count > 999) "999+" else count.toString()).asLabel(), Modifier.align(Alignment.TopCenter).offset(y = (-9).dp)
            .background(Tones.roundBadge.now, CircleShape).defaultMinSize(minWidth = 20.dp).padding(horizontal = 6.dp, vertical = 2.dp).clearAndSetSemantics { },
            color = Color.White, style = Texts.chatBadge, textAlign = TextAlign.Center, maxLines = 1)
    }
