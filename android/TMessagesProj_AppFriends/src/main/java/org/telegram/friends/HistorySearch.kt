package org.telegram.friends

import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.core.Easing
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import org.json.JSONObject
import org.telegram.ui.Components.CubicBezierInterpolator

internal data class HistoryScope(val direct: String? = null, val group: String? = null) {
    init {
        require(direct == null || (direct.isNotBlank() && group == null && !direct.startsWith("group:")))
        require(group == null || validGroupId(group))
    }
    val global get() = direct == null && group == null

    fun request(query: String, offset: Int, extended: Boolean): JSONObject {
        require(query.isNotBlank() && query.length <= 200 && offset >= 0)
        require(extended || (offset == 0 && group == null))
        return JSONObject().put("query", query).put("limit", 50).apply {
            when {
                group != null -> put("group_id", group)
                direct != null -> put("conversation_id", direct)
                extended -> put("include_groups", true)
            }
            if (offset > 0) put("offset", offset)
        }
    }

    fun accepts(hit: JSONObject): Boolean {
        val thread = hit.string("conversation_id")
        val gid = hit.string("group_id")
        if (thread.isBlank() || hit.string("message_id").isBlank()) return false
        if (gid.isNotEmpty()) return direct == null && validGroupId(gid) &&
            thread == "group:$gid" && (global || group == gid)
        return group == null && !thread.startsWith("group:") && !thread.startsWith("group/") &&
            (global || thread == direct)
    }
}

internal data class HistoryPage(
    val hits: List<JSONObject> = emptyList(), val offset: Int = 0, val more: Boolean = false,
) {
    fun append(scope: HistoryScope, reply: JSONObject, extended: Boolean): HistoryPage {
        val page = reply.entries("results")
        require(page.size <= 50 && page.all(scope::accepts))
        val minNext = Math.addExact(offset, page.size)
        // An excerpt can be suppressed by the helper after matching (e.g.
        // a hidden mention). Such records still count towards the cursor.
        val next = reply.optInt("next_offset", minNext)
        require(next >= minNext && next - offset <= 50)
        // New arrivals can shift offset-based pages. Advance by the number read
        // while keeping previously displayed matches stable and unique.
        val all = (hits + page).distinctBy { it.string("conversation_id") to it.string("message_id") }
        return HistoryPage(all, next, extended && reply.optBoolean("more") && next > offset)
    }
}

// Search text and excerpts live only in the foreground account's composition.
// Global and scoped search both use the private local history index.
internal data class HistoryReturn(val query: String, val examined: Int)

internal class HistorySearch(val scope: HistoryScope, val extended: Boolean, private val jump: (String) -> Unit) {
    var input by mutableStateOf<String?>(null)
        private set
    var page by mutableStateOf(HistoryPage())
        private set
    var index by mutableIntStateOf(0)
        private set
    var list by mutableStateOf(false)
    var loading by mutableStateOf(false)
        private set
    var failed by mutableStateOf(false)
        private set
    var revision by mutableIntStateOf(0)
        private set
    private var advance = false
    private var lastJumpedHit: String? = null
    private var restoreThrough = 0
    var focusOnOpen by mutableStateOf(true)
        private set

    fun returnState(): HistoryReturn? = input?.let { HistoryReturn(it, page.offset) }

    fun restore(saved: HistoryReturn) {
        focusOnOpen = false
        input = saved.query
        page = HistoryPage()
        index = 0
        advance = false
        failed = false
        loading = saved.query.isNotBlank()
        restoreThrough = if (loading) saved.examined.coerceIn(1, 200) else 0
        revision++
    }
    val visible get() = input != null
    val hits get() = page.hits

    fun edit(value: String?) {
        val previous = input
        input = value?.take(200)?.dropLastWhile { it.isHighSurrogate() }
        if (input == previous) return
        restoreThrough = 0
        page = HistoryPage()
        index = 0
        advance = false
        failed = false
        loading = !input.isNullOrBlank()
        if (!visible) {
            list = false
            focusOnOpen = true
        }
        revision++
    }

    fun select(position: Int) {
        if (position !in hits.indices) return
        index = position
        list = false
        val hit = hits[position].string("message_id")
        lastJumpedHit = hit
        jump(hit)
    }

