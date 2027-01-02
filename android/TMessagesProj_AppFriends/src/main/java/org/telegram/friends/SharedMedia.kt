package org.telegram.friends

import androidx.compose.animation.core.tween
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.grid.rememberLazyGridState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import org.json.JSONArray
import org.json.JSONObject
import java.security.MessageDigest

// The photos, files, links and voice messages of one chat, on pages of their own.
// Looking at them marks nothing as read.

internal enum class SharedKind(val label: String, val icon: Int, val none: String) {
    MEDIA("Media", R.drawable.msg_filled_data_photos, "No photos or videos"),
    FILES("Files", R.drawable.msg_filled_data_files, "No files"),
    LINKS("Links", R.drawable.msg_limit_links, "No links"),
    VOICE("Voice messages", R.drawable.msg_filled_data_voice, "No voice messages"),
}

/** Opens these pages: a conversation, or "group:" and a group; its name; and which page first. */
internal val LocalShowShared = compositionLocalOf<(String, String, SharedKind) -> Unit> { { _, _, _ -> } }

/** What can be in a chat at all: with an older library a group of friends has nothing but text. */
internal fun sharedKinds(chat: String) = if (chat.startsWith("group:") && "groups.files" !in FriendsHost.helperCapabilities()) listOf(SharedKind.LINKS) else SharedKind.entries

internal class SharedItem(val item: JSONObject, val day: String, val link: String = "") {
    val key = item.string("item_id") + "|" + link
}

/** The visible row's identity and offset, without retaining media contents or link addresses. */
internal data class SharedPosition(val kind: SharedKind, val anchor: String?, val index: Int, val offset: Int, val loaded: Int)

private fun sharedAnchor(key: Any?): String? {
    val value = key as? String ?: return null
    val bytes = MessageDigest.getInstance("SHA-256").digest(value.encodeToByteArray())
    return android.util.Base64.encodeToString(bytes, android.util.Base64.NO_WRAP)
}

private fun sharedAnchorIndex(days: List<Pair<String, List<SharedItem>>>, anchor: String): Int {
    var index = 0
    for ((day, entries) in days) {
        if (sharedAnchor("day:$day") == anchor) return index
        index++
        for (entry in entries) {
            if (sharedAnchor(entry.key) == anchor) return index
            index++
        }
    }
    return -1
}

/** One entry for each file, or for each address in a message. */
private fun sharedItems(kind: SharedKind, items: List<JSONObject>) = items.flatMap { item ->
    val day = chatDay(item.optLong("timestamp_ms"))?.let(::dayLabel).orEmpty()
    if (kind != SharedKind.LINKS) return@flatMap listOf(SharedItem(item, day))
    val text = item.string("text")
    val words = if (item.string("kind") == "transfer") item.string("caption") else splitReply(text)?.body ?: text
    // What the sender hid stays hidden here too, until it was shown in the chat.
    val shown = wordsShown(item.string("item_id"))
    val inWords = messageParts(words).flatMap { part -> part.links.filter { shown || !part.hides(it) } }.map { it.address }
    val addresses = inWords + listOfNotNull(sharedCard(item)?.let(::cardAddress)?.ifEmpty { null })
    addresses.filterNot { it.startsWith("mailto:") || it.startsWith("tel:") }.distinct().map { SharedItem(item, day, it) }
}

/** What a chat holds of one kind, newest first. The library answers a page at a time, and once: it is asked again when something changes. */
internal class SharedList(private val chat: String, private val kind: SharedKind) {
    private var items by mutableStateOf<List<JSONObject>?>(null)
    private var next: String? = null
    val entries by derivedStateOf { sharedItems(kind, items.orEmpty()) }
    val asked get() = items != null
    /** How many the library has given, also those that show nothing here. */
    val seen get() = items?.size ?: 0
    var more by mutableStateOf(true)
        private set
    var failed by mutableStateOf(false)
        private set
    // One at a time: a page belongs to what was there when it was asked for.
    private val asking = Mutex()
    val moving get() = items.orEmpty().any { it.optJSONObject("progress") != null }

