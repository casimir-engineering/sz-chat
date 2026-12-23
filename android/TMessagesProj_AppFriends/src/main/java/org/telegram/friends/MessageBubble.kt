package org.telegram.friends

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.snap
import androidx.compose.animation.core.spring
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.json.JSONObject

@Composable
internal fun QuotedText(text: String, limit: Int = 4) {
    val color = LocalContentColor.current
    Row(Modifier.height(IntrinsicSize.Min).background(color.copy(alpha = .09f), RoundedCornerShape(6.dp)),
        verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.width(3.dp).fillMaxHeight().background(color.copy(alpha = .8f), CircleShape))
        Text(text, Modifier.padding(horizontal = 8.dp, vertical = 5.dp), fontSize = 14.sp,
            lineHeight = 18.sp, maxLines = limit, overflow = TextOverflow.Ellipsis)
    }
}

@Composable
private fun FileContent(item: JSONObject) {
    Text(item.optJSONObject("file")?.string("name").orEmpty(), fontWeight = FontWeight.SemiBold,
        fontSize = LocalAppearance.current.textSize.sp, maxLines = 3, overflow = TextOverflow.Ellipsis)
    listOf("meta_label", "status_label").forEach { key ->
        val line = item.string(key)
        if (line.isNotBlank()) Text(line, fontSize = 13.sp)
    }
    item.optJSONObject("progress")?.let { progress ->
        if (progress.optBoolean("determinate")) {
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
    onForward: (String) -> Unit,
    onAction: (JSONObject) -> Unit,
    modifier: Modifier = Modifier,
    onInfo: (() -> Unit)? = null,
) {
    val outgoing = item.string("direction") == "out"
    val file = item.string("kind") == "transfer"
    val colors = MaterialTheme.colorScheme
    if (!file && item.string("kind") != "message") {
        Text(item.string("label").ifBlank { item.string("text") }, modifier.fillMaxWidth().padding(8.dp),
            textAlign = TextAlign.Center, fontSize = 13.sp, color = colors.onSurfaceVariant)
        return
    }
    val messageSize = LocalAppearance.current.textSize
    val status = item.optJSONObject("status")?.string("label").orEmpty()
    val detail = listOf(status, item.string("time_label")).filter { it.isNotBlank() }.joinToString("  ")
    val highlight = if (item.optBoolean("highlighted")) Modifier.background(colors.primary.copy(alpha = .15f)) else Modifier
    val quote = remember(item) { splitReply(item.string("text")) }
    val excerpt = remember(item) { replyExcerpt(item) }
    val forward = forwardText(item).takeIf { live }
    val replyAction: (() -> Unit)? = if (canReply && excerpt.isNotBlank()) ({ onReply(excerpt) }) else null
    val forwardAction: (() -> Unit)? = forward?.let { { onForward(it) } }
    val actions = item.entries("actions")
    val choices = supportedActions(item).size + transferOptions(item).size
    val hasMenu = onInfo != null || replyAction != null || forwardAction != null || choices > 0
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
    Box(modifier.fillMaxWidth().then(highlight).then(gesture),
        contentAlignment = if (outgoing) Alignment.CenterEnd else Alignment.CenterStart) {
        if (offset > 0) {
            Icon(painterResource(R.drawable.msg_reply_small), null, Modifier.align(Alignment.CenterEnd)
                .alpha((offset / 100f).coerceIn(0f, 1f)).padding(end = 10.dp).size(30.dp)
                .background(colors.surface, CircleShape).padding(5.dp), tint = colors.primary)
        }
        Box(Modifier.graphicsLayer { translationX = -offset }) {
            Surface(shape = bubbleShape(outgoing),
                color = if (outgoing) colors.primaryContainer else colors.surfaceVariant,
                contentColor = if (outgoing) colors.onPrimaryContainer else colors.onSurface) {
                Column(Modifier.widthIn(max = 310.dp)
                    .semantics {
                        customActions = listOfNotNull(
                            onInfo?.let { CustomAccessibilityAction("Info") { it(); true } },
                            replyAction?.let { CustomAccessibilityAction("Reply") { it(); true } },
                            forwardAction?.let { CustomAccessibilityAction("Forward") { it(); true } },
                        )
                    }
                    .combinedClickable(enabled = hasMenu, onClickLabel = "Message options",
                        onLongClickLabel = "Message options", onLongClick = { menu = true },
                        onClick = { menu = true })
                    .padding(horizontal = 12.dp, vertical = 7.dp)) {
                    item.string("sender").takeIf { it.isNotBlank() }?.let { name ->
                        Text(name, fontWeight = FontWeight.SemiBold, color = colors.primary, fontSize = 14.sp,
                            maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                    if (file) FileContent(item)
                    else {
                        if (quote != null) QuotedText(quote.quote)
                        val body = quote?.body ?: item.string("text")
                        if (body.isNotEmpty()) {
                            if (quote != null) Spacer(Modifier.height(5.dp))
                            Text(body, fontSize = messageSize.sp, lineHeight = (messageSize + 5).sp)
                        }
                    }
                    // Keep the main task visible. Destructive choices stay in
                    // the menu and go through the same confirmation logic.
                    val primary = actions.filter(::canRunInline)
                    if (primary.isNotEmpty()) {
                        Row(horizontalArrangement = Arrangement.spacedBy(18.dp)) {
                            primary.forEach { entry ->
                                Text(entry.string("label"), fontWeight = FontWeight.SemiBold,
                                    modifier = Modifier.clickable { onAction(entry) }.padding(vertical = 9.dp))
                            }
                            if (primary.any { it.string("action") == "accept_offer" }) {
                                supportedActions(item).firstOrNull { it.string("action") == "decline_offer" }?.let { entry ->
                                    Text(entry.string("label"), modifier = Modifier.clickable { onAction(entry) }.padding(vertical = 9.dp))
                                }
                            }
                        }
                    }
                    Row(Modifier.align(Alignment.End), verticalAlignment = Alignment.CenterVertically) {
                        if (detail.isNotBlank()) Text(detail, Modifier.weight(1f, fill = false), fontSize = 12.sp,
                            color = LocalContentColor.current.copy(alpha = .82f))
                        if (choices > primary.size) {
                            Icon(painterResource(R.drawable.ic_ab_other), if (file) "File options" else "Message options",
                                Modifier.padding(start = 4.dp).size(22.dp))
                        }
                    }
                }
            }
            ActionMenu(menu, { menu = false }, item, replyAction, forwardAction, onAction, more, onInfo)
        }
    }
}
