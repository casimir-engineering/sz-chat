package org.telegram.friends

import android.content.Context
import android.content.SharedPreferences
import android.graphics.Bitmap
import android.graphics.ImageDecoder
import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts.PickVisualMedia
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.geometry.isSpecified
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.layout.onPlaced
import androidx.compose.ui.layout.positionInWindow
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.unit.toSize
import androidx.core.content.edit
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File
import java.util.UUID
import java.util.concurrent.FutureTask
import kotlin.math.roundToInt

/** From the upper left to the lower right corner. The same colors as on the iPhone. */
internal enum class BackTone(val title: String, private val day: Pair<Long, Long>, private val night: Pair<Long, Long>) {
    BLUE("Blue", 0xFFD3E4F7 to 0xFFB7D0EE, 0xFF14233C to 0xFF0C1628),
    PURPLE("Purple", 0xFFE6DEF6 to 0xFFCFC6EC, 0xFF251D3B to 0xFF161126),
    PINK("Pink", 0xFFF8DFE7 to 0xFFEEC7D6, 0xFF351C28 to 0xFF201119),
    ORANGE("Orange", 0xFFFBE6D2 to 0xFFF3CFB0, 0xFF35241A to 0xFF1F150F),
    YELLOW("Yellow", 0xFFF8F0CF to 0xFFEBDFAE, 0xFF2E2A18 to 0xFF1B180D),
    GREEN("Green", 0xFFDCEFCF to 0xFFBFE0B6, 0xFF1B2E1C to 0xFF0F1B11),
    GRAY("Gray", 0xFFE9EBEE to 0xFFD5D9DE, 0xFF1F2226 to 0xFF121416);

    fun brush(dark: Boolean) = (if (dark) night else day).let { Brush.linearGradient(listOf(Color(it.first), Color(it.second))) }
}

/** What the person chose to lie behind the messages of every chat: nothing of their own, a color or a photo. */
@Stable
internal class OwnBackground(context: Context, private val prefs: SharedPreferences) {
    private class Read(val key: String, val image: ImageBitmap?)

    private val file = File(context.noBackupFilesDir, "chat-background.jpg")
    private val resolver = context.contentResolver
    /** Empty, the name of a tone, or "photo " and which one. */
    private var choice by mutableStateOf(prefs.getString("background", "").orEmpty())
    var blurred by mutableStateOf(prefs.getBoolean("background_blur", false))
        private set
    val isPhoto get() = choice.startsWith("photo ")
    val tone get() = BackTone.entries.firstOrNull { it.name == choice }
    val title get() = if (isPhoto) "Photo" else tone?.title ?: "Standard"
    val key get() = if (!isPhoto) "" else if (blurred) "$choice blurred" else choice

    private var read by mutableStateOf<Read?>(null)
    private var first: FutureTask<Read>? = null

    /** Begins to read the photo while the app starts, so that the first chat opens with it. */
    fun ahead() {
        val now = key
        if (now.isEmpty() || read != null || first != null) return
        first = FutureTask { Read(now, open(blurred)) }.also { Thread(it, "Chat background").start() }
    }

    /** Null also if it can't be read. While another one is being read, the one before stays. */
    fun photo(): ImageBitmap? {
        if (!isPhoto) return null
        ahead()
        return (read ?: first?.get())?.image
    }

    suspend fun refresh() {
        val now = key
        if (now.isEmpty()) return
        val known = read ?: first?.let { withContext(Dispatchers.IO) { it.get() } }
        val next = known?.takeIf { it.key == now } ?: withContext(Dispatchers.IO) { Read(now, open(now.endsWith(" blurred"))) }
        if (key != now) return
        if (next.image == null && !file.exists()) choose(null) else read = next
    }

    fun choose(tone: BackTone?) {
        save(tone?.name.orEmpty())
        read = null
        first = null
        file.delete()
    }

    fun blur(on: Boolean) {
        blurred = on
        prefs.edit { putBoolean("background_blur", on) }
    }