    fun leaveResultsList() {
        list = false
        if (scope.global) return
        val hit = hits.getOrNull(index)?.string("message_id") ?: return
        if (hit != lastJumpedHit) select(index)
    }

    fun more(next: Boolean = false) {
        if (loading || (!page.more && !failed)) return
        advance = next
        failed = false
        loading = true
        revision++
    }

    // [generation] is the revision this was started for. One that starts late, after the next letter, leaves the
    // search to the next: cancelled in its place, it would end it without an answer.
    suspend fun fetch(generation: Int, request: suspend (JSONObject) -> JSONObject) {
        if (!loading || generation != revision) return
        val query = input?.trim().orEmpty()
        val before = hits.size
        var pages = 0
        try {
            if (page.offset == 0) delay(180)
            do {
                val response = request(scope.request(query, page.offset, extended))
                currentCoroutineContext().ensureActive()
                if (generation != revision) return
                page = page.append(scope, response, extended)
                pages++
            } while (page.more && if (restoreThrough > 0) pages < 4 && page.offset < restoreThrough else hits.size == before)
            if (!scope.global && !list && (advance || before == 0) && hits.size > before) select(before)
        } catch (cancel: CancellationException) {
            throw cancel
        } catch (_: Exception) {
            if (generation == revision) failed = true
        } finally {
            if (generation == revision) {
                restoreThrough = 0
                loading = false
            }
        }
    }
}

@Composable
internal fun rememberHistorySearch(
    account: String, scope: HistoryScope, ready: Boolean,
    extended: Boolean = ready && "groups.search" in FriendsHost.helperCapabilities(),
    active: Boolean = true,
    tab: String? = null,
    query: suspend (JSONObject) -> JSONObject = { FriendsHost.call("search_messages", it) },
    jump: (String) -> Unit = {},
): HistorySearch {
    val currentJump by rememberUpdatedState(jump)
    val search = remember(account, scope, ready, extended, tab) { HistorySearch(scope, extended) { currentJump(it) } }
    val revision = search.revision
    LaunchedEffect(search, revision) {
        if (ready) search.fetch(revision, query)
    }
    BackHandler(active && search.visible) {
        if (search.list) search.leaveResultsList() else search.edit(null)
    }
    return search
}

@Composable
internal fun SearchHeader(search: HistorySearch, label: String? = null, content: @Composable () -> Unit) =
    SearchBar(search.input, label ?: if (search.scope.global) "Search chats and messages" else "Search messages", search::edit, floats = !search.scope.global, focusOnOpen = search.focusOnOpen, content = content)

/** The top of a page, [content], or the field to search it. [input] is null while nobody searches. */
@Composable
internal fun SearchBar(input: String?, hint: String, edit: (String?) -> Unit, floats: Boolean = false,
    focusOnOpen: Boolean = true, content: @Composable () -> Unit) {
    val ease = remember { Easing { CubicBezierInterpolator.EASE_OUT.getInterpolation(it) } }
    AnimatedContent(input != null, transitionSpec = {
        (fadeIn(tween(155, easing = ease)) togetherWith fadeOut(tween(100))).using(null)
    }, label = "Search chat") { active ->
        if (!active) content() else Column {
            val focus = remember { FocusRequester() }
            val keyboard = LocalSoftwareKeyboardController.current
            val colors = MaterialTheme.colorScheme
            fun close() {
                keyboard?.hide()
                edit(null)
            }
            val field: @Composable RowScope.() -> Unit = {
                BasicTextField(input.orEmpty(), edit, Modifier.weight(1f).focusRequester(focus),
                    singleLine = true, textStyle = LocalTextStyle.current.copy(fontSize = 18.sp, color = colors.onSurface),
                    cursorBrush = SolidColor(colors.primary),
                    keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search, autoCorrectEnabled = false),
                    keyboardActions = KeyboardActions(onSearch = { keyboard?.hide() })) { inner ->
                    Box(Modifier.fillMaxWidth().padding(6.dp), contentAlignment = Alignment.CenterStart) {
                        if (input.isNullOrEmpty()) Text(hint, fontSize = 18.sp,
                            color = colors.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        inner()
                    }
                }
                if (!input.isNullOrEmpty()) TelegramButton(R.drawable.msg_cancel, "Clear search") {
                    edit("")
                    focus.requestFocus()
                    keyboard?.show()
                }
            }
            if (floats) ChatBar {
                BackCapsule("Close search", ::close)
                Capsule(Modifier.weight(1f), side = 8.dp, content = field)
                Capsule(side = 1.dp) { LastButton() }
            } else {
                Row(Modifier.fillMaxWidth().keepClear().height(headerHeight()).padding(horizontal = 6.dp),
                    verticalAlignment = Alignment.CenterVertically) {
                    TelegramButton(R.drawable.msg_arrow_back, "Close search", onClick = ::close)
                    field()
                    ScanButton()
                }
                HorizontalDivider(thickness = .5.dp, color = colors.outlineVariant)
            }
            LaunchedEffect(focus) { if (focusOnOpen) focus.requestFocus() }
        }
    }
}

