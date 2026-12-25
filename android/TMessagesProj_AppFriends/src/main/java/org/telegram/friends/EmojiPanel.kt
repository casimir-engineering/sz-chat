package org.telegram.friends

import android.content.Context
import android.view.KeyEvent
import android.view.inputmethod.InputMethodManager
import android.widget.EditText
import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.grid.rememberLazyGridState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.edit
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull

/** Whether the emoji stand below a writing field in place of the keyboard. */
@Stable
internal class EmojiPanelState {
    internal enum class Phase { CLOSED, OPEN, LEAVING, FALLING }
    internal var phase by mutableStateOf(Phase.CLOSED)
    val open get() = phase == Phase.OPEN

    fun toggle(editor: EditText?) {
        val keyboard = editor?.context?.getSystemService(InputMethodManager::class.java)
        if (open) {
            phase = Phase.LEAVING
            editor?.requestFocus()
            if (editor != null) keyboard?.showSoftInput(editor, 0)
        } else {
            phase = Phase.OPEN
            if (editor != null) keyboard?.hideSoftInputFromWindow(editor.windowToken, 0)
        }
    }
    fun close() { if (open) phase = Phase.FALLING }
}

/** Puts [emoji] where the cursor is. */
internal fun EditText.insert(emoji: String) {
    val from = minOf(selectionStart, selectionEnd).coerceIn(0, length())
    val to = maxOf(selectionStart, selectionEnd).coerceIn(from, length())
    text.replace(from, to, emoji)
    setSelection((from + emoji.length).coerceAtMost(length()))
}

/**
 * Stands below the writing field, as high as the keyboard was, so that the field stays where it is when they change places.
 * [sticker] sends one of the person's stickers. Without it there are only emoji.
 */
@Composable
internal fun EmojiPanel(state: EmojiPanelState, editor: EditText?, ready: Boolean = true, report: (String?) -> Unit = {}, sticker: ((OwnSticker) -> Unit)? = null) {
    val context = LocalContext.current
    val density = LocalDensity.current
    val focus = LocalFocusManager.current
    val prefs = remember { context.getSharedPreferences("emoji", Context.MODE_PRIVATE) }
    val ime = WindowInsets.ime
    val bars = WindowInsets.systemBars
    // The page above already makes room for the keyboard; only what is still missing is added here.
    val keyboard by remember(density) { derivedStateOf { (ime.getBottom(density) - bars.getBottom(density)).coerceAtLeast(0) } }
    val least = with(density) { 200.dp.roundToPx() }
    var height by remember { mutableIntStateOf(prefs.getInt("height", with(density) { 290.dp.roundToPx() })) }
    LaunchedEffect(Unit) {
        snapshotFlow { keyboard }.collectLatest {
            delay(300)
            if (it > least && it != height) { height = it; prefs.edit { putInt("height", it) } }
        }
    }
    if (state.phase == EmojiPanelState.Phase.CLOSED) return
    var searching by remember { mutableStateOf(false) }
    var stickers by remember { mutableStateOf(prefs.getBoolean("stickers", false)) }
    val rise = remember { Animatable(if (keyboard > 0) 1f else 0f) }
    LaunchedEffect(state.phase) {
        when (state.phase) {
            EmojiPanelState.Phase.OPEN -> {
                rise.animateTo(1f, tween(200))
                // Once the keyboard has gone, it only comes back when somebody taps the writing field.
                withTimeoutOrNull(1000) { snapshotFlow { keyboard }.first { it == 0 } }
                snapshotFlow { keyboard > 0 && !searching && editor?.isFocused == true }.first { it }
                state.phase = EmojiPanelState.Phase.LEAVING
            }
            EmojiPanelState.Phase.LEAVING -> {
                withTimeoutOrNull(700) { snapshotFlow { keyboard }.first { it >= height } }
                state.phase = EmojiPanelState.Phase.CLOSED
            }
            EmojiPanelState.Phase.FALLING -> {
                rise.animateTo(0f, tween(180))
                state.phase = EmojiPanelState.Phase.CLOSED
            }
            else -> Unit
        }
    }
    BackHandler(state.open) { if (searching) focus.clearFocus() else state.close() }
    val shown = with(density) {
        val rest = (height * rise.value - keyboard).coerceAtLeast(0f)
        (if (searching) maxOf(rest, 230.dp.toPx()) else rest).toDp()
    }
    val ground = Tones.menu.now
    Box(Modifier.fillMaxWidth().height(shown).drawBehind {
        // Behind the buttons of the phone too.
        drawRect(ground, size = androidx.compose.ui.geometry.Size(size.width, size.height + bars.getBottom(this) * rise.value))
    }.clipToBounds().pointerInput(Unit) { }, Alignment.TopCenter) {
        Box(Modifier.fillMaxWidth().requiredHeight(maxOf(shown, 230.dp)).wrapContentHeight(Alignment.Top)) {
            Column(Modifier.fillMaxSize()) {
                if (sticker != null && stickers) StickerGrid(Modifier.weight(1f).fillMaxWidth(), ready, report, sticker)
                else EmojiGrid(Modifier.weight(1f).fillMaxWidth(), onSearch = { searching = it }, erase = {
                    editor?.dispatchKeyEvent(KeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_DEL))
                    editor?.dispatchKeyEvent(KeyEvent(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_DEL))
                }) { editor?.insert(it) }
                if (sticker != null && !searching) PanelParts(stickers) { stickers = it; prefs.edit { putBoolean("stickers", it) } }
            }
        }
    }
}

