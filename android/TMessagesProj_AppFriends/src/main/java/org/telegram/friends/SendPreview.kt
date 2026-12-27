package org.telegram.friends

import android.graphics.ImageDecoder
import android.view.WindowManager
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.window.DialogWindowProvider
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File

internal fun isVideo(file: File) = file.extension.lowercase() in videoForms
internal fun isSeen(file: File) = isPicture(file) || isVideo(file)

/** A photo to be sent, or the first picture of a video, at most [side] wide and high. [known] until it is read. */
@Composable
internal fun rememberStill(file: File, side: Int, known: ImageBitmap? = null): ImageBitmap? {
    val picture = remember(file, side) { mutableStateOf(known) }
    LaunchedEffect(file, side) {
        picture.value = withContext(Dispatchers.IO) {
            runCatching { (if (isVideo(file)) frame(file, side) else plainBitmap(ImageDecoder.createSource(file), side)).asImageBitmap() }.getOrNull()
        }
    }
    return picture.value
}

/** Which photo a changed one was made from and how, so that it can be changed again. For as long as the chat is open. */
internal class Edits {
    val made = mutableStateMapOf<File, Pair<File, PhotoEdit>>()
    /** The one changed last, as it looks, so that it is there at once. */
    var newest: Pair<File, ImageBitmap>? = null
    fun still(file: File) = newest?.takeIf { it.first == file }?.second
}

/**
 * The photos and videos of the draft, large, with the words that go with them. Back keeps them in the draft.
 * [send] is null while they can't be sent. It gets whether the photos go out as they are, which is asked only where they would be made [smaller].
 */
