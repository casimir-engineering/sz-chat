package org.telegram.friends

import android.content.Context
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.*
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import org.json.JSONArray
import org.json.JSONObject

/** A pinned message: its id in the chat, and when it was sent. */
internal data class PinnedMark(val id: String, val at: Long)

/**
 * The messages this person pinned, on this phone only. The file has no words of a message: those always come from the
 * chat, so an edited one is never shown as it was, and nothing of a deleted one stays behind.
 */
internal object PinnedMessages {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val disk = Dispatchers.IO.limitedParallelism(1)
    private val opening = Mutex()
    private var owner = ""
    private var file: SealedFile? = null
    // By chat, the last one pinned first. Null until the file is read, so that a failure never replaces what is in it.
    private var marks by mutableStateOf<Map<String, List<PinnedMark>>?>(null)
    // The messages as last seen, by chat and id. In memory only.
    private val known = mutableStateMapOf<Pair<String, String>, JSONObject>()

    suspend fun open(context: Context, account: String) = opening.withLock {
        // While the library starts again there is no account for a moment.
        if (account.isBlank()) return@withLock
        if (account != owner) {
            marks = null
            known.clear()
            owner = account
            file = SealedFile(context, "szchat.index.1", "PinnedMessages", "szchat.pinned.1/$account")
        }
        val own = file
        if (marks != null || own == null) return@withLock
        for (pause in listOf(0L, 200, 1000)) {
            delay(pause)
            val read = withContext(disk) { runCatching { own.read()?.let(::decode).orEmpty() } }
            if (read.isSuccess) {
                marks = read.getOrThrow()
                break
            }
        }
    }

    private fun decode(data: ByteArray): Map<String, List<PinnedMark>> {
        val json = JSONObject(String(data, Charsets.UTF_8))
        return json.keys().asSequence().associateWith { chat ->
            json.entries(chat).map { PinnedMark(it.string("id"), it.optLong("at")) }.filter { it.id.isNotBlank() }
        }
    }

    private fun encode(all: Map<String, List<PinnedMark>>) = JSONObject().apply {
        for ((chat, list) in all) put(chat, JSONArray(list.map { JSONObject().put("id", it.id).put("at", it.at) }))
    }.toString().toByteArray()

    fun ready(account: String) = marks != null && account == owner

    fun of(account: String, chat: String): List<PinnedMark> = if (ready(account)) marks?.get(chat).orEmpty() else emptyList()

    fun seen(chat: String, id: String): JSONObject? = known[chat to id]

    fun saw(chat: String, item: JSONObject) { known[chat to item.string("item_id")] = item }

    fun pin(account: String, chat: String, item: JSONObject) {
        val mark = PinnedMark(item.string("item_id"), item.optLong("sent_ms"))
        val before = of(account, chat)
        if (!ready(account) || before.any { it.id == mark.id }) return
        saw(chat, item)
        keep(chat, listOf(mark) + before)
    }

    fun unpin(account: String, chat: String, ids: Set<String>) {
        val before = of(account, chat)
        val left = before.filter { it.id !in ids }
        if (left.size < before.size) keep(chat, left)
        for (id in ids) known.remove(chat to id)
    }

    private fun keep(chat: String, list: List<PinnedMark>) {
        marks = marks.orEmpty().let { if (list.isEmpty()) it - chat else it + (chat to list) }
        val target = file ?: return
        scope.launch {
            for (pause in listOf(0L, 500, 2000)) {
                delay(pause)
                // Always the latest state, so that a late try never brings back an older one.
                val all = marks?.takeIf { file === target } ?: return@launch
                if (withContext(disk) { runCatching { if (all.isEmpty()) target.delete() else target.write(encode(all)) }.isSuccess }) return@launch
            }
        }
    }
}

private sealed interface PinnedFound {
    class There(val item: JSONObject) : PinnedFound
    data object Gone : PinnedFound
    /** The library didn't say. Nothing is concluded from that. */
    data object Unknown : PinnedFound
}

private fun isMessage(item: JSONObject) = item.string("kind") in setOf("message", "transfer")

/** The pins of one open chat. [chat] is "group:" and the id for a group. */
@Stable
internal class ChatPins(val account: String, val chat: String) {
    private val group = chat.startsWith("group:")
    /** Which one the line shows. Blank: the newest. */
    internal var shown by mutableStateOf("")
    /** Where the person wants to go, until the list is there. */
    private var asked by mutableStateOf<String?>(null)
    private var going: Job? = null