/**
 * All emoji in groups, with a search and the ones used last. Hold one with a skin tone to change the tone of all.
 * [erase]: shows a key that takes the last character away. [onSearch] says whether the search field is in use.
 */
@Composable
internal fun EmojiGrid(modifier: Modifier = Modifier, onSearch: (Boolean) -> Unit = {}, erase: (() -> Unit)? = null, choose: (String) -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val colors = MaterialTheme.colorScheme
    LaunchedEffect(Unit) { EmojiList.load(context) }
    val groups = EmojiList.groups
    // They stay in their places while one after the other is tapped.
    val recent = remember(groups) { EmojiList.recent }
    var typed by remember { mutableStateOf("") }
    val results = remember(typed, groups) { if (typed.isBlank()) null else EmojiList.search(typed) }
    val grid = rememberLazyGridState()
    LaunchedEffect(typed) { if (typed.isNotEmpty()) grid.scrollToItem(0) }
    // Where each group's title is in the grid. The recent ones come first, if there are any.
    val starts = remember(groups, recent) {
        var at = if (recent.isEmpty()) 0 else recent.size + 1
        groups.map { group -> at.also { at += group.emoji.size + 1 } }
    }
    fun use(emoji: String) {
        EmojiList.used(context, emoji)
        choose(emoji)
    }
    Column(modifier) {
        Row(Modifier.fillMaxWidth().padding(horizontal = 6.dp), verticalAlignment = Alignment.CenterVertically) {
            val current by remember(starts) { derivedStateOf { starts.indexOfLast { it <= grid.firstVisibleItemIndex } } }
            if (recent.isNotEmpty()) Tab(R.drawable.msg_emoji_recent, "Recently used", results == null && current < 0, Modifier.weight(1f)) {
                typed = ""; scope.launch { grid.scrollToItem(0) }
            }
            groups.forEachIndexed { index, group ->
                Tab(group.icon, group.name, results == null && current == index, Modifier.weight(1f)) { typed = ""; scope.launch { grid.scrollToItem(starts[index]) } }
            }
            if (erase != null) Tab(R.drawable.smiles_tab_clear, "Delete", false, Modifier.weight(1f), erase)
        }
        Row(Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 2.dp).background(colors.surfaceContainerHighest, CircleShape).padding(horizontal = 12.dp),
            verticalAlignment = Alignment.CenterVertically) {
            Icon(painterResource(R.drawable.msg_search), null, Modifier.size(20.dp), tint = colors.onSurfaceVariant)
            BasicTextField(typed, { typed = it.take(60) }, Modifier.weight(1f).padding(horizontal = 8.dp, vertical = 9.dp)
                .onFocusChanged { onSearch(it.isFocused) }.semantics { contentDescription = "Search emoji" },
                textStyle = LocalTextStyle.current.copy(color = colors.onSurface, fontSize = 15.sp), singleLine = true, cursorBrush = SolidColor(colors.primary)) { field ->
                Box { if (typed.isEmpty()) Text("Search emoji", color = colors.onSurfaceVariant, fontSize = 15.sp); field() }
            }
            if (typed.isNotEmpty()) Icon(painterResource(R.drawable.msg_cancel), "Clear", Modifier.size(32.dp).clip(CircleShape).clickable { typed = "" }.padding(6.dp),
                tint = colors.onSurfaceVariant)
        }
        LazyVerticalGrid(GridCells.Adaptive(42.dp), Modifier.weight(1f).fillMaxWidth(), grid, contentPadding = PaddingValues(horizontal = 8.dp, vertical = 4.dp)) {
            if (results != null) {
                if (results.isEmpty()) item(span = { GridItemSpan(maxLineSpan) }) { NothingFound(Modifier.padding(horizontal = 8.dp)) }
                items(results, key = { "found " + it.text }) { Cell(it, ::use) }
            } else {
                if (recent.isNotEmpty()) {
                    item("recent", span = { GridItemSpan(maxLineSpan) }) { Title("Recently used") }
                    items(recent, key = { "recent $it" }) { text -> Cell(text, text, null) { use(text) } }
                }
                for (group in groups) {
                    item(group.name, span = { GridItemSpan(maxLineSpan) }) { Title(group.name) }
                    items(group.emoji, key = { it.text }) { Cell(it, ::use) }
                }
            }
        }
    }
}

