package org.telegram.friends

import android.view.animation.OvershootInterpolator
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.Easing
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.*
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.dismiss
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.paneTitle
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.window.DialogWindowProvider
import androidx.core.view.WindowCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import org.json.JSONObject

// A look into a chat from the list, without opening it: nothing is marked read, and nobody hears of it. It only ever
// subscribes to what the library shows without that. Never call open_conversation, set_focus or mark_read here.

private const val OPEN_MS = 190
private const val DIM = 0x2E / 255f
private val overshoot = OvershootInterpolator(1.02f).let { curve -> Easing(curve::getInterpolation) }

private fun groupOf(row: JSONObject) = row.string("group_id").takeIf { row.string("kind") == "group" && validGroupId(it) }

/** Whether the library can show this chat without opening it. */
internal fun canPeek(row: JSONObject) = !incomingRequest(row) && !isAppRequest(row.string("conversation_id")) &&
    (if (row.string("kind") == "group") groupOf(row) != null && "groups" in FriendsHost.helperCapabilities()
    else "conversation.preview" in FriendsHost.helperCapabilities())

/** The window over the list, for the chat whose key [peek] holds. [list] is null for a moment while the library starts again. */
@Composable
internal fun ChatPeek(peek: MutableState<String?>, list: JSONObject?, ready: Boolean, account: String, active: Boolean, open: (JSONObject) -> Unit) {
    val id = peek.value ?: return
    val now = remember(id, list) { list?.entries("rows")?.firstOrNull { it.string("conversation_id") == id } }
    val before = remember(id) { arrayOfNulls<JSONObject>(1) }
    if (now != null) before[0] = now
    // Gone meanwhile, here or on another device. Or the person is somewhere else, after a tap on a notification.
    // Once it opens the chat, it stays until the page has come over the list.
    var opened by remember(id) { mutableStateOf(false) }
    val gone = !opened && (!active || list != null && now == null)
    LaunchedEffect(id, gone) { if (gone) peek.value = null }
    val row = before[0]
    if (!gone && row != null) key(id) { PeekWindow(row, ready, account, { peek.value = null }) { if (!opened) { opened = true; open(row) } } }
}

@Composable
private fun PeekWindow(row: JSONObject, ready: Boolean, account: String, close: () -> Unit, open: () -> Unit) {
    var leaving by remember { mutableStateOf(false) }
    var opening by remember { mutableStateOf(false) }
    var size by remember { mutableFloatStateOf(1f) }
    val shown = remember { Animatable(0f) }
    LaunchedEffect(leaving, opening) {
        // Gone when the page is there, not before: the list would show between them.
        if (opening) {
            shown.animateTo(0f, tween(Motion.PAGE_MS * 3 / 5, Motion.PAGE_MS * 2 / 5, Motion.standard))
            close()
        } else if (!leaving) shown.animateTo(1f, tween(OPEN_MS, easing = overshoot))
        else {
            shown.animateTo(0f, tween(Motion.PAGE_MS, easing = Motion.standard))
            close()
        }
    }
    val leave = { if (!opening) leaving = true }
    // It may still be growing. It then fades as large as it is.
    val enter = { if (!leaving && !opening) { size = .7f + .3f * shown.value; opening = true; open() } }
    val tapped by rememberUpdatedState(enter)
    Dialog(leave, DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false)) {
        val view = LocalView.current
        val dark = LocalAppearance.current.dark
        SideEffect {
            val window = (view.parent as? DialogWindowProvider)?.window ?: return@SideEffect
            window.setDimAmount(0f)
            window.setWindowAnimations(0)
            WindowCompat.getInsetsController(window, view).run {
                isAppearanceLightStatusBars = !dark
                isAppearanceLightNavigationBars = !dark
            }
        }
        Box(Modifier.fillMaxSize()) {
            Box(Modifier.matchParentSize().drawBehind { drawRect(Color.Black, alpha = DIM * shown.value.coerceIn(0f, 1f)) }
                .pointerInput(Unit) { detectTapGestures { leave() } })
            // A screen on its side has no height to give away.
            val above = if (LocalConfiguration.current.screenHeightDp < 480) 8.dp else 52.dp
            val list = rememberLazyListState()
            Column(Modifier.fillMaxSize().safeDrawingPadding().padding(horizontal = 8.dp, vertical = above)
                .graphicsLayer {
                    alpha = shown.value.coerceIn(0f, 1f)
                    scaleX = if (opening) size else .7f + .3f * shown.value
                    scaleY = scaleX
                }
                .clip(RoundedCornerShape(Sizes.menuCorner)).background(MaterialTheme.colorScheme.surface).onlyTap(list) { tapped() }
                .semantics {
                    paneTitle = row.string("title")
                    dismiss { leave(); true }
                }) {
                PeekMessages(row, ready, account, list, enter)
            }
        }
    }
}

/** A tap anywhere in it is one on the whole. Moving the finger scrolls. Nothing inside takes a tap for itself. */
private fun Modifier.onlyTap(list: LazyListState, tap: () -> Unit) = pointerInput(list) {
    awaitEachGesture {
        val down = awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
        // A finger that stops the moving list opens nothing.
        var still = !list.isScrollInProgress
        down.consume()
        do {
            val event = awaitPointerEvent(PointerEventPass.Initial)
            for (change in event.changes) {
                // The system took the touch away.
                if (change.isConsumed || (change.position - down.position).getDistance() > viewConfiguration.touchSlop) still = false
                if (change.changedToDownIgnoreConsumed()) change.consume()
            }
            if (event.changes.size > 1) still = false
        } while (event.changes.any { it.pressed })
        if (still) tap()
    }
}

