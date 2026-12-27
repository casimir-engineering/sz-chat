package org.telegram.friends

import android.graphics.ImageDecoder
import android.graphics.drawable.AnimatedImageDrawable
import android.graphics.drawable.Drawable
import android.util.LruCache
import android.widget.ImageView
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.gestures.detectDragGesturesAfterLongPress
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyGridState
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.grid.itemsIndexed
import androidx.compose.foundation.lazy.grid.rememberLazyGridState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.zIndex
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.withContext

private val cell = 76.dp
private val corner = RoundedCornerShape(10.dp)
private const val NEW = "New"
// In kilobytes. An ID stands for one picture, so nothing here is ever out of date.
private val small = object : LruCache<String, ImageBitmap>(12 * 1024) {
    override fun sizeOf(key: String, value: ImageBitmap) = value.width * value.height * 4 / 1024 + 1
}

/** Below the panel: emoji or stickers. */
@Composable
internal fun PanelParts(stickers: Boolean, choose: (Boolean) -> Unit) = Row(Modifier.fillMaxWidth().height(40.dp), Arrangement.Center) {
    val colors = MaterialTheme.colorScheme
    for ((name, icon, own) in listOf(Triple("Emoji", R.drawable.smiles_tab_smiles, false), Triple("Stickers", R.drawable.smiles_tab_stickers, true)))
        Box(Modifier.width(72.dp).fillMaxHeight().clip(corner).clickable(role = Role.Tab) { choose(own) }
            .semantics { contentDescription = name; selected = own == stickers }, Alignment.Center) {
            Icon(painterResource(icon), null, Modifier.size(24.dp), tint = if (own == stickers) colors.primary else colors.onSurfaceVariant)
        }
}

/** The person's stickers: those sent last, then all, pale while not [ready] to be sent. A tap sends one, a hold shows it larger with what can be done. */
@Composable
internal fun StickerGrid(modifier: Modifier, ready: Boolean, report: (String?) -> Unit, send: (OwnSticker) -> Unit) {
    val list by FriendsHost.list.collectAsState()
    val account = list?.optJSONObject("footer")?.string("friends_id").orEmpty()
    val actions = rememberStickerActions(account, report)
    var failed by remember { mutableStateOf(false) }
    var tries by remember { mutableIntStateOf(0) }
    var fresh by remember { mutableStateOf(false) }
    LaunchedEffect(account, list?.opt("stickers_revision"), tries) {
        failed = false
        try { MyStickers.read(account); fresh = true }
        catch (_: TimeoutCancellationException) { failed = true }
        catch (cancel: CancellationException) { throw cancel }
        catch (_: Exception) { failed = true }
    }
    // They stay in their places while one after the other is tapped.
    val lately = remember(fresh) { MyStickers.recent }
    var held by remember { mutableStateOf<Pair<OwnSticker, Boolean>?>(null) }
    var ordering by remember { mutableStateOf(false) }
    val sources = rememberStickerSources({ report(it) }, actions::make)
    val more: StickerSources? = sources.takeIf { MyStickers.on && MyStickers.fromFiles }
    Box(modifier) {
        val all = MyStickers.all
        when {
            all == null -> if (failed) Column(Modifier.fillMaxSize(), Arrangement.Center, Alignment.CenterHorizontally) {
                Hint("Couldn’t load your stickers.")
                TextButton({ tries++ }) { Text("Try again") }
            }
            all.isEmpty() -> Column(Modifier.fillMaxSize(), Arrangement.spacedBy(10.dp, Alignment.CenterVertically), Alignment.CenterHorizontally) {
                if (more != null) Box(Modifier.size(cell)) { NewSticker(more) }
                Hint(if (more != null) "Make stickers from your photos and GIFs, or hold a picture in a chat and choose “Add to stickers”. You’ll have them here on all your devices."
                    else "Hold a sticker in a chat and choose “Add to stickers”. You’ll have it here on all your devices.")
            }
            ordering -> StickerOrder(all, actions) { ordering = false }
            else -> {
                val recent = remember(all, lately) { all.associateBy { it.id }.let { known -> lately.mapNotNull(known::get) } }
                val grid = rememberLazyGridState()
                val shown = shownIn(grid)
                val missing = remember(all) { all.filter { it.path.isEmpty() }.map { it.id }.toSet() }
                var late by remember { mutableStateOf(false) }
                val waits = shown.any(missing::contains)
                LaunchedEffect(waits) { late = false; if (waits) { delay(10_000); late = true } }
                Column(Modifier.fillMaxSize()) {
                if (late && waits) Text("Missing stickers appear when another of your devices is online.",
                    Modifier.padding(start = 14.dp, end = 14.dp, top = 8.dp), color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 13.sp)
                LazyVerticalGrid(GridCells.Adaptive(cell), Modifier.weight(1f).fillMaxWidth().alpha(if (ready) 1f else .5f), grid, contentPadding = PaddingValues(horizontal = 8.dp, vertical = 4.dp)) {
                    fun part(name: String, stickers: List<OwnSticker>, own: Boolean) {
                        item(name, span = { GridItemSpan(maxLineSpan) }) { Heading(name) }
                        // The first of all in the panel.
                        if (more != null && own == recent.isEmpty()) item(NEW) { NewSticker(more) }
                        itemsIndexed(stickers, key = { _, it -> "$name/${it.id}" }) { index, sticker ->
                            StickerCell(sticker, "Sticker ${index + 1} of ${stickers.size}" + notHere(sticker), { send(sticker) }, { held = sticker to own },
                                if (own && stickers.size > 1) ({ ordering = true }) else null) { actions.remove(sticker.id) }
                        }
                    }
                    if (recent.isNotEmpty()) part("Recent", recent, false)
                    part("My stickers", all, true)
                }
                }
            }
        }
        actions.Note(Modifier.align(Alignment.BottomCenter).padding(horizontal = 12.dp, vertical = 8.dp))
    }
    held?.let { (sticker, own) ->
        HeldSticker(sticker, { held = null }, if (own && MyStickers.all.orEmpty().size > 1) ({ held = null; ordering = true }) else null) {
            held = null
            actions.remove(sticker.id)
        }
    }
}

