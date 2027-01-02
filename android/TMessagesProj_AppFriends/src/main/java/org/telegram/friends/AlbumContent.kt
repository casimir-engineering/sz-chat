package org.telegram.friends

import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.json.JSONArray
import org.json.JSONObject

// Photos that one person sent one right after the other are shown as one piece. Each stays a message of its own.

private const val MOST = 10
private const val SOON = 60_000L

private fun albumCandidate(item: JSONObject, first: Boolean = false) = item.string("kind") == "transfer" &&
    (first || item.optJSONObject("quote") == null) && item.optJSONObject("done") == null &&
    item.optJSONObject("feedback") == null && isPhotoOrVideo(item) && !isSticker(item)

/** Whether [newer] goes on with the album that [older] is in. Where the library doesn't say, photos sent within a minute do. */
private fun together(older: JSONObject, newer: JSONObject): Boolean {
    if (older.optJSONObject("album") != null || newer.optJSONObject("album") != null)
        return older.optJSONObject("album")?.string("id").orEmpty().let { it.isNotEmpty() && it == newer.optJSONObject("album")?.string("id") }
    val from = older.optLong("sent_ms")
    val to = newer.optLong("sent_ms")
    if (from > 0 && to > 0) return to - from in 0..SOON
    return (minutes(newer) ?: return false) - (minutes(older) ?: return false) in 0..1
}

/** The rows of a chat, newest first: its messages, and an album in place of photos that belong together. An album is named after its first photo. */
internal fun withAlbums(history: List<JSONObject>): List<JSONObject> {
    if (history.count { it.string("kind") == "transfer" } < 2) return history
    val rows = ArrayList<JSONObject>(history.size)
    var at = history.lastIndex
    while (at >= 0) {
        val first = history[at--]
        var photos = mutableListOf(first)
        while (at >= 0 && photos.size < MOST) {
            val next = history[at]
            if (!albumCandidate(next) || writer(next) != writer(first) || !together(photos.last(), next) ||
                next.string("caption").isNotBlank() && photos.any { it.string("caption").isNotBlank() }) break
            // Check picture availability only after the lightweight album checks pass.
            if (photos.size == 1 && (!albumCandidate(first, first = true) ||
                    !hasAlbumPicture(first))) break
            if (!hasAlbumPicture(next)) break
            photos += next
            at--
        }
        if (photos.all { it.optJSONObject("album") != null }) photos = photos.sortedBy { it.optJSONObject("album")!!.optInt("index") }.toMutableList()
        rows += if (photos.size == 1) first else JSONObject().put("kind", "album").put("item_id", first.string("item_id"))
            .put("direction", first.string("direction")).put("sender", first.string("sender")).put("sender_id", first.string("sender_id"))
            .putOpt("sender_avatar", first.optJSONObject("sender_avatar")).put("time_label", photos.last().string("time_label"))
            .put("sent_ms", photos.last().optLong("sent_ms")).put("items", JSONArray(photos))
    }
    return rows.asReversed()
}

/** The messages in a row: the photos of an album, otherwise the message itself. */
internal fun messagesIn(row: JSONObject): List<JSONObject> = if (row.string("kind") == "album") row.entries("items") else listOf(row)

/** Which row shows a message, or -1. */
internal fun rowOf(rows: List<JSONObject>, item: String) =
    rows.indexOfFirst { row -> row.string("item_id") == item || row.string("kind") == "album" && row.entries("items").any { it.string("item_id") == item } }

