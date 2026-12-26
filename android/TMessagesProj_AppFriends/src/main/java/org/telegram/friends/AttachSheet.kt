package org.telegram.friends

import android.Manifest
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.MediaStore
import android.provider.Settings
import android.util.LruCache
import android.util.Size
import android.content.ContentResolver
import android.content.ContentUris
import androidx.activity.compose.LocalActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.scale
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.FileProvider
import androidx.core.content.edit
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.io.File
import java.util.UUID

/** A photo or video of this phone. [seconds] is null for a photo. */
private class Shot(val uri: Uri, val seconds: Long?)

private const val LATEST = 2000

private fun latest(context: Context, videos: Boolean): List<Shot> {
    val columns = arrayOf(MediaStore.Files.FileColumns._ID, MediaStore.Files.FileColumns.MEDIA_TYPE, MediaStore.Files.FileColumns.DURATION)
    val types = listOfNotNull(MediaStore.Files.FileColumns.MEDIA_TYPE_IMAGE, MediaStore.Files.FileColumns.MEDIA_TYPE_VIDEO.takeIf { videos })
    val query = Bundle().apply {
        putString(ContentResolver.QUERY_ARG_SQL_SELECTION, "${MediaStore.Files.FileColumns.MEDIA_TYPE} IN (${types.joinToString(",")})")
        // As in Telegram. DESC stands with each column: QUERY_ARG_SORT_DIRECTION only reaches the last one.
        putString(ContentResolver.QUERY_ARG_SQL_SORT_ORDER, "${MediaStore.Files.FileColumns.DATE_MODIFIED} DESC, ${MediaStore.Files.FileColumns._ID} DESC")
        putInt(ContentResolver.QUERY_ARG_LIMIT, LATEST)
    }
    val rows = context.contentResolver.query(MediaStore.Files.getContentUri(MediaStore.VOLUME_EXTERNAL), columns, query, null) ?: return emptyList()
    return rows.use {
        buildList {
            while (it.moveToNext() && size < LATEST) {
                val video = it.getInt(1) == MediaStore.Files.FileColumns.MEDIA_TYPE_VIDEO
                add(Shot(ContentUris.withAppendedId(if (video) MediaStore.Video.Media.EXTERNAL_CONTENT_URI
                    else MediaStore.Images.Media.EXTERNAL_CONTENT_URI, it.getLong(0)), if (video) it.getLong(2) / 1000 else null))
            }
        }
    }
}

private val small = object : LruCache<Uri, ImageBitmap>(32 * 1024 * 1024) {
    override fun sizeOf(key: Uri, value: ImageBitmap) = value.width * value.height * 4
}
private val reading = Dispatchers.IO.limitedParallelism(4)

@Composable
private fun rememberSmall(uri: Uri): ImageBitmap? {
    val resolver = LocalContext.current.contentResolver
    val picture = remember(uri) { mutableStateOf(small.get(uri)) }
    LaunchedEffect(uri) {
        if (picture.value == null) picture.value = withContext(reading) {
            runCatching { resolver.loadThumbnail(uri, Size(320, 320), null).asImageBitmap() }.getOrNull()
        }?.also { small.put(uri, it) }
    }
    return picture.value
}

private enum class PhotoAccess { NONE, SOME, ALL }

private val wanted = when {
    Build.VERSION.SDK_INT >= 34 -> arrayOf(Manifest.permission.READ_MEDIA_IMAGES, Manifest.permission.READ_MEDIA_VIDEO,
        Manifest.permission.READ_MEDIA_VISUAL_USER_SELECTED)
    Build.VERSION.SDK_INT == 33 -> arrayOf(Manifest.permission.READ_MEDIA_IMAGES, Manifest.permission.READ_MEDIA_VIDEO)
    else -> arrayOf(Manifest.permission.READ_EXTERNAL_STORAGE)
}