@Composable
private fun Hint(text: String) = Text(text, Modifier.widthIn(max = 420.dp).padding(horizontal = 32.dp), color = MaterialTheme.colorScheme.onSurfaceVariant,
    fontSize = 15.sp, textAlign = TextAlign.Center)

@Composable
private fun Heading(name: String) = Text(name, Modifier.padding(start = 6.dp, top = 8.dp, bottom = 4.dp), color = MaterialTheme.colorScheme.onSurfaceVariant,
    fontSize = 13.sp, fontWeight = FontWeight.Medium)

/** Those on the screen, which the library is told whenever the grid rests, and that there are none when it goes. */
@Composable
private fun shownIn(grid: LazyGridState): List<String> {
    var shown by remember { mutableStateOf(emptyList<String>()) }
    val ready by FriendsHost.ready.collectAsState()
    val owner = LocalLifecycleOwner.current
    if (ready) LaunchedEffect(grid, owner) {
        owner.repeatOnLifecycle(Lifecycle.State.RESUMED) {
            try {
                snapshotFlow {
                    // Headings have no picture.
                    if (grid.isScrollInProgress) null else grid.layoutInfo.visibleItemsInfo.mapNotNull { it.key as? String }
                        .filter { '/' in it }.map { it.substringAfterLast('/') }.distinct()
                }.filterNotNull().distinctUntilChanged().collect { shown = it; MyStickers.show(it) }
            } finally { MyStickers.show(emptyList()) }
        }
    }
    return shown
}

/** The first place in the panel: makes new stickers. */
@Composable
private fun NewSticker(sources: StickerSources) {
    val colors = MaterialTheme.colorScheme
    var open by remember { mutableStateOf(false) }
    Box(Modifier.fillMaxWidth().aspectRatio(1f).padding(6.dp).clip(corner).background(colors.onSurface.copy(alpha = .06f))
        .clickable(role = Role.Button) { open = true }.semantics { contentDescription = "New sticker" }, Alignment.Center) {
        Canvas(Modifier.size(26.dp)) {
            val line = 2.5.dp.toPx()
            for (way in listOf(Offset(size.width / 2, 0f), Offset(0f, size.height / 2)))
                drawLine(colors.onSurfaceVariant, center - way, center + way, line, androidx.compose.ui.graphics.StrokeCap.Round)
        }
        DropdownMenu(open, { open = false }) {
            DropdownMenuItem({ Text("Photos") }, { open = false; sources.photos() }, leadingIcon = { Icon(painterResource(R.drawable.msg_photos), null, Modifier.size(23.dp)) })
            DropdownMenuItem({ Text("Files") }, { open = false; sources.files() }, leadingIcon = { Icon(painterResource(R.drawable.msg_sendfile), null, Modifier.size(23.dp)) })
        }
    }
}

