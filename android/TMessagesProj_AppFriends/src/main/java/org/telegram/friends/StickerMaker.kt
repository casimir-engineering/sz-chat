package org.telegram.friends

import android.content.Context
import android.graphics.Bitmap
import android.graphics.ImageDecoder
import android.net.Uri
import android.widget.Toast
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts.PickMultipleVisualMedia
import androidx.activity.result.contract.ActivityResultContracts.PickVisualMedia
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import app.shenzhen.friends.plugin.FriendsException
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.io.File
import java.io.FileNotFoundException
import java.util.UUID

/** The library takes none that is larger, in bytes. */
private const val LARGEST = 2_000_000
/** The longest side of a sticker made from a photo. */
private const val SIDE = 512
/** The folder in the cache for what is made or copied on the way, and whether what was left in it is gone. */
private const val OWN = "stickers"
private var emptied = false
private const val UNFIT = "This picture can’t be made into a sticker."

/** Makes stickers of any pictures: one that moves as it is, of a photo the part that the person chooses. */
@Stable
internal class StickerMaker(private val context: Context, private val scope: CoroutineScope) {
    /** The photo to cut now. [part]: which of how many. */
    class Cut(val photo: Photo, val part: String, val done: CompletableDeferred<PhotoEdit?>)

    var cut by mutableStateOf<Cut?>(null)
        private set
    /** Something is being read or made. */
    var busy by mutableStateOf(false)
        private set
    private var work: Job? = null
    private var folder = File("")

    fun stop() { work?.cancel() }

    /** [said] gets what became of it. */
    private fun run(failed: (String) -> Unit, act: suspend () -> Unit) {
        // Also while a stopped one is still clearing up.
        if (work?.isCompleted == false) return
        work = scope.launch {
            // Everything made or copied on the way is in here, and gone afterwards.
            folder = File(File(context.cacheDir, OWN), UUID.randomUUID().toString())
            try {
                busy = true
                withContext(Dispatchers.IO) {
                    // What was left when the phone ended the app in the middle.
                    if (!emptied) { emptied = true; File(context.cacheDir, OWN).deleteRecursively() }
                    check(folder.mkdirs())
                }
                act()
            }
            catch (_: TimeoutCancellationException) { failed("Couldn’t add the sticker. Try again.") }
            catch (cancel: CancellationException) { throw cancel }
            catch (error: Exception) {
                failed(when {
                    (error.cause ?: error).let { it is FriendsException && it.code == "limit" } -> error.message.orEmpty()
                    error is NoRoom || full(error) || error is FriendsException && error.code == "disk_full" -> "There isn’t enough space on this phone."
                    error is FileNotFoundException -> "This file is no longer on this phone."
                    error is Unfit -> UNFIT
                    else -> "Couldn’t add the sticker. Try again."
                })
            } finally {
                busy = false
                cut = null
                withContext(NonCancellable + Dispatchers.IO) { folder.deleteRecursively() }
            }
        }
    }

    /** Of the picture of a message. */
    fun make(item: JSONObject, said: (String) -> Unit, failed: (String) -> Unit) = run(failed) {
        val path = item.optJSONObject("file")?.string("path").orEmpty()
        val file = withContext(Dispatchers.IO) {
            if (!FriendsHost.wasOffered(path)) throw FileNotFoundException()
            fileOfChats(context, path)
        }
        if (add(file, "")) said("Added to your stickers")
    }

    /** Of pictures that the person chose, one after the other. */
    fun make(uris: List<Uri>, said: (String) -> Unit, failed: (String) -> Unit) = run(failed) {
        // Also what was chosen in the phone's own chooser, which may be too much at once.
        val files = withContext(Dispatchers.IO) { keepFiles(context, uris, File(folder, "chosen")) }
        var added = 0
        var unfit = uris.size - files.size
        files.forEachIndexed { index, file ->
            try { if (add(file, if (files.size > 1) "${index + 1} of ${files.size}" else "", added)) added++ }
            catch (_: Unfit) { unfit++ }
            catch (full: FriendsException) {
                if (added > 0 && full.code == "limit") throw Exception(count(added) + ". " + full.message.orEmpty(), full)
                throw full
            }
        }
        val bad = if (unfit == 1) "1 picture can’t be made into a sticker." else "$unfit pictures can’t be made into stickers."
        if (added == 0 && unfit > 0) failed(if (uris.size == 1) UNFIT else bad)
        else if (added > 0) said(count(added) + if (unfit > 0) ". $bad" else "")
    }