private fun access(context: Context): PhotoAccess {
    fun has(permission: String) = context.checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED
    return when {
        has(wanted[0]) -> PhotoAccess.ALL
        Build.VERSION.SDK_INT >= 34 && has(Manifest.permission.READ_MEDIA_VISUAL_USER_SELECTED) -> PhotoAccess.SOME
        else -> PhotoAccess.NONE
    }
}

private fun length(seconds: Long) = if (seconds >= 3600) "%d:%02d:%02d".format(seconds / 3600, seconds / 60 % 60, seconds % 60)
    else "%d:%02d".format(seconds / 60, seconds % 60)

/** A place that the phone's camera app may write one photo or video to. */
internal fun cameraFile(context: Context, name: String): File {
    val root = File(context.cacheDir, "szfriends-share")
    // What an interrupted visit to the camera left behind.
    root.listFiles()?.forEach { if (System.currentTimeMillis() - it.lastModified() > 24 * 3600 * 1000L) it.deleteRecursively() }
    return File(File(root, UUID.randomUUID().toString()).apply { mkdirs() }, name)
}

internal fun shareAuthority(context: Context) = "${context.packageName}.szfriends.share"
internal fun shared(context: Context, file: File) = FileProvider.getUriForFile(context, shareAuthority(context), file)

/** Once a photo from the camera has been copied for sending, the camera's own one goes. */
internal fun forgetShot(context: Context, uri: Uri) {
    if (uri.authority == shareAuthority(context)) runCatching { context.contentResolver.delete(uri, null, null) }
}