    // A group can give the number of a deleted message to a later one.
    internal fun fits(mark: PinnedMark, item: JSONObject) =
        isMessage(item) && (!group || mark.at == 0L || item.optLong("sent_ms") == mark.at)

    /** For the menu of a message. */
    fun choices(item: JSONObject): List<MenuChoice> {
        val id = item.string("item_id")
        if (id.isBlank() || !PinnedMessages.ready(account)) return emptyList()
        if (PinnedMessages.of(account, chat).any { it.id == id }) return listOf(MenuChoice("Unpin", R.drawable.msg_unpin) { unpin(id) })
        if (!isMessage(item) || group && item.string("history_id").isBlank() || notSent(item) || unsent(item)) return emptyList()
        return listOf(MenuChoice("Pin", R.drawable.msg_pin) {
            PinnedMessages.pin(account, chat, item)
            shown = id
        })
    }

    // In a linked chat, one that is still going out may come back under another id.
    private fun unsent(item: JSONObject) = isLinkedRef(chat) && item.string("direction") == "out" &&
        item.optJSONObject("status")?.string("state").orEmpty().ifEmpty { item.string("state") } in setOf("queued", "connecting", "sending", "offered")

    fun unpin(id: String) = PinnedMessages.unpin(account, chat, setOf(id))

    /** Asks the library for a message that isn't among those loaded. Only while the chat is on screen: it counts as open. */
    private suspend fun find(mark: PinnedMark): PinnedFound = withContext(NonCancellable) {
        val routed = if (group) FriendsHost.request(FriendsHost.HOST, "subscribe", JSONObject().put("view", "group_conversation")
            .put("params", JSONObject().put("group_id", chat.removePrefix("group:")).put("message_id", mark.id)))
        else FriendsHost.request(FriendsHost.HOST, "open_conversation", JSONObject().put("conversation_id", chat).put("message_id", mark.id))
        val sub = routed.reply.optJSONObject("result")?.string("subscription").orEmpty()
        if (sub.isEmpty()) return@withContext if (group && routed.reply.optJSONObject("error")?.string("code") == "not_found") PinnedFound.Gone
            else PinnedFound.Unknown
        try {
            val first = CompletableDeferred<JSONObject>()
            fun take(frame: JSONObject) { frame.optJSONObject("data")?.let(first::complete) }
            routed.snapshot?.let(::take)
            FriendsHost.watch(sub, ::take)
            val data = withTimeoutOrNull(4000) { first.await() } ?: return@withContext PinnedFound.Unknown
            withContext(Dispatchers.Default) { read(data, mark) }
        } finally {
            FriendsHost.unwatch(sub)
            runCatching { FriendsHost.call("unsubscribe", JSONObject().put("subscription", sub)) }
        }
    }

    private fun read(data: JSONObject, mark: PinnedMark): PinnedFound {
        // These have no messages to show, or not yet all of them.
        if (if (group) data.string("state") !in setOf("active", "unavailable")
            else !data.isNull("request") || data.optJSONArray("items") == null || data.optJSONObject("channel")?.optBoolean("loading") == true) return PinnedFound.Unknown
        val item = (if (group) groupBubbles(data) else data.entries("items")).firstOrNull { it.string("item_id") == mark.id }
        return if (item != null && fits(mark, item)) PinnedFound.There(item) else PinnedFound.Gone
    }

    /** Looks how pinned messages further up are now: edited, or deleted. */
    internal suspend fun check(marks: List<PinnedMark>) {
        val gone = mutableSetOf<String>()
        for (mark in marks) when (val found = find(mark)) {
            is PinnedFound.There -> PinnedMessages.saw(chat, found.item)
            PinnedFound.Gone -> gone += mark.id
            PinnedFound.Unknown -> Unit
        }
        if (gone.isNotEmpty()) PinnedMessages.unpin(account, chat, gone)
    }

    /** Goes to a message, and lets the line show [next]. */
    internal fun go(scope: CoroutineScope, mark: PinnedMark, loaded: Boolean, next: String, jump: (String) -> Unit) {
        going?.cancel()
        shown = next
        going = scope.launch {
            if (!loaded && find(mark) == PinnedFound.Gone) {
                unpin(mark.id)
                return@launch
            }
            currentCoroutineContext().ensureActive()
            asked = mark.id
            jump(mark.id)
        }
    }

