package org.telegram.friends

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.graphics.Bitmap
import android.graphics.ColorSpace
import android.graphics.ImageDecoder
import android.graphics.Paint
import android.graphics.Rect
import android.net.Uri
import android.os.PersistableBundle
import android.util.Base64
import android.widget.Toast
import androidx.compose.foundation.*
import androidx.compose.foundation.gestures.rememberTransformableState
import androidx.compose.foundation.gestures.transformable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.*
import app.shenzhen.friends.embed.SZFriends
import app.shenzhen.friends.plugin.FriendsException
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.*
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.io.File
import kotlin.math.roundToInt

@Composable
internal fun NativeProfile(data: JSONObject?, back: () -> Unit, devices: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val name = data?.optJSONObject("name")?.string("value").orEmpty()
    val id = data?.optJSONObject("id")?.string("friends_id").orEmpty()
    val picture = data?.optJSONObject("picture")
    val links = data?.optJSONObject("links")
    val friend = links?.optJSONObject("friend")
    val url = friend?.string("url").orEmpty()
    val downloads = links?.entries("downloads").orEmpty()
    var editing by remember { mutableStateOf<String?>(null) }
    var choosing by remember { mutableStateOf(false) }
    var resetting by remember { mutableStateOf<String?>(null) }
    var revoking by remember { mutableStateOf<JSONObject?>(null) }
    var busy by remember { mutableStateOf(false) }

    fun notice(text: String) = Toast.makeText(context, text, Toast.LENGTH_SHORT).show()
    fun perform(error: String, action: suspend () -> Unit) {
        if (busy) return
        busy = true
        scope.launch {
            try {
                check(id.isNotBlank() && id == FriendsHost.list.value?.optJSONObject("footer")?.string("friends_id"))
                action()
            } catch (_: TimeoutCancellationException) {
                notice("No response. Try again.")
            } catch (cancel: CancellationException) {
                throw cancel
            } catch (e: Exception) {
                notice(if ((e as? FriendsException)?.code == "name_invalid") "Use up to 40 characters." else error)
            } finally {
                busy = false
            }
        }
    }
    fun savePicture(value: suspend () -> JSONObject) = perform("Couldn’t update your picture.") {
        val image = withContext(Dispatchers.Default) { value() }
        FriendsHost.call("set_picture", JSONObject().put("picture", image))
        choosing = false
    }
    var query by remember { mutableStateOf("") }
    val pickPhoto = rememberPicturePicker { image ->
        check(id.isNotBlank() && id == FriendsHost.list.value?.optJSONObject("footer")?.string("friends_id"))
        FriendsHost.call("set_picture", JSONObject().put("picture", image))
    }
    Column(Modifier.fillMaxSize().background(colors.surface)) {
        Header("Edit profile", back = back)
        if (busy || data == null) LinearProgressIndicator(Modifier.fillMaxWidth())
        if (data == null) return@Column
        LazyColumn(Modifier.fillMaxWidth(), contentPadding = PaddingValues(bottom = 20.dp)) {
            item {
                Column(Modifier.fillMaxWidth().padding(top = 18.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                    val face = picture?.optJSONObject("avatar") ?: initialsAvatar(name.ifBlank { id })
                    val photo = photoPath(face)
                    if (photo.isNotEmpty()) GrowingPicture(photo, name.ifBlank { "Your picture" }, pickPhoto,
                        sign = { ChangeSign(32.dp, "Choose photo", !busy, pickPhoto) }) { FriendsAvatar(face, 92.dp) }
                    else Box(Modifier.clickable(enabled = !busy, role = Role.Button,
                        onClickLabel = "Choose photo", onClick = pickPhoto)) {
                        FriendsAvatar(face, 92.dp)
                        Box(Modifier.align(Alignment.BottomEnd).size(32.dp).clip(CircleShape).background(colors.primary),
                            contentAlignment = Alignment.Center) {
                            Icon(painterResource(R.drawable.msg_addphoto), "Choose photo", Modifier.size(20.dp), colors.onPrimary)
                        }
                    }
                    Row {
                        TextButton(onClick = pickPhoto, enabled = !busy) { Text("Set photo") }
                        TextButton(onClick = { choosing = true }, enabled = !busy && picture != null) { Text("Choose animal") }
                    }
                }
                ProfileRow(R.drawable.msg_edit, name.ifBlank { "Set name" }, "Display name", !busy) { editing = name }
                HorizontalDivider(Modifier.padding(start = 64.dp), thickness = 0.5.dp)
                ProfileRow(R.drawable.msg_newphone, "Devices", "", !busy, devices)
            }
            if (url.isNotBlank()) item {
                ProfileTitle("Invite link")
                ProfileRow(R.drawable.msg_link, "Copy invite link", "", !busy) {
                    val clip = ClipData.newPlainText("Invite link", url)
                    clip.description.extras = PersistableBundle().apply { putBoolean("android.content.extra.IS_SENSITIVE", true) }
                    context.getSystemService(ClipboardManager::class.java)?.setPrimaryClip(clip)
                    if (android.os.Build.VERSION.SDK_INT < 33) notice("Link copied")
                }
                Text("Anyone with the link can add you without approval.", Modifier.padding(horizontal = 18.dp),
                    color = colors.onSurfaceVariant, fontSize = 14.sp)
                if (friend?.optJSONObject("reset")?.string("action") == "reset_friend_link") {
                    TextButton(onClick = { resetting = url }, enabled = !busy, modifier = Modifier.padding(start = 6.dp)) {
                        Text("Reset link", color = colors.error)
                    }
                }
            }
            if (downloads.isNotEmpty()) {
                item { ProfileTitle("Download links") }
                item { ListSearch(query, downloads.size, Modifier.padding(horizontal = 18.dp, vertical = 4.dp)) { query = it } }
                val shown = downloads.filter { found(query, it.string("file_name")) }
                if (shown.isEmpty()) item { NothingFound(Modifier.padding(horizontal = 18.dp)) }
                items(shown, key = { it.string("link_id") }) { link ->
                    Row(Modifier.fillMaxWidth().padding(start = 18.dp, end = 6.dp).heightIn(min = 60.dp),
                        verticalAlignment = Alignment.CenterVertically) {
                        Column(Modifier.weight(1f)) {
                            Text(link.string("file_name"), maxLines = 2, overflow = TextOverflow.Ellipsis)
                            Text(listOf(link.string("downloads_label"), link.string("expires_label")).filter { it.isNotEmpty() }
                                .joinToString(" · "), color = colors.onSurfaceVariant, fontSize = 14.sp)
                        }
                        if (profileDownloadId(link) != null) {
                            TextButton(onClick = { revoking = link }, enabled = !busy) { Text("Revoke", color = colors.error) }
                        }
                    }
                }
            }
        }
    }
    editing?.let { text ->
        val focus = remember { FocusRequester() }
        val valid = !busy && text.trim() != name && (text.isEmpty() || text.isNotBlank())
        fun save() {
            if (!valid) return
            perform("Couldn’t save your name.") {
                FriendsHost.call("set_name", JSONObject().put("name", text.trim()))
                editing = null
            }
        }
        AlertDialog(onDismissRequest = { if (!busy) editing = null }, title = { Text("Display name") },
            text = {
                OutlinedTextField(text, { if (it.length <= 512) editing = it }, Modifier.fillMaxWidth().focusRequester(focus),
                    singleLine = true, enabled = !busy, placeholder = { Text("Your name") },
                    keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Words, imeAction = ImeAction.Done),
                    keyboardActions = KeyboardActions(onDone = { save() }))
                LaunchedEffect(Unit) { focus.requestFocus() }
            },
            confirmButton = { TextButton(onClick = ::save, enabled = valid) { Text("Save") } },
            dismissButton = { TextButton(onClick = { editing = null }, enabled = !busy) { Text("Cancel") } })
    }
    if (choosing && picture != null) {
        val set = picture.optInt("animal_set", 1)
        AnimalChooser(set, picture.optInt("selected_index", -1), busy, { choosing = false }) { index ->
            savePicture { JSONObject().put("kind", "animal").put("set", set).put("index", index) }
        }
    }
    val link = revoking
    if (resetting != null || link != null) {
        fun dismiss() { resetting = null; revoking = null }
        val reset = link == null
        AlertDialog(onDismissRequest = { if (!busy) dismiss() },
            title = { Text(if (reset) "Reset invite link?" else "Revoke download link?") },
            text = { Text(if (reset) "The old link will stop working. Existing friends won’t be affected."
                else "The link for “${link?.string("file_name")}” will stop working.") },
            confirmButton = {
                TextButton(enabled = !busy, onClick = {
                    perform("Couldn’t update the link.") {
                        if (link == null) {
                            if (resetting == url && url.isNotEmpty()) FriendsHost.call("reset_friend_link")
                        } else {
                            val id = checkNotNull(profileDownloadId(link))
                            check(links?.entries("downloads")?.any { profileDownloadId(it) == id } == true)
                            FriendsHost.call("revoke_link", JSONObject().put("link_id", id))
                        }
                        dismiss()
                    }
                }) { Text(if (reset) "Reset" else "Revoke", color = colors.error) }
            },
            dismissButton = { TextButton(onClick = ::dismiss, enabled = !busy) { Text("Cancel") } })
    }
}