    /** Keeps a copy without its place and camera details. False if it can't be opened. */
    suspend fun take(uri: Uri): Boolean = withContext(NonCancellable) {
        val name = "photo " + UUID.randomUUID()
        val blur = blurred
        val image = withContext(Dispatchers.IO) {
            try {
                val part = File(file.path + ".part")
                val whole = plainBitmap(ImageDecoder.createSource(resolver, uri), 2600)
                part.outputStream().use { check(whole.compress(Bitmap.CompressFormat.JPEG, 88, it)) }
                checkNotNull(open(blur, part)).also { check(part.renameTo(file)) }
            } catch (_: Exception) { null } catch (_: OutOfMemoryError) { null }
        } ?: return@withContext false
        read = Read(if (blur) "$name blurred" else name, image)
        save(name)
        true
    }

    private fun save(value: String) {
        choice = value
        prefs.edit { putString("background", value) }
    }

    private fun open(blur: Boolean, file: File = this.file): ImageBitmap? = try {
        val image = plainBitmap(ImageDecoder.createSource(file), if (blur) 450 else 2600)
        (if (blur) soft(image) else image).asImageBitmap()
    } catch (_: Exception) { null } catch (_: OutOfMemoryError) { null }
}

/** Blurred: each point becomes the mean of those around it, three times along both sides. */
private fun soft(image: Bitmap): Bitmap {
    val width = image.width
    val height = image.height
    var from = IntArray(width * height).also { image.getPixels(it, 0, width, 0, 0, width, height) }
    var to = IntArray(from.size)
    fun line(start: Int, step: Int, count: Int) {
        val reach = 6
        var r = 0
        var g = 0
        var b = 0
        fun add(at: Int, sign: Int) {
            val color = from[start + at.coerceIn(0, count - 1) * step]
            r += sign * (color shr 16 and 255)
            g += sign * (color shr 8 and 255)
            b += sign * (color and 255)
        }
        for (at in -reach..reach) add(at, 1)
        val all = 2 * reach + 1
        for (at in 0 until count) {
            to[start + at * step] = (255 shl 24) or (r / all shl 16) or (g / all shl 8) or (b / all)
            add(at + reach + 1, 1)
            add(at - reach, -1)
        }
    }
    repeat(3) {
        for (y in 0 until height) line(y * width, 1, width)
        from = to.also { to = from }
        for (x in 0 until width) line(x, width, height)
        from = to.also { to = from }
    }
    return Bitmap.createBitmap(from, width, height, Bitmap.Config.ARGB_8888)
}

/**
 * Behind the messages. [window]: the place is only a part of the screen that changes with the keyboard; a photo stays
 * where it is then.
 */
@Composable
internal fun Modifier.chatBackground(window: Boolean = false): Modifier {
    val style = LocalAppearance.current
    val usual = chatBackdrop()
    val photo = style.own.photo() ?: return background(usual)
    val dark = style.dark
    val screen = LocalWindowInfo.current.containerSize.toSize()
    var at by remember { mutableStateOf(Offset.Zero) }
    return onPlaced { if (window) at = it.positionInWindow() }.drawBehind {
        // The person's photo isn't in a feedback picture without personal content.
        if (FeedbackPicture.hiding) { drawRect(usual); return@drawBehind }
        val room = if (window && screen.isSpecified && screen.width >= size.width && screen.height >= size.height) screen else size
        val from = if (room == size) Offset.Zero else at
        val scale = maxOf(room.width / photo.width, room.height / photo.height)
        val drawn = Size(photo.width * scale, photo.height * scale)
        clipRect {
            drawImage(photo, dstOffset = IntOffset(((room.width - drawn.width) / 2 - from.x).roundToInt(), ((room.height - drawn.height) / 2 - from.y).roundToInt()),
                dstSize = IntSize(drawn.width.roundToInt() + 1, drawn.height.roundToInt() + 1))
        }
        // By night a bright photo would outshine the messages.
        if (dark) drawRect(Color.Black, alpha = .45f)
    }
}

/** For words and signs that stand on the background itself: on a photo they get a ground of their own. */
@Composable
internal fun Modifier.onPhoto(): Modifier =
    if (LocalAppearance.current.own.isPhoto) background(Tones.service.now, RoundedCornerShape(16.dp)).padding(horizontal = 10.dp, vertical = 5.dp) else this