    /** Scrolls there also when the chat was opened around that message before. */
    @Composable
    fun Follow(list: LazyListState, rows: List<JSONObject>, highlight: String) {
        val scope = rememberCoroutineScope()
        LaunchedEffect(asked, rows, highlight) {
            val target = asked?.takeIf { it == highlight } ?: return@LaunchedEffect
            val at = rowOf(rows, target)
            if (at < 0) return@LaunchedEffect
            asked = null
            // Not in this effect, which starts again now.
            scope.launch { list.animateScrollToItem(at) }
        }
    }
}

@Composable
internal fun rememberPins(account: String, chat: String): ChatPins {
    val context = LocalContext.current.applicationContext
    LaunchedEffect(account) { PinnedMessages.open(context, account) }
    return remember(account, chat) { ChatPins(account, chat) }
}

/** What the line says. [at]: its place among all [of] them, the oldest being 0. */
private data class PinnedView(val mark: PinnedMark, val words: String, val pictures: List<String>, val at: Int, val of: Int)

private val gaps = Regex("\\s+")

private fun wordsOf(item: JSONObject, hasPreview: Boolean): String {
    val coming = coming(item)
    val inYours = if (item.optJSONObject("translation")?.optBoolean("uncertain") == true) "" else translated(item)
    val said = inYours.ifBlank {
        val card = sharedCard(item)
        if (coming != null) coming.string("caption")
        else if (card != null) card.string("caption").ifBlank { card.string("title") }
        else if (item.string("kind") == "transfer") item.string("caption").let { splitCaption(it)?.body ?: it }
        else replyExcerpt(item)
    }
    val name = said.ifBlank {
        when {
            isSticker(item) -> "Sticker"
            coming != null -> if (coming.string("kind") == "video") "Video" else "Photo"
            item.string("kind") != "transfer" -> "Message"
            isVoice(item) -> "Voice message"
            hasPreview && isPhotoOrVideo(item) -> if (isVideo(item)) "Video" else "Photo"
            else -> mediaName(item).ifBlank { item.optJSONObject("file")?.string("name").orEmpty() }.ifBlank { "File" }
        }
    }
    // One line never shows more. The sign at the end keeps hidden words hidden where the text was cut.
    val short = if (name.length > 300) name.take(300).dropLastWhile(Char::isHighSurrogate) + "…" else name
    return previewWords(short).trim().replace(gaps, " ")
}

/** Below the header of a chat. [rows]: the messages loaded now, in any order, or null while there are none yet. */
@Composable
internal fun PinnedLine(pins: ChatPins, rows: List<JSONObject>?, jump: (String) -> Unit) {
    val marks = PinnedMessages.of(pins.account, pins.chat)
    val loaded = remember(pins, rows, marks) {
        val wanted = marks.associateBy { it.id }
        if (wanted.isEmpty()) emptyMap<String, JSONObject>() else rows.orEmpty().filter { it.string("item_id") in wanted }.associateBy { it.string("item_id") }
    }
    val here = remember(loaded, marks) { marks.mapNotNull { mark -> loaded[mark.id]?.takeIf { pins.fits(mark, it) }?.let { mark.id to it } }.toMap() }
    LaunchedEffect(pins, loaded, here) {
        for (item in here.values) PinnedMessages.saw(pins.chat, item)
        // In place of a message that was taken back stands a line that says so.
        val gone = loaded.keys - here.keys
        if (gone.isNotEmpty()) PinnedMessages.unpin(pins.account, pins.chat, gone)
    }
    val away = remember(marks, loaded) { marks.filter { it.id !in loaded } }
    val lifecycle = LocalLifecycleOwner.current
    val live = rows != null
    LaunchedEffect(pins, live, away, lifecycle) {
        if (live && away.isNotEmpty()) lifecycle.repeatOnLifecycle(Lifecycle.State.RESUMED) { pins.check(away) }
    }
    // Oldest first. Those that nothing is known about yet wait.
    val lines = marks.asReversed().mapNotNull { mark -> (here[mark.id] ?: PinnedMessages.seen(pins.chat, mark.id))?.let { mark to it } }
        .sortedBy { (mark, item) -> item.optLong("sent_ms").takeIf { it > 0 } ?: mark.at }
    val at = lines.indexOfFirst { it.first.id == pins.shown }.takeIf { it >= 0 } ?: lines.lastIndex
    val now = lines.getOrNull(at)?.let { (mark, item) ->
        val pictures = remember(item) { previewPaths(item) }
        val words = remember(item, pictures) { wordsOf(item, pictures.isNotEmpty()) }
        PinnedView(mark, words, pictures, at, lines.size)
    }
    // Still drawn while the line goes away.
    var last by remember(pins) { mutableStateOf(now) }
    SideEffect { if (now != null) last = now }
    val scope = rememberCoroutineScope()
    AnimatedVisibility(now != null,
        enter = expandVertically(tween(Motion.SWITCH_MS, easing = Motion.standard)) + fadeIn(tween(Motion.SWITCH_MS)),
        exit = shrinkVertically(tween(Motion.SWITCH_MS, easing = Motion.standard)) + fadeOut(tween(Motion.SWITCH_MS))) {
        (now ?: last)?.let { view ->
            PinnedBar(view, { if (now != null) pins.unpin(view.mark.id) }) {
                if (now != null) pins.go(scope, view.mark, view.mark.id in here, (lines.getOrNull(at - 1) ?: lines.last()).first.id, jump)
            }
        }
    }
}

