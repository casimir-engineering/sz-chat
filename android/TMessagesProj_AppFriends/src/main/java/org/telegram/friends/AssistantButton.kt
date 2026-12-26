package org.telegram.friends

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.*
import androidx.compose.runtime.Composable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp

/** The room under the last chat that the pencil and the button above it need. */
internal val UnderAssistant = 130.dp

/** Asks the Assistant about the open chat. [open] is null where it can't read that one. */
internal class ChatAssistant(val open: (() -> Unit)?)
/** Null outside a chat. */
internal val LocalChatAssistant = compositionLocalOf<ChatAssistant?> { null }

/** The last button of a top bar: in a chat the Assistant, everywhere else the scanner. */
@Composable
internal fun LastButton() {
    val chat = LocalChatAssistant.current ?: return ScanButton()
    chat.open?.let { TelegramButton(R.drawable.msg_bot, "Ask the Assistant about this chat", onClick = it) }
}

/** The second round button, above the pencil: smaller and quieter than it, and gone when it is. */
@Composable
internal fun AssistantButton(shown: Boolean, modifier: Modifier = Modifier, open: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    val at by animateFloatAsState(if (shown) 1f else 0f, tween(Motion.SHOW_MS, easing = Motion.easeOutQuint), label = "Assistant")
    if (at > 0) Box(modifier.graphicsLayer { alpha = at; translationY = (1 - at) * 40.dp.toPx() }.size(40.dp).shadow(2.dp, CircleShape)
        .background(colors.onSurface.copy(alpha = .1f).compositeOver(colors.background), CircleShape).clip(CircleShape)
        .clickable(shown, role = Role.Button, onClick = open), Alignment.Center) {
        Icon(painterResource(R.drawable.msg_bot), "Assistant", Modifier.size(22.dp), tint = colors.primary)
    }
}
