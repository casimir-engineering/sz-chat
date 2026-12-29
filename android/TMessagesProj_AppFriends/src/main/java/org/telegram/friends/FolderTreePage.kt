package org.telegram.friends

import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyItemScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Snackbar
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.AbsoluteAlignment
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.key.*
import androidx.compose.ui.input.pointer.*
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.onPlaced
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalViewConfiguration
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.util.lerp
import androidx.compose.ui.zIndex
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import kotlinx.coroutines.delay
import org.json.JSONArray
import org.json.JSONObject
import kotlin.math.roundToInt

// The page "Chat folders": one list, sorted and nested by dragging. A handle takes a folder at once, holding it elsewhere does too.
// A line shows where it goes; the rows themselves keep their places until it is let go.

private val ROW = 56.dp
private val PICTURE = 36.dp
/** The part at the end of a row that takes the folder at once. */
private val HANDLE = 48.dp
/** So far above the finger, what is held can be seen, and the place under it too. */
private val ABOVE = 62.dp
private const val GLIDE_MS = 200
private val GLIDE = tween<IntOffset>(GLIDE_MS, easing = Motion.standard)

@Composable
internal fun FolderTreePage(tree: FolderTree, plugins: PluginStore, library: ChatLibrary, directory: Map<String, JSONObject>, back: () -> Unit,
                            edit: (ChatFolder) -> Unit, create: (ChatFolder?) -> Unit) {
    val store = tree.store
    val folders = tree.folders ?: return
    val lines = tree.lines
    val focus = LocalFocusManager.current
    val haptic = LocalHapticFeedback.current
    val density = LocalDensity.current
    val slop = LocalViewConfiguration.current.touchSlop
    val backwards = LocalLayoutDirection.current == LayoutDirection.Rtl
    SideEffect {
        tree.density = density
        tree.backwards = backwards
        tree.slop = slop
        tree.feel = {
            haptic.performHapticFeedback(when (it) {
                FolderTree.Feel.LIFT -> HapticFeedbackType.LongPress
                FolderTree.Feel.TARGET -> HapticFeedbackType.SegmentTick
                FolderTree.Feel.DROP -> HapticFeedbackType.GestureEnd
            })
        }
    }
    BackHandler(tree.held != null) { tree.cancel() }
    LifecycleEventEffect(Lifecycle.Event.ON_PAUSE) { tree.cancel() }
    DisposableEffect(tree) { onDispose { tree.cancel() } }
    val held = tree.held
    if (held != null) LaunchedEffect(held) {
        focus.clearFocus()
        var last = withFrameNanos { it }
        while (true) withFrameNanos { now ->
            tree.follow(((now - last) / 1e9f).coerceAtMost(.05f))
            last = now
        }
    }
    val into = tree.target?.into
    if (into != null && held?.folders?.inside(into).orEmpty().isNotEmpty()) LaunchedEffect(into) {
        delay(500)
        tree.open(into, true)
    }
    // A folder and where its menu opens.
    var menu by remember { mutableStateOf<Pair<String, Offset>?>(null) }
    var moving by remember { mutableStateOf<ChatFolder?>(null) }
    var deleting by remember { mutableStateOf<ChatFolder?>(null) }
    val inbox = remember(directory) { JSONObject().put("rows", JSONArray(directory.values)) }
    val mute = rememberFolderMute(store, inbox) { }
    val cards = remember(tree) { TreeCards(tree) }
    val gliding = remember(lines) { mutableStateOf(true) }
    LaunchedEffect(gliding) {
        delay(GLIDE_MS + 100L)
        gliding.value = false
    }
    Column(Modifier.fillMaxSize().background(Tones.page.now)) {
        CompositionLocalProvider(LocalHeaderLine provides false, LocalScan provides null) { Header("Chat folders", back = back) }
        BoxWithConstraints(Modifier.weight(1f).fillMaxWidth().zIndex(1f).onPreviewKeyEvent {
            (tree.held != null && it.key == Key.Escape).also { esc -> if (esc) tree.cancel() }
        }) {
            val wide = constraints.maxWidth
            val card = Tones.card.now
            LazyColumn(Modifier.fillMaxSize().onPlaced { cards.list = it }.drawBehind { with(cards) { draw(card) } }
                .dragFolders(tree, backwards) { id, at -> menu = id to at }, tree.list,
                PaddingValues(start = Sizes.cardSide, end = Sizes.cardSide, bottom = 96.dp)) {
                item(key = "new") {
                    Row(cards.at("new").fillMaxWidth().padding(bottom = 12.dp).clip(RoundedCornerShape(Sizes.cardCorner)).background(card).findable("New folder")
                        .clickable(role = Role.Button) { create(null) }.heightIn(min = Sizes.row).padding(horizontal = Sizes.rowSide), verticalAlignment = Alignment.CenterVertically) {
                        Icon(painterResource(R.drawable.folder_new), null, Modifier.size(24.dp), tint = Tones.accent.now)
                        Text("New folder", Modifier.padding(start = Sizes.tileText), color = Tones.accent.now, style = Texts.row)
                    }
                }
                if (folders.items.isEmpty()) item(key = "about") {
                    Text("Folders keep chats together that belong together.", cards.at("about").padding(horizontal = Sizes.rowSide).padding(bottom = 12.dp),
                        style = Texts.note, color = Tones.textNote.now)
                }
                if (folders.items.size >= SEARCH_FROM || tree.query.isNotEmpty()) item(key = "search") {
                    ListSearch(tree.query, folders.items.size, cards.at("search").padding(bottom = 12.dp).background(card, CircleShape), "Search folders") { tree.query = it }
                }
                if (tree.searching) {
                    val found = folders.items.filter { found(tree.query, it.name) }
                    if (found.isEmpty()) item(key = "nothing") { NothingFound(Modifier.padding(horizontal = Sizes.rowSide)) }
                    items(found, key = { FolderTree.FOUND + it.id }) { folder ->
                        FolderRow(folder, folders, plugins, cardShape(folder == found.first(), folder == found.last()), folders.path(folder),
                            Modifier.semantics { onLongClick("More options") { menu = folder.id to Offset(0f, tree.middle(FolderTree.FOUND + folder.id)); true } }) { edit(folder) }
                    }
                } else {
                    items(lines, key = { it.key }, contentType = { if (it.folder != null) 0 else if (it.heading != null) 1 else 2 }) { line ->
                        // One that goes away is gone at once: it would stay behind outside its card.
                        val glide = (if (tree.still == line.key) Modifier else Modifier.animateItem(tween(180), GLIDE, null))
                            .then(cards.at(line.key)).then(if (line.heading == null) cards.within(line, gliding) else Modifier)
                        if (line.folder != null) TreeRow(tree, line, folders, plugins, glide, { edit(line.folder) }) { menu = line.key to Offset(0f, tree.middle(line.key)) }
                        else if (line.heading != null) Text(line.heading, glide.fillMaxWidth().padding(horizontal = 16.dp).padding(top = 14.dp, bottom = 8.dp).semantics { heading() },
                            style = Texts.heading, color = Tones.heading.now, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        else Text("No folders", glide.fillMaxWidth().background(card, cardShape(true, true)).padding(horizontal = Sizes.rowSide, vertical = 13.dp),
                            style = Texts.note, color = Tones.textGray.now)
                    }
                    // What closes for a held folder leaves its room, so that the page doesn't move.
                    item(key = "room") { Spacer(Modifier.animateItem(null, GLIDE, null).then(cards.at("room")).height(with(LocalDensity.current) { (held?.room ?: 0f).toDp() })) }
                }
            }
            DropLine(tree)
            HeldChip(tree, wide, Modifier.align(AbsoluteAlignment.TopLeft))
            menu?.let { (id, at) ->
                val folder = folders.named(id)
                if (folder != null) Box(Modifier.align(AbsoluteAlignment.TopLeft).absoluteOffset { IntOffset(at.x.roundToInt(), at.y.roundToInt()) }) {
                    DropdownMenu(true, { menu = null }) {
                        MenuAction(R.drawable.msg_edit, "Edit folder") { menu = null; edit(folder) }
                        if (nestedFolders()) {
                            MenuAction(R.drawable.folder_new, "New folder inside") { menu = null; create(folder) }
                            MenuAction(R.drawable.msg_folders, "Move to folder") { menu = null; moving = folder }
                        }
                        if (folderMutes()) mute.Item(folder) { menu = null }
                        DropdownMenuItem({ Text("Delete", color = Tones.danger.now) }, { menu = null; deleting = folder },
                            leadingIcon = { Icon(painterResource(R.drawable.msg_delete), null, Modifier.size(24.dp), tint = Tones.danger.now) })
                    }
                }
            }
            Column(Modifier.align(Alignment.BottomCenter).padding(12.dp), Arrangement.spacedBy(8.dp)) {
                tree.notice?.let { said ->
                    LaunchedEffect(said) {
                        delay(5000)
                        if (tree.notice == said) tree.notice = null
                    }
                    Snackbar { Text(said, Modifier.semantics { liveRegion = LiveRegionMode.Polite }) }
                }
                FolderChangeBar(store, Modifier)
            }
        }
    }
    moving?.let { folder ->
        FolderMover(store, listOf(folder), emptySet(), folders.named(folder.parent), plugins, { moving = null }) { change ->
            moving = null
            tree.notice = null
            store.changed = change
        }
    }
    deleting?.let { DeleteFolders(store, library, listOf(it), { deleting = null }) { tree.notice = null } }
}

private fun cardShape(first: Boolean, last: Boolean): RoundedCornerShape {
    val top = if (first) Sizes.cardCorner else 0.dp
    val bottom = if (last) Sizes.cardCorner else 0.dp
    return RoundedCornerShape(top, top, bottom, bottom)
}

/**
 * The white cards behind the rows, one for each tab. A card goes from its heading to the next one, wherever those are at this moment, and a
 * row shows only inside its card. So while the list opens, closes or changes, cards, headings and rows move as one.
 */
private class TreeCards(private val tree: FolderTree) {
    var list: LayoutCoordinates? = null
    private val placed = HashMap<Any, LayoutCoordinates>()
    /** One has moved, so what depends on it is drawn again. */
    private var moves by mutableIntStateOf(0)

    @Composable
    fun at(key: Any): Modifier {
        DisposableEffect(key) { onDispose { placed.remove(key); moves++ } }
        return Modifier.onGloballyPositioned { placed[key] = it; moves++ }
    }

    private fun top(key: Any): Float? {
        val on = list?.takeIf { it.isAttached } ?: return null
        return placed[key]?.takeIf { it.isAttached }?.let { on.localPositionOf(it, Offset.Zero).y }
    }

    /** From where to where the card of [tab] goes in the list. What isn't on screen is null. */
    private fun edges(tab: String): Pair<Float?, Float?> {
        val lines = tree.lines
        val first = lines.indexOfFirst { it.tab == tab }
        if (first < 0) return null to null
        val head = lines[first].heading?.let { lines[first].key }
            ?: listOf("search", "about", "new").firstOrNull { placed[it]?.isAttached == true }
        val next = lines.drop(first).firstOrNull { it.tab != tab }?.key ?: "room"
        return head?.let { key -> top(key)?.let { it + (placed[key]?.size?.height ?: 0) } } to top(next)
    }

    fun DrawScope.draw(color: Color) {
        moves
        if (tree.searching) return
        val corner = Sizes.cardCorner.toPx()
        val side = Sizes.cardSide.toPx()
        val lines = tree.lines
        val shown = tree.list.layoutInfo.visibleItemsInfo.mapTo(hashSetOf()) { it.key }
        clipRect {
            lines.filter { it.key in shown }.map { it.tab }.distinct().forEach { tab ->
                val (from, to) = edges(tab)
                val top = from ?: -corner
                val bottom = to ?: (size.height + corner)
                if (bottom > top) drawRoundRect(color, Offset(side, top), Size(size.width - 2 * side, bottom - top), CornerRadius(corner))
            }
        }
    }

    /** Keeps a row inside its card. At rest it is there anyway. */
    fun within(line: TreeLine, gliding: State<Boolean>) = Modifier.drawWithContent {
        if (!gliding.value) return@drawWithContent drawContent()
        moves
        val own = top(line.key)
        val (from, to) = edges(line.tab)
        if (own == null) return@drawWithContent drawContent()
        val corner = Sizes.cardCorner.toPx()
        val top = from?.minus(own) ?: -corner
        val bottom = to?.minus(own) ?: (size.height + corner)
        if (top <= 0f && bottom >= size.height + corner) drawContent()
        else if (bottom > top) clipPath(Path().apply { addRoundRect(RoundRect(0f, top, size.width, bottom, CornerRadius(corner))) }) {
            this@drawWithContent.drawContent()
        }
    }
}

/** What a folder says below its name. */
private fun folderCount(folder: ChatFolder, plugins: PluginStore): String {
    val count = folder.all.count(plugins::shows)
    return (if (count == 0) "No chats" else if (count == 1) "1 chat" else "$count chats") + if (folder.quiet) " · Muted" else ""
}

/** The picture, the name and the count, as the tree and the search have them. */
@Composable
private fun RowScope.FolderFace(folder: ChatFolder, detail: String) {
    FolderPicture(folder.picture, PICTURE)
    Column(Modifier.weight(1f).padding(horizontal = 12.dp, vertical = 8.dp)) {
        Text(folder.name, style = Texts.row, color = Tones.text.now, maxLines = 1, overflow = TextOverflow.Ellipsis)
        Text(detail.asLabel(), style = Texts.rowDetail, color = Tones.textGray.now, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

@Composable
private fun FolderRow(folder: ChatFolder, folders: Folders, plugins: PluginStore, shape: RoundedCornerShape, path: String, modifier: Modifier, open: () -> Unit) =
    Row(modifier.fillMaxWidth().clip(shape).background(Tones.card.now).clickable(onClickLabel = "Edit folder", role = Role.Button, onClick = open)
        .heightIn(min = ROW).padding(start = Sizes.rowSide), verticalAlignment = Alignment.CenterVertically) {
        FolderFace(folder, listOf(path, folderCount(folder, plugins)).filter(String::isNotEmpty).joinToString(" · "))
    }

@Composable
private fun LazyItemScope.TreeRow(tree: FolderTree, line: TreeLine, folders: Folders, plugins: PluginStore, glide: Modifier, edit: () -> Unit, more: () -> Unit) {
    val folder = line.folder ?: return
    val shape = cardShape(line.first, line.last)
    val accent = Tones.accent.now
    val divider = Tones.divider.now
    val backwards = tree.backwards
    val step = tree.step
    val turned by animateFloatAsState(if (line.open) 90f else 0f, tween(GLIDE_MS), label = "Arrow")
    // It was just let go: the row lights up for a moment.
    val landed = remember { androidx.compose.animation.core.Animatable(0f) }
    LaunchedEffect(tree.still == folder.id) {
        if (tree.still == folder.id) landed.snapTo(1f)
        landed.animateTo(0f, tween(700))
    }
    fun go(way: FolderTree.Way) = tree.steps(line).find { it.way == way }?.let { tree.go(it); true } ?: true
    Box(glide.fillMaxWidth().clip(shape).background(Tones.card.now).drawWithContent {
        val target = tree.target?.takeUnless { tree.own(it.spot) }
        val into = target?.into == folder.id
        if (into) drawRect(accent.copy(alpha = .16f))
        else if (target != null && target.spot.parent == folder.id) drawRect(accent.copy(alpha = .08f))
        else if (landed.value > 0f) drawRect(accent.copy(alpha = .12f * landed.value))
        if (!line.last) {
            val from = (PICTURE_AT + step * line.level + PICTURE + 12.dp).toPx()
            val y = size.height - .25.dp.toPx()
            drawLine(divider, Offset(if (backwards) 0f else from, y), Offset(if (backwards) size.width - from else size.width, y), .5.dp.toPx())
        }
        drawContent()
        if (into) drawRoundRect(accent, Offset(1.dp.toPx(), 1.dp.toPx()), Size(size.width - 2.dp.toPx(), size.height - 2.dp.toPx()),
            CornerRadius(12.dp.toPx()), Stroke(2.dp.toPx()))
    }) {
        Row(Modifier.fillMaxWidth().onKeyEvent { key ->
            if (key.type != KeyEventType.KeyDown) return@onKeyEvent false
            when (key.key) {
                Key.DirectionUp -> key.isAltPressed && go(FolderTree.Way.UP)
                Key.DirectionDown -> key.isAltPressed && go(FolderTree.Way.DOWN)
                Key.DirectionLeft, Key.DirectionRight -> {
                    val open = (key.key == Key.DirectionRight) != backwards
                    if (key.isAltPressed) go(if (open) FolderTree.Way.IN else FolderTree.Way.OUT)
                    else if (line.filled && line.open != open) { tree.open(folder.id, open); true } else false
                }
                else -> false
            }
        }.clickable(tree.held?.folder?.id != folder.id, "Edit folder", Role.Button, onClick = edit).semantics {
            stateDescription = listOfNotNull("level ${line.level + 1}".takeIf { nestedFolders() }, (if (line.open) "open" else "closed").takeIf { line.filled }).joinToString(", ")
            onLongClick("More options") { more(); true }
            customActions = tree.steps(line).map { step -> CustomAccessibilityAction(step.says) { tree.go(step); true } } +
                listOfNotNull(CustomAccessibilityAction(if (line.open) "Close" else "Open") { tree.open(folder.id, !line.open); true }.takeIf { line.filled })
        }.heightIn(min = ROW).graphicsLayer { alpha = if (tree.held?.folder?.id == folder.id) .35f else 1f }
            .padding(start = step * line.level), verticalAlignment = Alignment.CenterVertically) {
            val arrow = if (!line.filled) Modifier else Modifier.clearAndSetSemantics { }.focusProperties { canFocus = false }
                .clip(CircleShape).clickable { tree.open(folder.id, !line.open) }
            Box(Modifier.size(PICTURE_AT, ROW).then(arrow).padding(start = 12.dp), Alignment.Center) {
                if (line.filled) Icon(painterResource(R.drawable.folder_arrow), null, Modifier.rotate(if (backwards) -turned else turned), tint = Tones.textGray.now)
            }
            FolderFace(folder, folderCount(folder, plugins))
            Box(Modifier.size(HANDLE, ROW), Alignment.Center) {
                Icon(painterResource(R.drawable.folder_handle), null, tint = Tones.textGray.now)
            }
        }
    }
}

/** Where the held folder goes between two others. The ring stands where its picture will be. */
@Composable
private fun DropLine(tree: FolderTree) {
    val color = Tones.accent.now
    val paper = Tones.card.now
    Canvas(Modifier.fillMaxSize()) {
        val target = tree.target?.takeIf { it.into == null && !tree.own(it.spot) } ?: return@Canvas
        fun x(from: Float) = if (tree.backwards) size.width - from else from
        val ring = (Sizes.cardSide + PICTURE_AT + tree.step * target.level + 6.dp).toPx()
        val round = 5.dp.toPx()
        clipRect(top = -round * 2, bottom = size.height) {
            drawLine(color, Offset(x(ring + round), target.line), Offset(x(size.width - (Sizes.cardSide + 4.dp).toPx()), target.line), 2.dp.toPx())
            drawCircle(paper, round, Offset(x(ring), target.line))
            drawCircle(color, round, Offset(x(ring), target.line), style = Stroke(2.dp.toPx()))
        }
    }
}

/** The held folder above the finger, and on its way into its row. */
@Composable
private fun HeldChip(tree: FolderTree, wide: Int, modifier: Modifier) {
    val held = tree.held
    val landing = tree.landing
    val folder = held?.folder ?: landing?.folder ?: return
    val count = held?.count ?: landing?.count ?: 1
    val shown = remember(held) { androidx.compose.animation.core.Animatable(if (held == null) 1f else 0f) }
    LaunchedEffect(shown) { shown.animateTo(1f, tween(120)) }
    val dark = LocalAppearance.current.dark
    Row(modifier.graphicsLayer {
        val side = 8.dp.toPx()
        val x = (tree.finger.x - size.width / 2).coerceIn(side, maxOf(side, wide - size.width - side))
        val y = tree.finger.y - ABOVE.toPx()
        if (tree.held != null) {
            translationX = x
            translationY = y
            alpha = shown.value
            lerp(.9f, 1f, shown.value).let { scaleX = it; scaleY = it }
        } else tree.landing?.let { landing ->
            // Its picture goes to the one in the row, wherever that is now.
            val line = tree.lines.find { it.key == landing.folder.id }
            val row = tree.list.layoutInfo.visibleItemsInfo.find { it.key == landing.folder.id }
            val way = landing.way.value
            alpha = lerp(1f, .2f, way)
            if (line != null && row != null) {
                val at = (Sizes.cardSide + PICTURE_AT + tree.step * line.level - 6.dp).toPx()
                translationX = lerp(x, if (tree.backwards) wide - at - size.width else at, way)
                translationY = lerp(y, row.offset - tree.list.layoutInfo.viewportStartOffset + (row.size - size.height) / 2, way)
            } else {
                translationX = x
                translationY = y
            }
        }
    }.shadow(8.dp, CircleShape).background(if (dark) Tones.menu.now else Tones.card.now, CircleShape).padding(6.dp).clearAndSetSemantics { }, verticalAlignment = Alignment.CenterVertically) {
        FolderPicture(folder.picture, PICTURE)
        Text(folder.name, Modifier.padding(start = 10.dp, end = if (count > 1) 8.dp else 12.dp).widthIn(max = 180.dp), style = Texts.row, color = Tones.text.now,
            maxLines = 1, overflow = TextOverflow.Ellipsis)
        if (count > 1) Text("$count", Modifier.padding(end = 8.dp).background(Tones.accent.now, CircleShape).defaultMinSize(minWidth = 22.dp).padding(horizontal = 6.dp, vertical = 2.dp),
            color = Color.White, style = Texts.chatBadge, textAlign = TextAlign.Center)
    }
}

/**
 * On the list itself: takes a folder by its handle at once, elsewhere after holding it. Until then a scroll stays a scroll. [menu]: it was
 * held and let go in its place, or clicked with the other mouse button.
 */
private fun Modifier.dragFolders(tree: FolderTree, backwards: Boolean, menu: (String, Offset) -> Unit): Modifier = pointerInput(tree, backwards) {
    val handle = HANDLE.toPx() + Sizes.cardSide.toPx()
    awaitEachGesture {
        val down = awaitFirstDown(requireUnconsumed = false, PointerEventPass.Initial)
        val id = tree.at(down.position.y) ?: return@awaitEachGesture
        if (currentEvent.buttons.isSecondaryPressed) {
            down.consume()
            menu(id, down.position)
            return@awaitEachGesture
        }
        val grip = !tree.searching && (if (backwards) size.width - down.position.x else down.position.x) > size.width - handle
        var at = down.position
        if (grip) down.consume()
        else {
            val left = withTimeoutOrNull(viewConfiguration.longPressTimeoutMillis) {
                while (true) {
                    val event = awaitPointerEvent(PointerEventPass.Initial)
                    val change = event.changes.firstOrNull { it.id == down.id }
                    if (change == null || !change.pressed || event.changes.size > 1 ||
                        (change.position - down.position).getDistance() > viewConfiguration.touchSlop) break
                    at = change.position
                }
                true
            }
            if (left != null) return@awaitEachGesture
        }
        val lifted = !tree.searching && tree.lift(id, at)
        if (!lifted) {
            tree.feel(FolderTree.Feel.LIFT)
            menu(id, at)
        }
        try {
            while (true) {
                val event = awaitPointerEvent(PointerEventPass.Initial)
                val change = event.changes.firstOrNull { it.id == down.id }
                // The system takes the finger away by ending its touch already used.
                val taken = change == null || !change.pressed && change.isConsumed
                val fingers = event.changes.count { it.pressed }
                event.changes.forEach { it.consume() }
                if (lifted && tree.held != null) when {
                    taken || fingers > 1 -> tree.cancel()
                    !change.pressed -> {
                        tree.move(change.position)
                        val stayed = !tree.moved
                        tree.drop()
                        if (stayed && !grip) menu(id, change.position)
                    }
                    else -> tree.move(change.position)
                }
                if (fingers == 0) break
            }
        } finally { tree.cancel() }
    }
}