@Composable
private fun PinnedBar(view: PinnedView, unpin: () -> Unit, open: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    val place = animateFloatAsState(view.at.toFloat(), tween(Motion.SWITCH_MS, easing = Motion.standard), label = "Pinned place")
    Column(Modifier.fillMaxWidth()) {
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Row(Modifier.weight(1f).clickable(onClickLabel = "Show this message", role = Role.Button, onClick = open)
                .semantics { if (view.of > 1) stateDescription = "${view.at + 1} of ${view.of}" }
                .heightIn(min = 48.dp).placeMarks(place, view.of, colors.primary).padding(start = 20.dp, top = 5.dp, bottom = 5.dp),
                verticalAlignment = Alignment.CenterVertically) {
                AnimatedContent(view, Modifier.weight(1f), transitionSpec = {
                    // An older one comes from above, where it is in the chat.
                    val side = if (targetState.at < initialState.at) -1 else 1
                    (slideInVertically(tween(Motion.SWITCH_MS)) { side * it / 2 } + fadeIn(tween(Motion.SWITCH_MS))) togetherWith
                        (slideOutVertically(tween(Motion.SWITCH_MS)) { -side * it / 2 } + fadeOut(tween(Motion.SWITCH_MS)))
                }, label = "Pinned message", contentKey = { it.mark.id }) { one ->
                    Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(9.dp), Alignment.CenterVertically) {
                        if (one.pictures.isNotEmpty()) Box(Modifier.size(34.dp).clip(RoundedCornerShape(4.dp)).background(colors.onSurface.copy(alpha = .08f))) {
                            rememberFixedPicture(one.pictures, 160)?.let { Image(it, null, Modifier.fillMaxSize(), ContentScale.Crop) }
                        }
                        Column(Modifier.weight(1f)) {
                            Text(if (one.at == one.of - 1) "Pinned message" else "Pinned message #${one.at + 1}".asLabel(), color = Tones.heading.now,
                                fontSize = 14.sp, fontWeight = Texts.strong, maxLines = 1, overflow = TextOverflow.Ellipsis)
                            Text(one.words, color = colors.onSurfaceVariant, fontSize = 14.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        }
                    }
                }
            }
            IconButton(unpin, Modifier.size(48.dp)) {
                Icon(painterResource(R.drawable.msg_cancel), "Unpin", Modifier.size(20.dp), tint = colors.onSurfaceVariant)
            }
        }
        HorizontalDivider(thickness = .5.dp, color = colors.outlineVariant)
    }
}

/** The bar on the left: a piece for each pinned message, the newest at the bottom. Up to three are in view, the others move in. */
private fun Modifier.placeMarks(place: State<Float>, count: Int, color: Color) = drawBehind {
    val top = 7.dp.toPx()
    val room = size.height - 2 * top
    val pieces = count.coerceIn(1, 3)
    val gap = 2.dp.toPx()
    val high = (room - gap * (pieces - 1)) / pieces
    if (high <= 0) return@drawBehind
    val wide = 2.dp.toPx()
    val left = if (layoutDirection == LayoutDirection.Ltr) 10.dp.toPx() else size.width - 10.dp.toPx() - wide
    val at = place.value.coerceIn(0f, (count - 1).coerceAtLeast(0).toFloat())
    val first = (at - 1).coerceIn(0f, (count - pieces).coerceAtLeast(0).toFloat())
    fun piece(index: Float, alpha: Float) = drawRoundRect(color, Offset(left, top + (index - first) * (high + gap)), Size(wide, high), CornerRadius(wide / 2), alpha = alpha)
    clipRect(top = top, bottom = top + room) {
        for (index in first.toInt()..minOf(count - 1, first.toInt() + pieces)) piece(index.toFloat(), .4f)
        piece(at, 1f)
    }
}