/**
 * What the paper clip opens while [open]: the phone's latest photos, its camera, its gallery and its files.
 * [room]: how many more can be sent. [files] gets what was chosen in another app
 * or is null where only photos can be sent. [videos]: whether those can be sent too. [take] gets what was picked, in that order.
 * It stays in the composition while closed, because the camera and the gallery answer after that.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun AttachSheet(open: Boolean, room: Int, close: () -> Unit, files: ((List<Uri>) -> Unit)?, report: (String?) -> Unit, note: String = "", videos: Boolean = files != null, take: (List<Uri>) -> Unit) {
    val context = LocalContext.current
    val activity = LocalActivity.current
    val prefs = remember { context.getSharedPreferences("attach", Context.MODE_PRIVATE) }
    var allowed by remember { mutableStateOf(access(context)) }
    var looked by remember { mutableIntStateOf(0) }
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) { allowed = access(context); looked++ }
    val permission = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) { allowed = access(context); looked++ }

    val one = rememberLauncherForActivityResult(ActivityResultContracts.PickVisualMedia()) { it?.let { uri -> take(listOf(uri)) } }
    val most = room.coerceIn(2, if (Build.VERSION.SDK_INT >= 33) MediaStore.getPickImagesMaxLimit() else 100)
    val several = rememberLauncherForActivityResult(remember(most) { ActivityResultContracts.PickMultipleVisualMedia(most) }) {
        if (it.isNotEmpty()) take(it)
    }
    val chooser = rememberFileChooser(room > 1, { report("Couldn’t open your files.") }) { files?.invoke(it) }
    // The phone may end this app while its camera is open.
    var shooting by rememberSaveable { mutableStateOf("") }
    fun shot(done: Boolean) {
        val file = File(shooting).takeIf { shooting.isNotEmpty() }
        shooting = ""
        if (done && file != null && file.length() > 0) take(listOf(shared(context, file))) else file?.parentFile?.deleteRecursively()
    }
    val photo = rememberLauncherForActivityResult(ActivityResultContracts.TakePicture()) { shot(it) }
    // Some cameras say that nothing was recorded although it was.
    val video = rememberLauncherForActivityResult(ActivityResultContracts.CaptureVideo()) { shot(true) }
    fun shoot(recording: Boolean) {
        try {
            val file = cameraFile(context, if (recording) "Video.mp4" else "Photo.jpg")
            shooting = file.path
            if (recording) video.launch(shared(context, file)) else photo.launch(shared(context, file))
        } catch (_: Exception) {
            shot(false)
            report("Couldn’t open the camera.")
        }
    }
    var recording by rememberSaveable { mutableStateOf(false) }
    // The phone opens its camera for this app only once this app may use the camera itself.
    val camera = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {
        if (it) shoot(recording) else report("To use the camera here, allow it for SZ Chat in your phone’s settings.")
    }
    fun openCamera(record: Boolean) {
        close()
        recording = record
        if (context.checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) shoot(record)
        else camera.launch(Manifest.permission.CAMERA)
    }
    fun openGallery() {
        close()
        val request = PickVisualMediaRequest(if (!videos) ActivityResultContracts.PickVisualMedia.ImageOnly
            else ActivityResultContracts.PickVisualMedia.ImageAndVideo)
        try { if (room > 1) several.launch(request) else one.launch(request) }
        catch (_: Exception) { report("Couldn’t open your photos.") }
    }
    if (!open) return

    LaunchedEffect(Unit) {
        // Asked by itself only once. After that the person has the button.
        if (allowed == PhotoAccess.NONE && !prefs.getBoolean("asked", false)) {
            prefs.edit { putBoolean("asked", true) }
            permission.launch(wanted)
        }
    }
    fun allow() {
        if (allowed == PhotoAccess.SOME || activity == null || wanted.any(activity::shouldShowRequestPermissionRationale)) permission.launch(wanted)
        else runCatching {
            context.startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", context.packageName, null)))
        }
    }
    val shots by produceState<List<Shot>?>(null, allowed, looked) {
        value = if (allowed == PhotoAccess.NONE) emptyList() else withContext(Dispatchers.IO) {
            runCatching { latest(context, videos) }.getOrDefault(emptyList())
        }
    }
    // “Files” then opens SZ Files, which only has what is on this phone.
    val elsewhere = remember(looked) { files != null && hasSzFiles(context) }
    var picked by remember { mutableStateOf(emptyList<Uri>()) }
    LaunchedEffect(shots) { shots?.let { all -> val there = all.mapTo(HashSet()) { it.uri }; picked = picked.filter { it in there } } }
    val colors = MaterialTheme.colorScheme
    ModalBottomSheet(onDismissRequest = close, sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = colors.surface, dragHandle = null) {
        Column(Modifier.fillMaxWidth().fillMaxHeight(if (allowed == PhotoAccess.NONE) .42f else .78f)) {
            LazyVerticalGrid(GridCells.Adaptive(112.dp), Modifier.weight(1f).fillMaxWidth(),
                contentPadding = PaddingValues(6.dp), horizontalArrangement = Arrangement.spacedBy(4.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                if (allowed != PhotoAccess.ALL) item(span = { GridItemSpan(maxLineSpan) }) {
                    Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = if (allowed == PhotoAccess.NONE) 28.dp else 6.dp),
                        horizontalAlignment = Alignment.CenterHorizontally) {
                        Text(if (allowed == PhotoAccess.NONE) "See your latest photos here when you allow SZ Chat to show them." else
                            "Only the photos you allowed are shown.", textAlign = TextAlign.Center, color = colors.onSurfaceVariant)
                        TextButton(::allow) { Text(if (allowed == PhotoAccess.NONE) "Show my photos" else "Allow more photos") }
                    }
                }
                if (allowed == PhotoAccess.ALL && shots?.isEmpty() == true) item(span = { GridItemSpan(maxLineSpan) }) {
                    Text("No photos on this phone yet.", Modifier.fillMaxWidth().padding(vertical = 40.dp), textAlign = TextAlign.Center,
                        color = colors.onSurfaceVariant)
                }
                items(shots.orEmpty(), key = { it.uri.toString() }) { shot ->
                    val place = picked.indexOf(shot.uri)
                    ShotTile(shot, place) {
                        picked = when {
                            place >= 0 -> picked - shot.uri
                            room == 1 -> listOf(shot.uri)
                            picked.size < room -> picked + shot.uri
                            else -> picked
                        }
                    }
                }
            }
            HorizontalDivider(thickness = .5.dp, color = colors.outlineVariant)
            if (note.isNotBlank()) Text(note, Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, top = 10.dp),
                fontSize = 13.sp, lineHeight = 17.sp, textAlign = TextAlign.Center, color = colors.onSurfaceVariant)
            if (picked.isEmpty()) Row(Modifier.fillMaxWidth().padding(top = 10.dp, bottom = if (elsewhere) 0.dp else 10.dp), Arrangement.SpaceEvenly) {
                Source(R.drawable.msg_photos, "Gallery", ::openGallery)
                Source(R.drawable.msg_camera, "Camera") { openCamera(false) }
                if (videos) Source(R.drawable.msg_videocall, "Video") { openCamera(true) }
                if (files != null) Source(R.drawable.msg_sendfile, "Files") { close(); chooser.open() }
            }
            if (picked.isEmpty() && elsewhere) TextButton({ close(); chooser.elsewhere() }, Modifier.align(Alignment.CenterHorizontally)) {
                Text("Files from Drive or another app")
            }
            if (picked.isNotEmpty()) Row(Modifier.fillMaxWidth().heightIn(min = 84.dp).padding(horizontal = 16.dp), verticalAlignment = Alignment.CenterVertically) {
                TextButton({ picked = emptyList() }) { Text("Clear") }
                Text(if (picked.size < room) "${picked.size} selected".asLabel() else "${picked.size} selected, no more fit".asLabel(),
                    Modifier.weight(1f).padding(horizontal = 8.dp), textAlign = TextAlign.Center, color = colors.onSurfaceVariant)
                Button({ close(); take(picked) }) { Text("Next") }
            }
        }
    }
}

@Composable
private fun ShotTile(shot: Shot, place: Int, toggle: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    val picture = rememberSmall(shot.uri)
    val chosen = place >= 0
    val said = shot.seconds?.let { "Video, ${length(it)}" } ?: "Photo"
    Box(Modifier.aspectRatio(1f).clip(RoundedCornerShape(6.dp)).background(colors.surfaceContainerHighest)
        .toggleable(chosen, role = Role.Checkbox) { toggle() }.semantics { contentDescription = said }) {
        if (picture != null) Image(picture, null, Modifier.fillMaxSize().scale(if (chosen) .86f else 1f).clip(RoundedCornerShape(6.dp)), ContentScale.Crop)
        shot.seconds?.let {
            Text(length(it).asLabel(), Modifier.align(Alignment.BottomStart).padding(5.dp).background(Color.Black.copy(alpha = .5f), CircleShape)
                .padding(horizontal = 7.dp, vertical = 1.dp), color = Color.White, fontSize = 12.sp)
        }
        Box(Modifier.align(Alignment.TopEnd).padding(5.dp).size(24.dp)
            .background(if (chosen) colors.primary else Color.Black.copy(alpha = .2f), CircleShape)
            .border(1.5.dp, Color.White, CircleShape), Alignment.Center) {
            if (chosen) Text("${place + 1}".asLabel(), color = Color.White, fontSize = 13.sp, lineHeight = 13.sp, fontWeight = FontWeight.SemiBold)
        }
    }
}

@Composable
private fun Source(icon: Int, label: String, act: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    Column(Modifier.width(80.dp).clip(RoundedCornerShape(12.dp)).clickable(role = Role.Button, onClick = act).padding(vertical = 4.dp),
        horizontalAlignment = Alignment.CenterHorizontally) {
        Box(Modifier.size(46.dp).background(colors.primary, CircleShape), Alignment.Center) {
            Icon(painterResource(icon), null, Modifier.size(24.dp), tint = colors.onPrimary)
        }
        Text(label, Modifier.padding(top = 4.dp), fontSize = 13.sp, color = colors.onSurfaceVariant)
    }
}