// Telegram ChatActivity presents an inline result counter, directional arrows
// and a switch between a list of matches and their original positions in chat.
@Composable
internal fun SearchControls(search: HistorySearch) {
    val keyboard = LocalSoftwareKeyboardController.current
    val count = search.hits.size
    val at = search.index
    Row(Modifier.fillMaxWidth().keepClear().padding(start = Sizes.fieldSide, end = Sizes.fieldSide, top = 4.dp, bottom = Sizes.fieldBottom)
        .floating(RoundedCornerShape(Sizes.capsuleCorner)).heightIn(min = Sizes.capsule).padding(horizontal = 4.dp),
        verticalAlignment = Alignment.CenterVertically) {
        TelegramButton(R.drawable.msg_go_up, "Older match", enabled = at + 1 < count || search.page.more && !search.loading) {
            keyboard?.hide()
            if (at + 1 < count) search.select(at + 1) else search.more(next = true)
        }
        TelegramButton(R.drawable.msg_go_down, "Newer match", enabled = at > 0) {
            keyboard?.hide()
            search.select(at - 1)
        }
        if (search.failed) TextButton({ search.more() }, Modifier.weight(1f)) { Text("Retry") }
        else Text(when {
            count > 0 -> ("${at + 1} of $count" + if (search.page.more || (!search.extended && count == 50)) "+" else "").asLabel()
            search.loading -> "Searching…"
            search.input.isNullOrBlank() -> ""
            else -> "No results"
        }, Modifier.weight(1f).padding(start = 6.dp), fontWeight = FontWeight.Medium, fontSize = 15.sp)
        if (count > 0) TextButton({
            keyboard?.hide()
            if (search.list) search.select(at) else search.list = true
        }) { Text(if (search.list) "Show in chat" else "Show list") }
    }
}

@Composable
internal fun SearchList(search: HistorySearch, over: OverChat) {
    val keyboard = LocalSoftwareKeyboardController.current
    Surface(Modifier.fillMaxSize().behind(over)) {
        val position = rememberLazyListState(search.index)
        LazyColumn(state = position, contentPadding = over.padding(0.dp, 0.dp)) {
            itemsIndexed(search.hits, key = { _, hit -> hit.string("message_id") }) { index, hit ->
                Column(Modifier.fillMaxWidth().clickable { keyboard?.hide(); search.select(index) }
                    .padding(horizontal = 16.dp, vertical = 10.dp)) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Text(hit.string("sender_label"), Modifier.weight(1f), color = MaterialTheme.colorScheme.primary,
                            fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        Text(hit.string("time_label").asLabel(), color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 13.sp)
                    }
                    val color = MaterialTheme.colorScheme.primary
                    Text(buildAnnotatedString {
                        val parts = hit.entries("excerpt")
                        val seen = veiled(parts.joinToString("") { it.string("text") })
                        var at = 0
                        for (part in parts) {
                            val words = seen.substring(at, at + part.string("text").length)
                            at += words.length
                            if (part.optBoolean("match")) withStyle(SpanStyle(color, fontWeight = FontWeight.Bold)) {
                                append(words)
                            } else append(words)
                        }
                    }, maxLines = 2, overflow = TextOverflow.Ellipsis)
                }
                HorizontalDivider()
            }
            if (search.page.more) item { MoreSearchResults(search) }
        }
    }
}

@Composable
internal fun MoreSearchResults(search: HistorySearch) {
    TextButton({ search.more() }, Modifier.fillMaxWidth(), enabled = !search.loading) {
        Text(if (search.failed) "Retry search" else "More results")
    }
}
