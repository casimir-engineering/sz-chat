package org.telegram.friends

import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.widget.Toast
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.sp

internal data class MessageLink(val start: Int, val end: Int, val address: String)

// Chinese text often follows a link without a space, so a link ends at the first Chinese character or mark.
private const val PART = """[^\s<>"“”‘’«»\p{IsHan}\u3000-\u303f\uff00-\uffef]"""
private val linkForm = Regex(
    """(?<![\p{L}\p{N}@./_-])(?:https?://$PART+|www\.$PART+|""" +
        """[a-z0-9._%+-]+@(?:[a-z0-9-]+\.)+[a-z]{2,}|""" +
        """(?:[a-z0-9](?:[a-z0-9-]*[a-z0-9])?\.)+(?:com|cn|org|net|io|dev|app|ai|inc|co|me|hk|fr|de|eu|uk|us)(?![a-z0-9.-]*[a-z0-9@])(?:[/?#]$PART*)?)""",
    RegexOption.IGNORE_CASE)

/** The web and mail addresses in a message, without the marks that end a sentence. */
internal fun messageLinks(text: String): List<MessageLink> {
    if ('.' !in text && "://" !in text) return emptyList()
    return linkForm.findAll(text).mapNotNull { match ->
        var shown = match.value
        while (shown.isNotEmpty()) {
            val last = shown.last()
            val closes = when (last) { ')' -> '('; ']' -> '['; '}' -> '{'; else -> null }
            if (last in ".,;:!?'*…" || closes != null && shown.count { it == last } > shown.count { it == closes }) shown = shown.dropLast(1)
            else break
        }
        val address = when {
            shown.startsWith("http://", true) || shown.startsWith("https://", true) -> shown
            '@' in shown && '/' !in shown -> "mailto:$shown"
            else -> "https://$shown"
        }
        if (shown.length < 4 || Uri.parse(address).let { it.scheme != "mailto" && it.host.isNullOrBlank() }) null
        else MessageLink(match.range.first, match.range.first + shown.length, address)
    }.toList()
}

internal fun openLink(context: Context, address: String) {
    try {
        context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(address).normalizeScheme())
            .addCategory(Intent.CATEGORY_BROWSABLE))
    } catch (_: ActivityNotFoundException) {
        Toast.makeText(context, "No app can open this link.", Toast.LENGTH_SHORT).show()
    }
}

/** The words of a message. A tap on a link opens it, and any other touch does what it does on the bubble. */
@Composable
internal fun MessageWords(text: String, links: List<MessageLink>, size: Int, outgoing: Boolean, menu: () -> Unit) {
    if (links.isEmpty()) {
        Text(text, fontSize = size.sp, lineHeight = (size + 5).sp)
        return
    }
    val context = LocalContext.current
    val haptic = LocalHapticFeedback.current
    val color = if (outgoing) LocalContentColor.current else MaterialTheme.colorScheme.primary
    val words = remember(text, links, color) {
        buildAnnotatedString {
            append(text)
            for (link in links) addStyle(SpanStyle(color, textDecoration = TextDecoration.Underline), link.start, link.end)
        }
    }
    var layout by remember { mutableStateOf<TextLayoutResult?>(null) }
    val showMenu by rememberUpdatedState(menu)
    Text(words, Modifier.pointerInput(links) {
        detectTapGestures(onLongPress = { haptic.performHapticFeedback(HapticFeedbackType.LongPress); showMenu() }) { at ->
            val link = layout?.let { shown -> links.firstOrNull { link ->
                (link.start until link.end).any { shown.getBoundingBox(it).inflate(3f).contains(at) }
            } }
            if (link == null) showMenu() else openLink(context, link.address)
        }
    }, fontSize = size.sp, lineHeight = (size + 5).sp, onTextLayout = { layout = it })
}