/** The clock and the signs beside it stay readable on a photo. */
@Composable
internal fun BoxScope.ClockOnPhoto(over: OverChat) {
    if (!LocalAppearance.current.own.isPhoto) return
    val ground = Tones.page.now
    Box(Modifier.align(Alignment.TopCenter).fillMaxWidth().height(over.clock + 14.dp)
        .background(Brush.verticalGradient(0f to ground.copy(alpha = .8f), .6f to ground.copy(alpha = .6f), 1f to ground.copy(alpha = 0f))))
}

@Composable
internal fun ChatBackgroundScreen(back: () -> Unit) {
    val style = LocalAppearance.current
    val own = style.own
    val scope = rememberCoroutineScope()
    var busy by remember { mutableStateOf(false) }
    var failed by remember { mutableStateOf(false) }
    val picker = rememberLauncherForActivityResult(PickVisualMedia()) { uri ->
        if (uri != null && !busy) {
            busy = true
            scope.launch {
                try { failed = !own.take(uri) }
                catch (cancel: CancellationException) { throw cancel }
                finally { busy = false }
            }
        }
    }
    if (failed) AlertDialog(onDismissRequest = { failed = false }, title = { Text("Couldn’t open this photo") }, text = { Text("Choose another one.") },
        confirmButton = { TextButton({ failed = false }) { Text("OK") } })
    SettingsPage("Chat background", back) {
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Box(Modifier.fillMaxWidth().padding(horizontal = Sizes.cardSide).height(260.dp).clip(RoundedCornerShape(Sizes.cardCorner)).chatBackground(),
                Alignment.BottomCenter) {
                ChatPattern()
                Column(Modifier.fillMaxWidth().padding(14.dp), Arrangement.spacedBy(7.dp)) {
                    BubbleSample("How does this look?", false)
                    BubbleSample("Just right.", true)
                }
            }
            SettingsNote("Used in all your chats. Only you see it.")
        }
        SettingsCard {
            Box(contentAlignment = Alignment.CenterEnd) {
                SettingsRow(if (own.isPhoto) "Choose another photo" else "Choose a photo", R.drawable.msg_photos, enabled = !busy) {
                    try { picker.launch(PickVisualMediaRequest(PickVisualMedia.ImageOnly)) } catch (_: android.content.ActivityNotFoundException) { failed = true }
                }
                if (busy) CircularProgressIndicator(Modifier.padding(end = Sizes.rowSide).size(22.dp), strokeWidth = 2.dp)
            }
            if (own.isPhoto) {
                SettingsLine()
                SettingsSwitch("Blur the photo", own.blurred) { own.blur(it) }
            }
        }
        SettingsCard {
            SettingsHeading("Colors")
            Column(Modifier.padding(horizontal = Sizes.rowSide, vertical = 8.dp), Arrangement.spacedBy(14.dp)) {
                (listOf<BackTone?>(null) + BackTone.entries).chunked(4).forEach { row ->
                    Row(Modifier.fillMaxWidth(), Arrangement.spacedBy(12.dp)) {
                        row.forEach { Swatch(it, !own.isPhoto && own.tone == it, !busy, Modifier.weight(1f)) { own.choose(it) } }
                    }
                }
            }
            // There is no pattern on a photo.
            if (!own.isPhoto) {
                SettingsLine()
                SettingsSwitch("Wallpaper pattern", style.pattern) { style.wallpaper(it) }
            }
        }
    }
}

@Composable
private fun Swatch(tone: BackTone?, chosen: Boolean, enabled: Boolean, modifier: Modifier, choose: () -> Unit) {
    val shape = RoundedCornerShape(12.dp)
    val accent = MaterialTheme.colorScheme.primary
    val fill = tone?.brush(LocalAppearance.current.dark) ?: Brush.linearGradient(listOf(Tones.chatPage.now, Tones.chatPageEnd.now))
    Column(modifier.selectable(chosen, enabled = enabled, role = Role.RadioButton, onClick = choose), Arrangement.spacedBy(5.dp), Alignment.CenterHorizontally) {
        Box(Modifier.fillMaxWidth().height(68.dp).background(fill, shape)
            .border(if (chosen) 3.dp else 1.dp, if (chosen) accent else Tones.text.now.copy(alpha = .12f), shape), Alignment.Center) {
            if (chosen) Icon(painterResource(R.drawable.input_done), null, Modifier.size(24.dp), tint = accent)
        }
        Text(tone?.title ?: "Standard", fontSize = 13.sp, color = Tones.text.now, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}