private fun notHere(sticker: OwnSticker) = if (sticker.path.isEmpty()) ", not here yet" else ""

/** Its first picture, or an empty place until it is here. */
@Composable
private fun StickerStill(sticker: OwnSticker, modifier: Modifier) {
    val side = with(LocalDensity.current) { 88.dp.roundToPx() }
    val still by produceState(small.get(sticker.id), sticker.id, sticker.path) {
        if (value == null && sticker.path.isNotEmpty()) value = withContext(Dispatchers.IO) {
            runCatching { plainBitmap(ImageDecoder.createSource(privateFile(sticker.path)), side).asImageBitmap() }.getOrNull()
        }?.also { small.put(sticker.id, it) }
    }
    val picture = still
    if (picture != null) Image(picture, null, modifier) else Box(modifier.background(MaterialTheme.colorScheme.onSurface.copy(alpha = .06f), corner))
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun StickerCell(sticker: OwnSticker, name: String, send: () -> Unit, hold: () -> Unit, move: (() -> Unit)?, remove: () -> Unit) {
    val here = sticker.path.isNotEmpty()
    Box(Modifier.fillMaxWidth().aspectRatio(1f).clip(corner)
        .combinedClickable(role = Role.Button, onClickLabel = if (here) "Send" else null, onLongClickLabel = "Show larger", onLongClick = hold, onClick = { if (here) send() })
        .semantics {
            contentDescription = name
            customActions = listOfNotNull(move?.let { CustomAccessibilityAction("Move") { it(); true } }, CustomAccessibilityAction("Remove") { remove(); true })
        }) { StickerStill(sticker, Modifier.fillMaxSize().padding(6.dp)) }
}

/** One sticker, moving if it can. */
@Composable
private fun HeldSticker(sticker: OwnSticker, close: () -> Unit, move: (() -> Unit)?, remove: () -> Unit) = Dialog(close) {
    Column(horizontalAlignment = Alignment.CenterHorizontally) {
        val side = with(LocalDensity.current) { 240.dp.roundToPx() }
        val picture by produceState<Drawable?>(null, sticker.id, sticker.path) {
            if (sticker.path.isNotEmpty()) value = withContext(Dispatchers.IO) {
                runCatching {
                    ImageDecoder.decodeDrawable(ImageDecoder.createSource(privateFile(sticker.path))) { decoder, info, _ ->
                        val longest = maxOf(info.size.width, info.size.height)
                        require(longest in 1..8192)
                        if (longest > side) decoder.setTargetSize((info.size.width * side / longest).coerceAtLeast(1), (info.size.height * side / longest).coerceAtLeast(1))
                    }
                }.getOrNull()
            }
        }
        val shown = picture
        Box(Modifier.size(240.dp).clickable(onClickLabel = "Close", onClick = close)) {
            if (shown == null) StickerStill(sticker, Modifier.fillMaxSize())
            else AndroidView({ ImageView(it).apply { scaleType = ImageView.ScaleType.FIT_CENTER; contentDescription = "Sticker" } }, Modifier.fillMaxSize(), update = { view ->
                if (view.drawable !== shown) { view.setImageDrawable(shown); (shown as? AnimatedImageDrawable)?.start() }
            })
        }
        Spacer(Modifier.height(16.dp))
        Column(Modifier.width(220.dp).clip(RoundedCornerShape(Sizes.menuCorner)).background(Tones.menu.now)) {
            if (move != null) DropdownMenuItem({ Text("Move") }, move)
            DropdownMenuItem({ Text("Remove", color = MaterialTheme.colorScheme.error) }, remove)
        }
    }
}

/** The sticker under the finger, and where the finger is in the grid. */
@Stable
private class StickerDrag(val grid: LazyGridState) {
    var key by mutableStateOf<String?>(null)
    var finger by mutableStateOf(Offset.Zero)
    private var grip = Offset.Zero

    private fun under(at: Offset) = grid.layoutInfo.visibleItemsInfo.firstOrNull {
        at.x >= it.offset.x && at.x < it.offset.x + it.size.width && at.y >= it.offset.y && at.y < it.offset.y + it.size.height
    }
    private fun corner(of: Any?) = grid.layoutInfo.visibleItemsInfo.firstOrNull { it.key == of }?.offset?.let { Offset(it.x.toFloat(), it.y.toFloat()) }

    fun begin(at: Offset) {
        val item = under(at) ?: return
        finger = at
        grip = at - (corner(item.key) ?: return)
        key = item.key as? String
    }
    /** The sticker whose place it takes now. */
    fun over(): String? = (under(finger)?.key as? String)?.takeIf { it != key }
    fun shift(): Offset = corner(key)?.let { finger - grip - it } ?: Offset.Zero
}

/** All stickers, to be put into another order. */
@Composable
private fun StickerOrder(all: List<OwnSticker>, actions: StickerActions, done: () -> Unit) {
    BackHandler(onBack = done)
    val known = remember(all) { all.associateBy { it.id } }
    var again by remember { mutableIntStateOf(0) }
    val grid = rememberLazyGridState()
    val drag = remember { StickerDrag(grid) }
    // The list is read again with every picture that comes. That must not take away what was moved so far.
    val base = remember { arrayOf(emptyList<String>()) }
    if (drag.key == null) base[0] = all.map { it.id }
    val order = remember(base[0], again) { base[0].toMutableStateList() }
    val now by rememberUpdatedState(order)
    shownIn(grid)
    fun step() {
        val own = drag.key ?: return
        val from = now.indexOf(own)
        val to = now.indexOf(drag.over() ?: return)
        if (from < 0 || to < 0) return
        now.add(to, now.removeAt(from))
        // The grid would otherwise go along with its first sticker.
        drag.grid.requestScrollToItem(drag.grid.firstVisibleItemIndex, drag.grid.firstVisibleItemScrollOffset)
    }
    fun drop() {
        val own = drag.key ?: return
        drag.key = null
        val to = now.indexOf(own)
        if (to >= 0 && to != all.indexOfFirst { it.id == own }) actions.place(own, to) { again++ }
    }
    val dropped by rememberUpdatedState(::drop)
    val edge = with(LocalDensity.current) { 44.dp.toPx() }
    // At the upper or lower edge the grid follows.
    if (drag.key != null) LaunchedEffect(drag) {
        while (true) {
            withFrameNanos { }
            val high = drag.grid.layoutInfo.viewportSize.height
            val by = if (drag.finger.y < edge) drag.finger.y - edge else (drag.finger.y - (high - edge)).coerceAtLeast(0f)
            if (by != 0f && drag.grid.dispatchRawDelta(by.coerceIn(-edge, edge) * .12f) != 0f) step()
        }
    }
    Column(Modifier.fillMaxSize()) {
        Row(Modifier.fillMaxWidth().padding(start = 14.dp, end = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            Text("Hold a sticker, then drag it.", Modifier.weight(1f), color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 14.sp)
            TextButton(done) { Text("Done") }
        }
        // Without space around its content, so that the finger and the stickers are measured from the same corner.
        LazyVerticalGrid(GridCells.Adaptive(cell), Modifier.weight(1f).fillMaxWidth().padding(horizontal = 8.dp).pointerInput(drag) {
            detectDragGesturesAfterLongPress(onDragStart = drag::begin, onDragEnd = { dropped() }, onDragCancel = { dropped() }) { change, by ->
                change.consume()
                drag.finger += by
                step()
            }
        }, drag.grid, userScrollEnabled = drag.key == null) { // else it takes the finger from the sticker
            items(order, key = { it }) { id -> known[id]?.let { sticker ->
                val at = order.indexOf(id)
                val moves = Modifier.semantics {
                    contentDescription = "Sticker ${at + 1} of ${order.size}" + notHere(sticker)
                    customActions = listOfNotNull(
                        CustomAccessibilityAction("Move back") { actions.place(id, at + 1) { }; true }.takeIf { at < order.lastIndex },
                        CustomAccessibilityAction("Move forward") { actions.place(id, at - 1) { }; true }.takeIf { at > 0 })
                }
                Box((if (drag.key == id) Modifier.zIndex(1f).graphicsLayer {
                    val shift = drag.shift()
                    translationX = shift.x; translationY = shift.y; scaleX = 1.12f; scaleY = 1.12f
                } else Modifier.animateItem()).then(moves).fillMaxWidth().aspectRatio(1f)) { StickerStill(sticker, Modifier.fillMaxSize().padding(6.dp)) }
            } }
        }
    }
}