/** Where each picture goes, in parts of the width. Rows of up to three, cut so that the whole is about as high as it is wide. */
internal fun mosaic(ratios: List<Float>, gap: Float): List<Rect> {
    val shapes = ratios.map { it.coerceIn(.6f, 1.9f) }
    if (shapes.size in 3..4 && shapes[0] < .85f) {
        // A tall one, with the others beside it.
        val wide = .62f
        val high = (wide / shapes[0]).coerceAtMost(1.05f)
        val each = (high - gap * (shapes.size - 2)) / (shapes.size - 1)
        return listOf(Rect(0f, 0f, wide, high)) + List(shapes.size - 1) { Rect(wide + gap, it * (each + gap), 1f, it * (each + gap) + each) }
    }
    // Choices that reach the same photo reuse the same three possible row heights.
    val heights = Array(shapes.size) { from ->
        FloatArray(minOf(3, shapes.size - from)) { index ->
            val count = index + 1
            ((1f - gap * (count - 1)) / shapes.subList(from, from + count).sum()).coerceIn(.24f, .95f)
        }
    }
    val cuts = IntArray(shapes.size)
    val best = IntArray(shapes.size)
    var bestCount = 0
    var least = Float.MAX_VALUE
    fun search(from: Int, depth: Int, high: Float, single: Boolean) {
        if (from == shapes.size) {
            val far = kotlin.math.abs(high - 1f) + if (single) .1f else 0f
            if (far < least) {
                least = far
                cuts.copyInto(best, endIndex = depth)
                bestCount = depth
            }
            return
        }
        for (index in heights[from].indices) {
            val count = index + 1
            cuts[depth] = count
            search(from + count, depth + 1, high + heights[from][index] + if (from > 0) gap else 0f, single || count == 1)
        }
    }
    search(0, 0, 0f, false)
    val places = mutableListOf<Rect>()
    var top = 0f
    for (index in 0 until bestCount) {
        val count = best[index]
        val high = heights[places.size][count - 1]
        val row = shapes.subList(places.size, places.size + count)
        val sum = row.sum()
        val room = 1f - gap * (count - 1)
        var left = 0f
        for (shape in row) { val wide = room * shape / sum; places += Rect(left, top, left + wide, top + high); left += wide + gap }
        top += high + gap
    }
    return places
}