    private fun count(added: Int) = if (added == 1) "Added to your stickers" else "$added stickers added"

    private class Unfit : Exception()

    /** Whether it was added, at [place], and not left out by the person. */
    private suspend fun add(from: File, part: String, place: Int = 0): Boolean =
        try { taken(from, part, place) } catch (_: OutOfMemoryError) { throw Unfit() }

    private suspend fun taken(from: File, part: String, place: Int): Boolean {
        busy = true
        val moving = withContext(Dispatchers.IO) {
            if (from.length() !in 1..64L * 1024 * 1024) throw Unfit()
            val bytes = from.readBytes()
            MovingPicture.of(bytes)?.let { it to if (bytes.size <= LARGEST) MovingPicture.withoutNotes(bytes) else null }
        }
        if (moving != null) {
            val (picture, plain) = moving
            // Android doesn't move a PNG.
            if (from.length() > LARGEST || picture.form == "png") made(place) { going ->
                try { smallerMoving(picture, LARGEST, going) }
                catch (cancel: CancellationException) { throw cancel }
                catch (_: Exception) { throw Unfit() }
            } else if (plain != null) made(place) { plain }
            else keep(from, place)
            return true
        }
        val photo = withContext(Dispatchers.IO) {
            try { Photo(plainBitmap(ImageDecoder.createSource(from), 2048)) } catch (_: Exception) { throw Unfit() }
        }
        // The app may have been locked while the person was choosing. The photo must not show above the lock.
        AppLock.check()
        snapshotFlow { AppLock.locked }.first { !it }
        val answer = CompletableDeferred<PhotoEdit?>()
        cut = Cut(photo, part, answer)
        busy = false
        val edit = answer.await()
        busy = true
        if (edit != null) made(place) { still(photo, edit) }
        cut = null
        return edit != null
    }

    private fun still(photo: Photo, edit: PhotoEdit): ByteArray {
        val part = photo.result(edit, 0)
        val scale = minOf(1f, SIDE.toFloat() / maxOf(part.width, part.height))
        val small = smaller(part, (part.width * scale).toInt().coerceAtLeast(1), (part.height * scale).toInt().coerceAtLeast(1))
        part.recycle()
        return java.io.ByteArrayOutputStream().also { check(small.compress(webpLossy, 90, it)) }.toByteArray().also { small.recycle() }
    }

    private suspend fun made(place: Int, make: (() -> Unit) -> ByteArray) {
        val file = File(folder, "sticker.webp")
        withContext(Dispatchers.Default) { val own = this; file.writeBytes(make { own.ensureActive() }) }
        keep(file, place)
    }

    private suspend fun keep(file: File, place: Int) = MyStickers.ask("sticker_add", JSONObject().put("path", file.absolutePath).put("index", place))

    /** What it needs over the screen: the photo to cut, and a sign while the person has to wait. */
    @Composable
    fun Shown() {
        val now = cut
        if (now != null) StickerCut(now, busy, ::stop) { now.done.complete(it) }
        else if (busy) {
            var late by remember { mutableStateOf(false) }
            LaunchedEffect(Unit) { kotlinx.coroutines.delay(400); late = true }
            if (late && !AppLock.locked) Dialog(::stop) {
                Surface(shape = MaterialTheme.shapes.large) {
                    Row(Modifier.padding(22.dp), Arrangement.spacedBy(16.dp), Alignment.CenterVertically) {
                        CircularProgressIndicator(Modifier.size(26.dp), strokeWidth = 2.5.dp)
                        Text("Making the sticker…")
                    }
                }
            }
        }
    }
}

@Composable
internal fun rememberStickerMaker(): StickerMaker {
    val context = LocalContext.current.applicationContext
    val scope = rememberCoroutineScope()
    val maker = remember { StickerMaker(context, scope) }
    maker.Shown()
    return maker
}