@Composable
private fun ProfileRow(icon: Int, title: String, detail: String, enabled: Boolean, click: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    Row(Modifier.fillMaxWidth().clickable(enabled = enabled, onClick = click).heightIn(min = 60.dp)
        .padding(horizontal = 18.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        Icon(painterResource(icon), null, Modifier.size(26.dp), tint = colors.primary)
        Column(Modifier.weight(1f).padding(start = 20.dp)) {
            Text(title, fontSize = 17.sp, maxLines = 2, overflow = TextOverflow.Ellipsis)
            if (detail.isNotBlank()) Text(detail, fontSize = 14.sp, color = colors.onSurfaceVariant)
        }
    }
}

@Composable
private fun ProfileTitle(title: String) {
    HorizontalDivider(thickness = 8.dp, color = MaterialTheme.colorScheme.surfaceContainer)
    Text(title, Modifier.padding(start = 18.dp, top = 15.dp, bottom = 4.dp),
        fontSize = 15.sp, color = MaterialTheme.colorScheme.primary, fontWeight = FontWeight.Medium)
}

@Composable
private fun AnimalChooser(set: Int, selected: Int, busy: Boolean, close: () -> Unit, choose: (Int) -> Unit) {
    val animals by produceState<List<JSONObject>?>(null, set) {
        value = withContext(Dispatchers.IO) {
            runCatching {
                val path = File(FriendsHost.home, "FriendsAnimals/manifest.json")
                val manifest = JSONObject(checkNotNull(SZFriends.read(path.path)).decodeToString())
                check(manifest.optInt("set") == set)
                manifest.entries("animals")
            }.getOrDefault(emptyList())
        }
    }
    var query by remember { mutableStateOf("") }
    AlertDialog(onDismissRequest = { if (!busy) close() }, title = { Text("Choose animal") },
        text = {
            val choices = animals
            when {
                choices == null -> LinearProgressIndicator(Modifier.fillMaxWidth())
                choices.isEmpty() -> Text("Animals unavailable.")
                else -> Column {
                    val shown = choices.filter { found(query, it.string("name")) }
                    ListSearch(query, choices.size, Modifier.padding(bottom = 8.dp)) { query = it }
                    if (shown.isEmpty()) NothingFound()
                    LazyVerticalGrid(GridCells.Adaptive(56.dp), Modifier.fillMaxWidth().heightIn(max = 390.dp)) {
                    items(shown, key = { it.optInt("index") }) { item ->
                        val index = item.optInt("index")
                        val avatar = remember(set, index) { JSONObject().put("kind", "animal").put("set", set)
                            .put("index", index).put("color", item.string("color")) }
                        Box(Modifier.aspectRatio(1f).clip(CircleShape).then(if (selected == index)
                            Modifier.border(2.dp, MaterialTheme.colorScheme.primary, CircleShape) else Modifier)
                            .selectable(selected == index, !busy, Role.RadioButton) { choose(index) }
                            .semantics { contentDescription = item.string("name") },
                            contentAlignment = Alignment.Center) { FriendsAvatar(avatar, 48.dp) }
                    }
                } }
            }
        }, confirmButton = { TextButton(onClick = close, enabled = !busy) { Text("Cancel") } })
}

// Decode only a bounded, orientation-correct preview. The original image and
// its metadata never enter the helper, the clipboard or a temporary file.
internal fun profileBitmap(context: Context, uri: Uri, side: Int = 1536): Bitmap {
    require(uri.scheme == "content")
    return plainBitmap(ImageDecoder.createSource(context.contentResolver, uri), side)
}

internal fun plainBitmap(source: ImageDecoder.Source, side: Int): Bitmap = ImageDecoder.decodeBitmap(source) { decoder, info, _ ->
    val (width, height) = info.size.let { it.width to it.height }
    require(width in 1..16384 && height in 1..16384 && width.toLong() * height <= 120_000_000L)
    val scale = minOf(1f, side.toFloat() / maxOf(width, height))
    decoder.setTargetSize(maxOf(1, (width * scale).roundToInt()), maxOf(1, (height * scale).roundToInt()))
    decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
    decoder.setTargetColorSpace(ColorSpace.get(ColorSpace.Named.SRGB))
}

internal fun profileJpeg(image: Bitmap, crop: Rect): String {
    val output = Bitmap.createBitmap(256, 256, Bitmap.Config.ARGB_8888)
    try {
        val canvas = android.graphics.Canvas(output)
        canvas.drawColor(android.graphics.Color.WHITE)
        canvas.drawBitmap(image, crop, Rect(0, 0, 256, 256), Paint(Paint.FILTER_BITMAP_FLAG))
        val bytes = ByteArrayOutputStream()
        for (quality in listOf(92, 85, 75, 65, 50)) {
            bytes.reset()
            if (output.compress(Bitmap.CompressFormat.JPEG, quality, bytes) && bytes.size() in 1..(48 * 1024)) {
                return Base64.encodeToString(bytes.toByteArray(), Base64.NO_WRAP)
            }
        }
        error("Image exceeds the avatar limit")
    } finally { output.recycle() }
}

private val downloadId = Regex("[A-Za-z0-9_-]{21}[AQgw]")

internal fun profileDownloadId(row: JSONObject): String? {
    val action = row.optJSONObject("revoke") ?: return null
    val id = row.string("link_id")
    return id.takeIf { action.string("action") == "revoke_link" && action.string("link_id") == id && downloadId.matches(id) }
}

internal data class ProfileCrop(val left: Int, val top: Int, val side: Int)

// Display and encode the exact same square, including odd-sized image edges.
internal fun profileCrop(width: Int, height: Int, zoom: Float, x: Float, y: Float): ProfileCrop {
    val short = minOf(width, height)
    val side = (short / zoom.coerceIn(1f, 4f)).roundToInt().coerceIn(1, short)
    val left = (x - side / 2f).roundToInt().coerceIn(0, width - side)
    val top = (y - side / 2f).roundToInt().coerceIn(0, height - side)
    return ProfileCrop(left, top, side)
}

@Composable
internal fun PhotoCrop(image: Bitmap, busy: Boolean, close: () -> Unit, use: (Rect) -> Unit) {
    val bitmap = remember(image) { image.asImageBitmap() }
    var zoom by remember(image) { mutableFloatStateOf(1f) }
    var center by remember(image) { mutableStateOf(Offset(image.width * .5f, image.height * .5f)) }
    val short = minOf(image.width, image.height)
    val (left, top, side) = profileCrop(image.width, image.height, zoom, center.x, center.y)
    var edge by remember { mutableIntStateOf(1) }
    fun adjust(value: Float, drag: Offset = Offset.Zero) {
        zoom = value.coerceIn(1f, 4f)
        val half = short / zoom * .5f
        val next = center - drag * (2 * half / edge)
        center = Offset(next.x.coerceIn(half, image.width - half), next.y.coerceIn(half, image.height - half))
    }
    val transform = rememberTransformableState { scale, drag, _ -> adjust(zoom * scale, drag) }
    AlertDialog(onDismissRequest = { if (!busy) close() }, title = { Text("Adjust photo") },
        text = {
            Column(horizontalAlignment = Alignment.CenterHorizontally) {
                Canvas(Modifier.sizeIn(maxWidth = 260.dp, maxHeight = 260.dp).aspectRatio(1f).clip(CircleShape)
                    .background(androidx.compose.ui.graphics.Color.White)
                    .onSizeChanged { edge = it.width.coerceAtLeast(1) }
                    .transformable(transform, enabled = !busy).semantics { contentDescription = "Pan and zoom photo" }) {
                    drawImage(bitmap, srcOffset = IntOffset(left, top), srcSize = IntSize(side, side),
                        dstSize = IntSize(edge, edge), filterQuality = FilterQuality.Medium)
                }
                Slider(zoom, { adjust(it) }, valueRange = 1f..4f, enabled = !busy,
                    modifier = Modifier.semantics { contentDescription = "Zoom" })
            }
        },
        confirmButton = { TextButton(onClick = { use(Rect(left, top, left + side, top + side)) }, enabled = !busy) {
            Text("Use photo")
        } },
        dismissButton = { TextButton(onClick = close, enabled = !busy) { Text("Cancel") } })
}