@Composable
private fun Title(name: String) = Text(name.asLabel(), Modifier.padding(start = 8.dp, top = 8.dp, bottom = 4.dp), color = MaterialTheme.colorScheme.onSurfaceVariant,
    fontSize = 13.sp, fontWeight = FontWeight.Medium)

@Composable
private fun Tab(icon: Int, name: String, current: Boolean, modifier: Modifier, act: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    Box(modifier.height(42.dp).clip(RoundedCornerShape(12.dp)).clickable(role = Role.Button, onClick = act)
        .semantics { contentDescription = name; selected = current }, Alignment.Center) {
        Icon(painterResource(icon), null, Modifier.size(24.dp), tint = if (current) colors.primary else colors.onSurfaceVariant)
    }
}

@Composable
private fun Cell(emoji: Emoji, use: (String) -> Unit) {
    var choosing by remember { mutableStateOf(false) }
    val text = emoji.with(EmojiList.tone)
    Box {
        Cell(text, emoji.name, if (emoji.toned) ({ choosing = true }) else null) { use(text) }
        if (choosing) {
            val context = LocalContext.current
            DropdownMenu(true, { choosing = false }) {
                Row(Modifier.padding(horizontal = 8.dp)) {
                    for (tone in EmojiList.tones) Box(Modifier.width(44.dp)) {
                        Cell(emoji.with(tone), emoji.name, null) { choosing = false; EmojiList.choose(context, tone); use(emoji.with(tone)) }
                    }
                }
            }
        }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun Cell(text: String, name: String, hold: (() -> Unit)?, use: () -> Unit) {
    Box(Modifier.fillMaxWidth().height(44.dp).clip(RoundedCornerShape(10.dp))
        .combinedClickable(role = Role.Button, onLongClickLabel = if (hold == null) null else "Choose a skin tone", onLongClick = hold, onClick = use)
        .semantics { contentDescription = name }, Alignment.Center) { Text(text.asLabel(), fontSize = 26.sp) }
}