/** Lets [bubble] draw a message, or several in one frame. It draws only the picture where it is told that it is in an album. */
@Composable
internal fun AlbumOr(row: JSONObject, place: Place, modifier: Modifier, onSender: ((JSONObject) -> Unit)?, onQuote: (String) -> Unit,
                     findQuote: (suspend (JSONObject) -> String?)? = null, under: (@Composable () -> Unit)? = null,
                     quoteUnavailable: (() -> Unit)? = null, useQuote: () -> Boolean = { true }, bubble: @Composable (JSONObject, Boolean) -> Unit) {
    if (row.string("kind") != "album") return bubble(row, false)
    val photos = remember(row) { row.entries("items") }
    val outgoing = row.string("direction") == "out"
    val colors = MaterialTheme.colorScheme
    val named = !outgoing && row.string("sender").isNotBlank()
    val person = onSender?.takeIf { row.string("sender_id").isNotBlank() }?.let { { it(row) } }
    val spots = remember(row) {
        mosaic(photos.map { photo ->
            messagePicture(photo, thumbnailSizeFirst = true)?.let { it.width.coerceAtLeast(1).toFloat() / it.height.coerceAtLeast(1) } ?: 1f
        }, .008f)
    }
    WithUnder(modifier, under) {
    Box(Modifier.fillMaxWidth().padding(top = if (place.first) 5.dp else 0.dp), if (outgoing) Alignment.CenterEnd else Alignment.CenterStart) {
        if (named && place.last) SenderPicture(row, Modifier.align(Alignment.BottomStart).padding(start = 4.dp), person)
        Bubble(bubbleShape(outgoing, place), modifier = Modifier.padding(start = if (named) SENDER + 4.dp else 0.dp),
            color = if (outgoing) colors.primaryContainer else colors.surfaceVariant, ink = if (outgoing) colors.onPrimaryContainer else colors.onSurface) {
            Column(Modifier.width(290.dp + TAIL).padding(start = if (outgoing) 4.dp else 4.dp + TAIL, top = 4.dp, end = if (outgoing) 4.dp + TAIL else 4.dp, bottom = 5.dp)) {
                if (named && place.first) Text(row.string("sender"), Modifier.padding(start = 8.dp, top = 2.dp, bottom = 3.dp)
                    .then(if (person == null) Modifier else Modifier.clickable(onClickLabel = "Show profile", onClick = person)),
                    fontWeight = Texts.strong, color = personColor(row), fontSize = 14.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                val menu = remember { mutableStateOf<String?>(null) }
                val held = remember { mutableStateOf<MessagePlace?>(null) }
                photos.firstOrNull { it.optJSONObject("quote") != null }?.let { answer ->
                    val quote = answer.getJSONObject("quote")
                    val options = { if (useQuote()) menu.value = answer.string("item_id") }
                    val open = if (useQuote()) quoteTap(answer, { if (useQuote()) onQuote(it) }, findQuote) {
                        if (useQuote()) (quoteUnavailable ?: options).invoke()
                    } else null
                    Box(Modifier.padding(start = 4.dp, end = 4.dp, bottom = 4.dp)) {
                        QuotedText(quote.string("text"), sender = quote.string("sender"), outgoing = outgoing,
                            open = open?.let { jump -> { if (useQuote()) jump() } }, menu = options)
                    }
                }
                Layout({ CompositionLocalProvider(LocalAlbumMenu provides menu, LocalAlbumPlace provides held) { for (photo in photos) key(photo.string("item_id")) { bubble(photo, true) } } }, Modifier.clip(RoundedCornerShape(12.dp))) { parts, room ->
                    val width = room.maxWidth
                    val placed = parts.mapIndexed { at, part ->
                        val spot = spots[at]
                        part.measure(Constraints.fixed((spot.width * width).toInt().coerceAtLeast(1), (spot.height * width).toInt().coerceAtLeast(1)))
                    }
                    layout(width, ((spots.maxOfOrNull { it.bottom } ?: 0f) * width).toInt()) {
                        placed.forEachIndexed { at, part -> part.place((spots[at].left * width).toInt(), (spots[at].top * width).toInt()) }
                    }
                }
                val last = photos.last()
                photos.firstOrNull { it.string("caption").isNotBlank() }?.let { said ->
                    Box(Modifier.padding(start = 8.dp, top = 5.dp, end = 8.dp)) {
                        val inYours = translated(said)
                        MessageWords(inYours.ifEmpty { said.string("caption") }, said.string("item_id"), LocalAppearance.current.textSize, outgoing,
                            places = remember(said) { placesOf(if (inYours.isEmpty()) said else said.optJSONObject("translation")) },
                            hold = { held.value = it; menu.value = said.string("item_id") }) { menu.value = said.string("item_id") }
                    }
                }
                MessageEnd(last, outgoing, Modifier.align(Alignment.End).padding(end = 8.dp, top = 2.dp))
            }
        }
    }
    }
}

/** How large a photo is that isn't here yet. A tap on the photo gets it. */
@Composable
internal fun SizeToGet(item: JSONObject, modifier: Modifier) = Surface(modifier, RoundedCornerShape(20.dp), Color.Black.copy(alpha = .5f), Color.White) {
    Row(Modifier.padding(horizontal = 9.dp, vertical = 8.dp), Arrangement.spacedBy(5.dp), Alignment.CenterVertically) {
        Icon(painterResource(R.drawable.msg_download), "Not here yet", Modifier.size(24.dp))
        item.optJSONObject("file")?.string("size_label")?.takeIf { it.isNotBlank() }?.let { Text(it, Modifier.padding(end = 3.dp), fontSize = 13.sp) }
    }
}

/** The place of one that came without a small picture. */
@Composable
internal fun PlaceToGet(item: JSONObject, doubleTap: (() -> Unit)?, menu: () -> Unit, get: () -> Unit) = Box(Modifier.padding(vertical = 3.dp).size(200.dp, 130.dp).clip(RoundedCornerShape(10.dp))
    .background(LocalContentColor.current.copy(alpha = .08f)).combinedClickable(onClickLabel = item.optJSONObject("get")?.string("label"), onLongClick = menu, onDoubleClick = doubleTap, onClick = get), Alignment.Center) {
    SizeToGet(item, Modifier)
}

/** One picture of an album, with what can be done with it. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
internal fun AlbumPhoto(item: JSONObject, selected: Boolean?, select: (() -> Unit)?, open: (() -> Unit)?, retryLabel: String?,
    doubleTap: (() -> Unit)?, choices: ReactionChoices, react: ReactTo?, menu: () -> Unit) {
    val state = item.string("state")
    val video = isVideo(item)
    val failed = notSent(item)
    val waiting = item.optJSONObject("get") != null || item.entries("actions").any { it.string("action") in downloads }
    val size = if (waiting) item.optJSONObject("file")?.string("size_label").orEmpty() else ""
    val description = mediaName(item).ifBlank { if (video) "Video" else "Photo" }
    val actions = if (selected != null) Modifier else Modifier.combinedClickable(
        onClickLabel = when {
            open == null -> null
            retryLabel != null -> retryLabel
            waiting -> if (video) "Get this video" else "Get this photo"
            else -> "Open"
        },
        onLongClickLabel = "Message options", onLongClick = menu, onDoubleClick = doubleTap, onClick = open ?: {})
    val artwork = if (selected == null) Modifier else Modifier.clearAndSetSemantics {}
    Box(Modifier.fillMaxSize().background(LocalContentColor.current.copy(alpha = .08f)).then(actions), Alignment.Center) {
        Box(Modifier.matchParentSize().then(artwork), Alignment.Center) {
            val picture = rememberMessageImage(item)
            if (picture != null) Image(picture, description, Modifier.fillMaxSize(), ContentScale.Crop)
            val progress = item.optJSONObject("progress")
            val sign = when {
                retryLabel != null -> R.drawable.msg_retry
                waiting -> R.drawable.msg_download
                // Those have a mark of their own.
                failed -> if (video) R.drawable.ic_play else null
                state == "failed" -> if (item.string("direction") != "out" && item.entries("actions").isEmpty()) R.drawable.msg_cancel else R.drawable.msg_retry
                video -> R.drawable.ic_play
                else -> null
            }
            if (progress != null || sign != null) Surface(shape = RoundedCornerShape(20.dp), color = Color.Black.copy(alpha = .5f), contentColor = Color.White) {
                if (progress != null) CircularProgressIndicator(Modifier.padding(8.dp).size(24.dp), color = Color.White, strokeWidth = 2.dp)
                else Row(Modifier.padding(8.dp), Arrangement.spacedBy(5.dp), Alignment.CenterVertically) {
                    Icon(painterResource(sign!!), when {
                        retryLabel != null -> item.string("status_label").ifBlank { "Didn’t arrive" }
                        waiting -> "Not here yet"
                        state == "failed" && !notSent(item) -> "Didn’t arrive"
                        else -> null
                    }, Modifier.size(24.dp))
                    if (size.isNotEmpty()) Text(size, Modifier.padding(end = 3.dp), fontSize = 13.sp)
                }
            }
            ReactionChips(item, choices, react.takeIf { selected == null }, Modifier.align(Alignment.BottomStart).padding(4.dp), photo = true)
        }
        if (selected != null) Box(Modifier.matchParentSize().background(if (selected) MaterialTheme.colorScheme.primary.copy(alpha = .3f) else Color.Transparent)
            .semantics { contentDescription = if (failed) "$description, not sent" else description }
            .toggleable(selected, role = Role.Checkbox) { select?.invoke() }) {
            Column(Modifier.align(Alignment.TopEnd).padding(5.dp), verticalArrangement = Arrangement.spacedBy(2.dp),
                horizontalAlignment = Alignment.End) {
                if (selected) Icon(painterResource(R.drawable.msg_check_s), null,
                    Modifier.background(MaterialTheme.colorScheme.primary, CircleShape).size(22.dp), tint = MaterialTheme.colorScheme.onPrimary)
                if (failed) FailedMark(Modifier.clearAndSetSemantics {}, null, null)
            }
        }
    }
}