/** What there is to show: null until it is known. */
private class Peeked(val data: JSONObject?, val failed: Boolean)

@Composable
private fun peekChat(id: String, ready: Boolean): Peeked {
    // What the app has at hand is there from the first frame.
    var data by remember(id) { mutableStateOf(recentChats.get(id, ready, FriendsHost.list.value)) }
    var failed by remember(id) { mutableStateOf(false) }
    val owner = LocalLifecycleOwner.current
    LaunchedEffect(id, ready, owner) {
        if (ready) owner.repeatOnLifecycle(Lifecycle.State.STARTED) {
            failed = false
            try {
                watchPreview(id) { data = it }
                failed = true // It only comes back when the library has nothing to show.
            } catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { failed = true }
        }
    }
    return Peeked(data, failed)
}

@Composable
private fun peekGroup(id: String, ready: Boolean, account: String): Peeked {
    // Only the group's page marks it read, once its newest message is on screen.
    val feed = groups(ready, account, id)
    return Peeked(feed?.data, feed?.failure == true)
}

@Composable
private fun ColumnScope.PeekMessages(row: JSONObject, ready: Boolean, account: String, list: LazyListState, open: () -> Unit) {
    val id = row.string("conversation_id")
    val group = groupOf(row)
    val linked = isLinkedRef(id)
    val found = if (group != null) peekGroup(group, ready, account) else peekChat(id, ready)
    val data = found.data
    val title = row.string("title")
    val about = when {
        group != null -> data?.let(::groupSummary)
        linked -> data?.optInt("member_count")?.takeIf { it > 0 && data.optBoolean("group") }?.let(::peopleLabel)
        else -> row.optJSONObject("route")?.string("label")
    }.orEmpty()
    Row(Modifier.fillMaxWidth().heightIn(min = headerHeight()).padding(horizontal = 12.dp, vertical = 6.dp).clearAndSetSemantics {
        contentDescription = listOf(title, about).filter { it.isNotBlank() }.joinToString(", ")
        role = Role.Button
        onClick("Open chat") { open(); true }
    }, verticalAlignment = Alignment.CenterVertically) {
        HeaderFace(row)
        Column(Modifier.weight(1f).padding(start = 10.dp)) {
            Text(title, style = Texts.headerTitle, maxLines = 1, overflow = TextOverflow.Ellipsis)
            if (about.isNotBlank()) Text(about, style = Texts.headerSubtitle, color = Tones.barSubtitle.now, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
    }
    HorizontalDivider(thickness = 0.5.dp, color = MaterialTheme.colorScheme.outlineVariant)
    Box(Modifier.fillMaxWidth().weight(1f).background(chatBackdrop())) {
        ChatPattern()
        val rows = remember(data) {
            withAlbums(if (data == null) emptyList() else if (group != null) groupBubbles(data) else data.entries("items").asReversed())
        }
        if (rows.isEmpty()) {
            val note = when {
                data == null -> if (found.failed) "Couldn’t load the messages" else ""
                group != null && data.string("state") !in setOf("active", "unavailable") -> groupState(data)
                else -> data.optJSONObject("request")?.string("title").orEmpty().ifBlank { if (linked) "No messages here yet" else "No messages yet" }
            }
            if (note.isNotEmpty()) ServiceLine(note, Modifier.align(Alignment.Center))
            return@Box
        }
        val places = remember(rows) { placesOf(rows) }
        followMessages(list, rows, 0)
        LazyColumn(Modifier.fillMaxSize(), state = list, reverseLayout = true, contentPadding = PaddingValues(horizontal = 4.dp, vertical = 10.dp),
            verticalArrangement = Arrangement.spacedBy(2.dp, Alignment.Bottom)) {
            items(rows, key = { it.string("item_id") }) { shown ->
                val place = places[shown.string("item_id")] ?: Place.ALONE
                // Read out as one, and a tap does the same as everywhere here.
                val said = remember(shown, title) { spoken(shown, title) }
                Box(Modifier.fillMaxWidth().clearAndSetSemantics {
                    contentDescription = said
                    onClick("Open chat") { open(); true }
                }) {
                    AlbumOr(shown, place, Modifier, null, {}) { item, inAlbum ->
                        MessageBubble(item, {}, live = false, canReply = false, onReply = {}, onForward = {}, onAction = {}, place = place,
                            inAlbum = inAlbum, oneTap = linked, quoteInYours = remember(item, rows) { translatedQuote(item, rows) },
                            chatTranslated = data?.optJSONObject("translate")?.optBoolean("on") == true)
                    }
                }
            }
        }
    }
}

private fun spoken(row: JSONObject, title: String): String {
    if (writer(row) == null) return row.string("label").ifBlank { row.string("text") }
    val messages = messagesIn(row)
    val who = if (row.string("direction") == "out") "You" else row.string("sender").ifBlank { title }
    val words = messages.map { item ->
        shortQuote(previewWords(translated(item).ifEmpty { replyExcerpt(item) })).ifBlank { sharedCard(item)?.string("title").orEmpty() }
    }
    return (listOf(who) + words + messageDetail(messages.last())).filter { it.isNotBlank() }.joinToString(", ")
}