@Composable
internal fun SendPreview(draftState: MutableState<Draft>, first: File?, edits: Edits, tooLong: Boolean, formats: Boolean, close: () -> Unit, smaller: Boolean = false, send: ((Boolean) -> Unit)?) {
    var draft by draftState
    val shown = draft.files.filter(::isSeen)
    if (shown.isEmpty()) { LaunchedEffect(Unit) { close() }; return }
    val scope = rememberCoroutineScope()
    val pager = rememberPagerState(remember { shown.indexOf(first).coerceAtLeast(0) }) { shown.size }
    val now = shown[pager.currentPage.coerceIn(shown.indices)]
    var editing by remember { mutableStateOf<Editing?>(null) }
    var busy by remember { mutableStateOf(false) }
    var failed by remember { mutableStateOf(false) }
    var original by remember { mutableStateOf(draft.original) }

    fun replace(old: File, new: File) { draft = draft.withFiles(draft.files.map { if (it == old) new else it }) }
    fun edit(file: File, drawing: Boolean) {
        if (busy) return
        busy = true
        failed = false
        val (from, before) = edits.made[file] ?: (file to PhotoEdit())
        scope.launch {
            try { editing = Editing(file, from, before, drawing, withContext(Dispatchers.IO) { Photo(plainBitmap(ImageDecoder.createSource(from), 2048)) }) }
            catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { failed = true }
            finally { busy = false }
        }
    }
    fun finish(work: Editing, edit: PhotoEdit) {
        if (edit == work.before) { editing = null; return }
        busy = true
        // The editor stays until the changed photo is ready, so that the old one doesn't show in between.
        scope.launch {
            try {
                val (file, still) = withContext(Dispatchers.IO) {
                    (if (edit.none) work.from else editedFile(work.from, edit)) to work.photo.result(edit).asImageBitmap()
                }
                if (!edit.none) edits.made[file] = work.from to edit
                edits.newest = file to still
                replace(work.file, file)
            } catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { failed = true }
            finally { busy = false; editing = null }
        }
    }

    Dialog(close, DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false)) {
        val window = (LocalView.current.parent as? DialogWindowProvider)?.window
        SideEffect {
            @Suppress("DEPRECATION")
            window?.setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE)
        }
        // Dark around the photos by day too.
        MaterialTheme(MaterialTheme.colorScheme.copy(surface = Color(0xFF17191C), onSurface = Color.White, onSurfaceVariant = Color(0xFFB4BAC0))) {
            CompositionLocalProvider(LocalContentColor provides Color.White) {
                val work = editing
                val focus = LocalFocusManager.current
                LaunchedEffect(work != null) { if (work != null) focus.clearFocus(true) }
                Column(Modifier.fillMaxSize().background(Color.Black).safeDrawingPadding().imePadding().then(if (work == null) Modifier else Modifier.clearAndSetSemantics {})) {
                    BackHandler(onBack = close)
                    Row(Modifier.fillMaxWidth().padding(horizontal = 6.dp), verticalAlignment = Alignment.CenterVertically) {
                        TelegramButton(R.drawable.msg_arrow_back, "Back", Color.White, onClick = close)
                        Text(if (shown.size > 1) "${pager.currentPage + 1} of ${shown.size}".asLabel() else "", Modifier.weight(1f).padding(start = 4.dp), fontSize = 18.sp)
                        if (isPicture(now) && now.extension.lowercase() != "gif") {
                            TelegramButton(R.drawable.media_crop, "Cut or turn", Color.White, !busy) { edit(now, false) }
                            TelegramButton(R.drawable.media_draw, "Draw", Color.White, !busy) { edit(now, true) }
                        }
                        TelegramButton(R.drawable.msg_delete, if (isVideo(now)) "Remove this video" else "Remove this photo", Color.White, !busy) {
                            draft = draft.withFiles(draft.files - now)
                        }
                    }
                    Box(Modifier.fillMaxWidth().weight(1f), Alignment.Center) {
                        HorizontalPager(pager, Modifier.fillMaxSize(), beyondViewportPageCount = 1, key = { shown.getOrNull(it)?.path ?: it }) { page ->
                            shown.getOrNull(page)?.let { Large(it, edits.still(it)) }
                        }
                        if (busy) CircularProgressIndicator(color = Color.White)
                    }
                    if (failed) Text("Couldn’t change this photo.", Modifier.padding(horizontal = 16.dp, vertical = 6.dp), color = Color(0xFFFF8A80))
                    if (tooLong) Text("Message is too long.", Modifier.padding(horizontal = 16.dp, vertical = 6.dp), color = Color(0xFFFF8A80))
                    if (shown.size > 1) Row(Modifier.horizontalScroll(rememberScrollState()).padding(horizontal = 10.dp, vertical = 6.dp), Arrangement.spacedBy(6.dp)) {
                        shown.forEachIndexed { index, file ->
                            // Those that stay keep their picture when one goes.
                            key(file) {
                                val small = rememberStill(file, 160, edits.still(file))
                                Box(Modifier.size(50.dp).clip(RoundedCornerShape(8.dp)).background(Color(0xFF2A2D31))
                                    .border(2.dp, if (file == now) MaterialTheme.colorScheme.primary else Color.Transparent, RoundedCornerShape(8.dp))
                                    .clickable(onClickLabel = "Show") { scope.launch { pager.animateScrollToPage(index) } }
                                    .semantics { contentDescription = "${index + 1} of ${shown.size}" }) {
                                    if (small != null) Image(small, null, Modifier.fillMaxSize(), ContentScale.Crop)
                                }
                            }
                        }
                    }
                    if (smaller && shown.any(::mayShrink)) Row(Modifier.align(Alignment.End).toggleable(original, enabled = !busy, role = Role.Switch) { original = it }
                        .heightIn(min = 48.dp).padding(horizontal = 14.dp), Arrangement.spacedBy(10.dp), Alignment.CenterVertically) {
                        Text("Original", fontSize = 15.sp)
                        Switch(original, null)
                    }
                    Row(Modifier.fillMaxWidth().background(MaterialTheme.colorScheme.surface).padding(start = 14.dp, end = 6.dp, top = 5.dp, bottom = 5.dp),
                        verticalAlignment = Alignment.CenterVertically) {
                        MessageEditor(draftState, "Add a message", !busy, ink = MaterialTheme.colorScheme.onSurface, pale = MaterialTheme.colorScheme.onSurfaceVariant, formats = formats)
                        val ready = send != null && !busy && !tooLong
                        Box(Modifier.padding(start = 6.dp).size(44.dp).background(MaterialTheme.colorScheme.primary.copy(alpha = if (ready) 1f else .4f), CircleShape), Alignment.Center) {
                            TelegramButton(R.drawable.send_plane_24, "Send", Color.White, ready, sendOnRelease = true) { send?.invoke(original) }
                        }
                    }
                }
                // Over the photos, which stay as they are.
                if (work != null) PhotoEditor(work.photo, work.before, work.drawing, busy, { if (!busy) editing = null }) { finish(work, it) }
            }
        }
    }
}

/** [file]: what the draft has. [from]: the photo it was made from. */
private class Editing(val file: File, val from: File, val before: PhotoEdit, val drawing: Boolean, val photo: Photo)

@Composable
private fun Large(file: File, known: ImageBitmap?) = Box(Modifier.fillMaxSize(), Alignment.Center) {
    val picture = rememberStill(file, if (isVideo(file)) 1280 else 2048, known)
    if (picture != null) Image(picture, if (isVideo(file)) "Video" else "Photo", Modifier.fillMaxSize())
    if (isVideo(file)) Icon(painterResource(R.drawable.ic_play), null,
        Modifier.background(Color.Black.copy(alpha = .5f), CircleShape).padding(14.dp).size(34.dp), tint = Color.White)
}