    fun item(id: String) = items?.firstOrNull { it.string("item_id") == id }

    private suspend fun page(before: String?, most: Int): Pair<List<JSONObject>, String?> {
        val fields = JSONObject().put("conversation_id", chat).put("kind", kind.name.lowercase()).put("limit", most)
        if (before != null) fields.put("before", before)
        val answer = FriendsHost.call("conversation_media", fields)
        return messages(answer.entries("items")) to answer.string("cursor").takeIf { it.isNotEmpty() && answer.optBoolean("more") }
    }

    /** A group's messages have a form of their own. */
    private fun messages(found: List<JSONObject>): List<JSONObject> {
        if (!chat.startsWith("group:")) return found
        val times = found.associate { it.string("history_id") to it.optLong("timestamp_ms") }
        return groupBubbles(JSONObject().put("state", "active").put("messages", JSONArray(found))).asReversed()
            // The chat's own lines between the days are no files.
            .filter { it.string("kind") != "day" }
            .onEach { it.put("timestamp_ms", times[it.string("history_id")] ?: 0L) }
    }

    suspend fun further(restore: SharedPosition? = null, active: () -> Boolean = { true }) = asking.withLock {
        failed = false
        val collected = items.orEmpty().associateByTo(LinkedHashMap()) { it.string("item_id") }
        val target = restore?.loaded?.coerceAtLeast(1) ?: (collected.size + 1)
        var cursor = next
        var canLoad = more
        var received = false
        var checkedAnchor = false
        try {
            while (active() && canLoad) {
                if (collected.size >= target) {
                    val anchor = restore?.anchor
                    if (anchor == null || checkedAnchor) break
                    checkedAnchor = true
                    val days = sharedItems(kind, collected.values.toList()).groupBy { it.day }.toList()
                    if (sharedAnchorIndex(days, anchor) >= 0) break
                    // New arrivals can put the former anchor just beyond the old loaded count.
                }
                val (found, after) = page(cursor, 60)
                if (!active()) return@withLock
                for (item in found) collected.putIfAbsent(item.string("item_id"), item)
                received = true
                cursor = after
                canLoad = after != null
            }
        } catch (cancel: CancellationException) { throw cancel }
        catch (_: Exception) { if (active()) failed = true }
        if (received && active()) {
            items = collected.values.toList()
            next = cursor
            more = canLoad
        }
    }

    /** What is there already as it is now: something is being downloaded, was deleted, or came in. */
    suspend fun refresh() = asking.withLock {
        val before = items ?: return@withLock
        try {
            var fresh = emptyList<JSONObject>()
            var cursor: String? = null
            do {
                val (found, after) = page(cursor, (before.size - fresh.size).coerceIn(20, 100))
                fresh = fresh + found
                cursor = after
            } while (cursor != null && fresh.size < before.size)
            items = fresh.distinctBy { it.string("item_id") }
            next = cursor
            more = cursor != null
        } catch (cancel: CancellationException) { throw cancel }
        catch (_: Exception) { }
    }
}

/** The way to them from the page of a person, a group or a chat. */
@Composable
internal fun SharedMediaRow(chat: String, title: String) {
    if (isChannelRef(chat) || "conversation.media" !in FriendsHost.helperCapabilities()) return
    val show = LocalShowShared.current
    ContactSection {
        Row(Modifier.fillMaxWidth().padding(4.dp)) {
            for (kind in sharedKinds(chat)) Column(Modifier.weight(1f).clip(RoundedCornerShape(12.dp)).clickable { show(chat, title, kind) }
                .heightIn(min = 72.dp).padding(horizontal = 4.dp, vertical = 10.dp), Arrangement.spacedBy(5.dp), Alignment.CenterHorizontally) {
                Icon(painterResource(kind.icon), null, Modifier.size(24.dp), tint = MaterialTheme.colorScheme.primary)
                Text(if (kind == SharedKind.VOICE) "Voice" else kind.label, fontSize = 13.sp, lineHeight = 16.sp, textAlign = TextAlign.Center)
            }
        }
    }
}