/** Whether a sticker can be made of the picture of a message. One that is among the person's stickers has [choices] of its own. */
internal fun canBeSticker(item: JSONObject) = MyStickers.on && MyStickers.fromFiles && hasFile(item) &&
    !isVideo(item) && !isVoice(item) && !item.optBoolean("my_sticker") &&
    item.optJSONObject("file")?.string("name").orEmpty().substringAfterLast('.', "").lowercase() in pictureForms

/** The part of a photo that becomes a sticker. [use] gets null for a photo that is left out. */
@Composable
private fun StickerCut(now: StickerMaker.Cut, busy: Boolean, close: () -> Unit, use: (PhotoEdit?) -> Unit) = Dialog(close,
    DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false)) {
    val photo = now.photo
    var edit by remember(now) { mutableStateOf(PhotoEdit()) }
    var square by remember(now) { mutableStateOf(false) }
    fun equal(from: PhotoEdit): PhotoEdit {
        val all = photo.size(from)
        val side = minOf(all.width * from.crop.width, all.height * from.crop.height)
        return from.copy(crop = Rect(from.crop.center.let { it.copy(it.x - side / all.width / 2, it.y - side / all.height / 2) }, Size(side / all.width, side / all.height)))
    }
    BackHandler(onBack = close)
    Column(Modifier.fillMaxSize().background(Color.Black).pointerInput(Unit) { detectTapGestures {} }.safeDrawingPadding()) {
        Text(if (now.part.isEmpty()) "New sticker" else "New sticker, ${now.part}", Modifier.padding(horizontal = 20.dp, vertical = 14.dp), color = Color.White, fontSize = 18.sp)
        Box(Modifier.fillMaxWidth().weight(1f), Alignment.Center) {
            // A photo that is clear in places needs something behind it on which dark lines can be seen too.
            CropArea(photo, edit, square, if (photo.image.hasAlpha()) Color(0xFF8A8F94) else Color.Transparent) { edit = edit.copy(crop = it) }
            if (busy) CircularProgressIndicator(color = Color.White)
        }
        Row(Modifier.fillMaxWidth().padding(vertical = 6.dp), Arrangement.SpaceEvenly, Alignment.CenterVertically) {
            for ((name, own) in listOf("Free" to false, "Square" to true)) FilterChip(square == own, {
                square = own
                if (own) edit = equal(edit)
            }, { Text(name) }, colors = FilterChipDefaults.filterChipColors(labelColor = Color.White),
                border = FilterChipDefaults.filterChipBorder(true, square == own, borderColor = Color.White.copy(alpha = .6f)))
            TelegramButton(R.drawable.msg_photo_rotate, "Turn left", Color.White) { edit = edit.left() }
            TelegramButton(R.drawable.msg_photo_flip, "Mirror", Color.White) { edit = edit.mirror() }
        }
        Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 6.dp), Arrangement.SpaceBetween) {
            if (now.part.isEmpty()) TextButton(close) { Text("Cancel") } else TextButton({ use(null) }, enabled = !busy) { Text("Skip") }
            Button({ use(edit) }, enabled = !busy) { Text("Add") }
        }
    }
}

/** Where new stickers can come from. */
internal class StickerSources(val photos: () -> Unit, val files: () -> Unit)

@Composable
internal fun rememberStickerSources(failed: (String) -> Unit, take: (List<Uri>) -> Unit): StickerSources {
    val several = rememberLauncherForActivityResult(remember { PickMultipleVisualMedia(30) }) { if (it.isNotEmpty()) take(it) }
    val chooser = rememberFileChooser(true, { failed("Couldn’t open your files.") }, "image/*", take)
    return StickerSources({
        try { several.launch(PickVisualMediaRequest(PickVisualMedia.ImageOnly)) } catch (_: Exception) { failed("Couldn’t open your photos.") }
    }, chooser.open)
}

/** Over the photo on the whole screen, where the notes of the chat aren't seen. */
internal fun sayShortly(context: Context, text: String) = Toast.makeText(context.applicationContext, text, Toast.LENGTH_SHORT).show()