@Composable
internal fun SharedMedia(chat: String, title: String, first: SharedKind, restore: SharedPosition?, ready: Boolean,
                         back: () -> Unit, showInChat: (String, SharedPosition) -> Unit) {
    val kinds = remember(chat) { sharedKinds(chat) }
    val lists = remember(chat, ready) { kinds.associateWith { SharedList(chat, it) } }
    val pager = rememberPagerState(kinds.indexOf(first).coerceAtLeast(0)) { kinds.size }
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    var error by remember { mutableStateOf<String?>(null) }
    var pending by remember { mutableStateOf<PendingAction?>(null) }
    var link by remember { mutableStateOf<Pair<String, String>?>(null) }
    val current = lists.getValue(kinds[pager.settledPage.coerceIn(kinds.indices)])
    val restoreList = restore?.let { lists[it.kind] }
    var restored by remember(restoreList, restore) { mutableStateOf(restoreList == null) }
    var freshlyRestored by remember(restoreList, restore) { mutableStateOf(false) }
    val routeActive = LocalGalleryRouteActive.current
    if (ready && routeActive() && restore != null && restoreList != null && !restored) LaunchedEffect(restoreList, restore) {
        restoreList.further(restore, routeActive)
        if (routeActive()) {
            freshlyRestored = restoreList.asked
            restored = true
        }
    }
    VoiceStops(chat) { current.entries.map { it.item } }
    if (ready && restored) LaunchedEffect(current) {
        val refresh = !freshlyRestored || current !== restoreList
        freshlyRestored = false
        if (refresh) current.refresh()
        launch { FriendsHost.list.drop(1).collectLatest { delay(700); current.refresh() } }
        snapshotFlow { current.moving }.collectLatest { moving ->
            if (moving) while (true) {
                delay(1200)
                if (current.moving) current.refresh()
            }
        }
    }

    val files = rememberFileActions { error = it }
    fun send(command: MessageCommand) {
        error = null
        scope.launch {
            try { FriendsHost.call(command.name, command.arguments()) }
            catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { error = "Couldn’t download this. Try again." }
            current.refresh()
        }
    }
    // What was here before, or is only waiting to be fetched, needs no question.
    fun oneTap(item: JSONObject) = isLinkedRef(chat) || chat.startsWith("group:") || item.optJSONObject("get") != null
    fun fetch(item: JSONObject): (() -> Unit)? {
        val action = item.entries("actions").firstOrNull { it.string("action") in downloads } ?: return null
        val command = messageCommand(item, action) ?: return null
        return {
            if (oneTap(item) || command.name != "accept_offer") send(command)
            else pending = PendingAction(item.string("item_id"), command, action.optJSONObject("confirm"))
        }
    }
    fun open(item: JSONObject, source: SharedList, inChat: () -> Unit) {
        if (hasFile(item)) files.open(item, source.entries.map { it.item }.asReversed())
        else fetch(item)?.invoke() ?: inChat()
    }
    fun showMessage(item: JSONObject, kind: SharedKind, loaded: Int, index: Int, offset: Int, key: Any?) {
        val id = item.string("item_id")
        if (ready && routeActive() && id.isNotBlank()) {
            showInChat(id, SharedPosition(kind, sharedAnchor(key), index, offset, loaded))
        }
    }
    link?.let { (address, server) -> DoubtfulLink(address, server) { link = null } }
    pending?.let { operation ->
        ActionConfirmation(operation, { pending = null }) {
            pending = null
            val item = current.item(operation.itemId)
            if (item != null && operation.stillOffered(JSONObject().put("items", JSONArray().put(item)))) send(operation.command)
            else error = "This file is no longer available."
        }
    }

    Column(Modifier.fillMaxSize()) {
        Header(title, back = back)
        if (kinds.size > 1) PrimaryTabRow(pager.currentPage, containerColor = MaterialTheme.colorScheme.surface) {
            kinds.forEachIndexed { index, tab ->
                Tab(pager.currentPage == index, { scope.launch { pager.animateScrollToPage(index, animationSpec = tween(Motion.SHOW_MS, easing = Motion.easeOutQuint)) } }, Modifier.heightIn(min = 48.dp)) {
                    Text(if (tab == SharedKind.VOICE) "Voice" else tab.label, fontWeight = FontWeight.Medium, maxLines = 1)
                }
            }
        }
        HorizontalPager(pager, Modifier.fillMaxWidth().weight(1f)) { index ->
            val shown = kinds[index]
            val list = lists.getValue(shown)
            val position = restore?.takeIf { it.kind == shown }
            if (position != null && !restored) {
                Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) { CircularProgressIndicator() }
                return@HorizontalPager
            }
            val entries = list.entries
            val end: @Composable () -> Unit = { SharedEnd(list, shown, entries.isEmpty(), ready) }
            val days = remember(entries) { entries.groupBy { it.day }.toList() }
            val (start, offset) = remember(list, position) {
                if (position == null) 0 to 0 else {
                    val found = position.anchor?.let { sharedAnchorIndex(days, it) } ?: -1
                    if (found >= 0) found to position.offset
                    else position.index.coerceIn(0, (entries.size + days.size - 1).coerceAtLeast(0)) to 0
                }
            }
            if (shown == SharedKind.MEDIA) {
                val scroll = rememberLazyGridState(start, offset)
                LazyVerticalGrid(GridCells.Adaptive(108.dp), Modifier.fillMaxSize(), state = scroll, contentPadding = PaddingValues(2.dp),
                    horizontalArrangement = Arrangement.spacedBy(2.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    for ((day, group) in days) {
                        item(key = "day:$day", span = { GridItemSpan(maxLineSpan) }) { SharedDay(day) }
                        items(group, key = { it.key }) { entry ->
                            val inChat = {
                                val at = scroll.firstVisibleItemIndex
                                showMessage(entry.item, shown, list.seen, at, scroll.firstVisibleItemScrollOffset,
                                    scroll.layoutInfo.visibleItemsInfo.firstOrNull { it.index == at }?.key)
                            }
                            SharedPicture(entry.item, { files.choices(entry.item) }, { open(entry.item, list, inChat) }, inChat)
                        }
                    }
                    // Without a key: it is there first, and the list would stay with it at the bottom when the rest comes.
                    item(span = { GridItemSpan(maxLineSpan) }) { end() }
                }
            } else {
                val scroll = rememberLazyListState(start, offset)
                LazyColumn(Modifier.fillMaxSize(), state = scroll) {
                    for ((day, group) in days) {
                        item(key = "day:$day") { SharedDay(day) }
                        items(group, key = { it.key }) { entry ->
                            val item = entry.item
                            val from = if (item.string("direction") == "out") "You" else item.string("sender").ifBlank { title }
                            val line = listOf(from, item.string("time_label")).filter { it.isNotBlank() }.joinToString(" · ")
                            val inChat = {
                                val at = scroll.firstVisibleItemIndex
                                showMessage(item, shown, list.seen, at, scroll.firstVisibleItemScrollOffset,
                                    scroll.layoutInfo.visibleItemsInfo.firstOrNull { it.index == at }?.key)
                            }
                            when (shown) {
                                SharedKind.LINKS -> SharedLink(entry.link, item, line, { doubtful(entry.link)?.let { link = entry.link to it } ?: openLink(context, entry.link) }, inChat)
                                SharedKind.VOICE -> SharedRow("Show in chat", inChat, inChat, { files.choices(item) }) {
                                    Column(Modifier.weight(1f)) {
                                        Text(line, fontSize = 13.sp, color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                        VoiceContent(item, false, oneTap(item), fetch(item))
                                    }
                                }
                                else -> SharedFile(item, line, { files.choices(item) }, { open(item, list, inChat) }, inChat)
                            }
                        }
                    }
                    item { end() }
                }
            }
        }
        error?.let { Text(it, Modifier.padding(12.dp), color = MaterialTheme.colorScheme.error) }
    }
}

@Composable
private fun SharedDay(day: String) = Text(day.asLabel(), Modifier.fillMaxWidth().padding(start = 14.dp, top = 14.dp, bottom = 6.dp),
    color = Tones.heading.now, style = Texts.heading)

/** Below the last one. The next ones come as soon as it is in sight. */
@Composable
private fun SharedEnd(list: SharedList, kind: SharedKind, empty: Boolean, ready: Boolean) {
    val colors = MaterialTheme.colorScheme
    val scope = rememberCoroutineScope()
    if (ready && list.more && !list.failed) LaunchedEffect(list, list.seen) { list.further() }
    Column(Modifier.fillMaxWidth().padding(horizontal = 24.dp, vertical = if (empty) 48.dp else 18.dp), Arrangement.spacedBy(6.dp), Alignment.CenterHorizontally) {
        when {
            list.failed -> {
                Text("Couldn’t load them.", color = colors.error)
                TextButton({ scope.launch { list.further() } }) { Text("Try again") }
            }
            list.more -> CircularProgressIndicator(Modifier.size(28.dp), strokeWidth = 2.5.dp)
            empty -> Text(kind.none + " in this chat", color = colors.onSurfaceVariant)
        }
    }
}

/** A tap opens it. Holding it offers the way to its message. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun SharedRow(tap: String, open: () -> Unit, inChat: () -> Unit, choices: () -> List<MenuChoice> = { emptyList() }, content: @Composable RowScope.() -> Unit) {
    var menu by remember { mutableStateOf(false) }
    Box {
        Row(Modifier.fillMaxWidth().combinedClickable(onClickLabel = tap, onLongClickLabel = "Options", onLongClick = { menu = true }, onClick = open)
            .heightIn(min = 60.dp).padding(horizontal = 14.dp, vertical = 8.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically, content)
        SharedMenu(menu, { menu = false }, choices, inChat)
    }
}

@Composable
private fun SharedMenu(shown: Boolean, close: () -> Unit, choices: () -> List<MenuChoice>, inChat: () -> Unit) {
    DropdownMenu(shown, close) {
        DropdownMenuItem({ Text("Show in chat") }, { close(); inChat() })
        for (choice in choices()) DropdownMenuItem({ Text(choice.title) }, { close(); choice.run?.invoke() })
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun SharedPicture(item: JSONObject, choices: () -> List<MenuChoice>, open: () -> Unit, inChat: () -> Unit) {
    var menu by remember { mutableStateOf(false) }
    val image = rememberMessageImage(item, most = 400)
    val video = item.string("media") == "video"
    val progress = item.optJSONObject("progress")
    val waits = progress == null && item.entries("actions").any { it.string("action") in downloads }
    val plays = video && hasFile(item)
    Box(Modifier.aspectRatio(1f).background(MaterialTheme.colorScheme.surfaceContainerHighest)
        .combinedClickable(onClickLabel = "Open", onLongClickLabel = "Options", onLongClick = { menu = true }, onClick = open), Alignment.Center) {
        if (image != null) Image(image, mediaName(item).ifBlank { if (video) "Video" else "Photo" }, Modifier.fillMaxSize(), ContentScale.Crop)
        else if (progress == null && !waits && !plays) Icon(painterResource(R.drawable.msg_filled_data_photos), if (video) "Video" else "Photo", Modifier.size(28.dp),
            tint = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = .5f))
        if (progress != null || waits || plays) Box(Modifier.size(38.dp).background(Color.Black.copy(alpha = .5f), CircleShape), Alignment.Center) {
            if (progress?.optBoolean("determinate") == true) CircularProgressIndicator({ progress.optDouble("fraction", 0.0).toFloat().coerceIn(0f, 1f) },
                Modifier.size(30.dp), color = Color.White, strokeWidth = 2.dp, trackColor = Color.Transparent)
            else if (progress != null) CircularProgressIndicator(Modifier.size(30.dp), color = Color.White, strokeWidth = 2.dp)
            else Icon(painterResource(if (waits) R.drawable.msg_download else R.drawable.ic_play), if (waits) "Not downloaded" else "Video", Modifier.size(24.dp), tint = Color.White)
        }
        val length = item.optLong("duration_ms")
        if (video && length > 0) Text(voiceTime(length).asLabel(), Modifier.align(Alignment.BottomEnd).padding(4.dp)
            .background(Color.Black.copy(alpha = .5f), RoundedCornerShape(8.dp)).padding(horizontal = 6.dp), color = Color.White, fontSize = 12.sp)
        SharedMenu(menu, { menu = false }, choices, inChat)
    }
}

@Composable
private fun SharedFile(item: JSONObject, line: String, choices: () -> List<MenuChoice>, open: () -> Unit, inChat: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    val file = item.optJSONObject("file")
    val name = file?.string("name").orEmpty().ifBlank { "File" }
    val picture = item.optJSONObject("thumbnail")?.string("path").orEmpty()
    val image = rememberPicture(picture, 200)
    SharedRow("Open", open, inChat, choices) {
        Box(Modifier.size(46.dp).clip(RoundedCornerShape(8.dp)).background(colors.primary.copy(alpha = .13f)), Alignment.Center) {
            if (image != null) Image(image, null, Modifier.fillMaxSize(), ContentScale.Crop)
            else Text(name.substringAfterLast('.', "").take(4).uppercase(), color = colors.primary, fontSize = 12.sp, fontWeight = FontWeight.Bold, maxLines = 1)
        }
        Column(Modifier.weight(1f), Arrangement.spacedBy(2.dp)) {
            Text(name, style = Texts.row, maxLines = 2, overflow = TextOverflow.Ellipsis)
            val here = item.string("state") in setOf("received", "delivered")
            Text(listOf(file?.string("size_label").orEmpty(), if (here) "" else item.string("status_label"), line).filter { it.isNotBlank() }.joinToString(" · "),
                color = colors.onSurfaceVariant, fontSize = 13.sp, maxLines = 2, overflow = TextOverflow.Ellipsis)
            item.optJSONObject("progress")?.takeIf { it.optBoolean("determinate") }?.let {
                LinearProgressIndicator({ it.optDouble("fraction", 0.0).toFloat().coerceIn(0f, 1f) }, Modifier.fillMaxWidth().padding(top = 3.dp))
            }
        }
    }
}

@Composable
private fun SharedLink(address: String, item: JSONObject, line: String, open: () -> Unit, inChat: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    val card = remember(item) { sharedCard(item)?.takeIf { cardAddress(it) == address } }
    val host = remember(address) { android.net.Uri.parse(address).host.orEmpty().removePrefix("www.") }
    SharedRow("Open", open, inChat) {
        Box(Modifier.size(46.dp).clip(RoundedCornerShape(8.dp)).background(colors.primary.copy(alpha = .13f)), Alignment.Center) {
            Text(host.take(1).uppercase(), color = colors.primary, fontSize = 20.sp, fontWeight = FontWeight.Bold)
        }
        Column(Modifier.weight(1f), Arrangement.spacedBy(2.dp)) {
            Text(card?.string("title").orEmpty().ifBlank { host }, style = Texts.personName, maxLines = 2, overflow = TextOverflow.Ellipsis)
            Text(address, color = colors.primary, fontSize = 14.sp, maxLines = 2, overflow = TextOverflow.Ellipsis,
                style = LocalTextStyle.current.leftToRight())
            Text(line, color = colors.onSurfaceVariant, fontSize = 13.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
    }
}
