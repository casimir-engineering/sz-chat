package org.telegram.friends

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.ClipData
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.DocumentsContract
import android.widget.Toast
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextOverflow
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.job
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.io.File
import java.io.FileNotFoundException

// Saving a long video goes on when the chat is closed.
private val saving = CoroutineScope(SupervisorJob() + Dispatchers.Main)

private const val UNKNOWN = "application/octet-stream"

internal val LocalGalleryRouteActive = staticCompositionLocalOf<() -> Boolean> { { true } }

/** A file of a chat, with the name that it has there. [path]: as the library gave it. */
internal class ChatFile(val file: File, val name: String, val path: String = file.path) {
    val type = fileType(name)
    val inApp get() = file.extension.lowercase() in privateFormats
    val seen get() = file.extension.lowercase() in pictureForms + videoForms
}

/** Whether the file of a message is on this phone. */
internal fun hasFile(item: JSONObject) = item.string("kind") == "transfer" && item.optJSONObject("file")?.string("path").orEmpty().isNotBlank()

/** Opens, saves and shares the files of messages. It shows what it needs by itself, over the screen that it is in. */
@Composable
internal fun rememberFileActions(forward: ((Forwarded) -> Unit)? = null, failed: (String) -> Unit): FileActions {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    // Survives that Android ends the app while the person picks a place.
    val placing = rememberSaveable { mutableStateOf<String?>(null) }
    val files = remember(context) { FileActions(context, scope, placing) }
    files.failed = failed
    files.forward = forward
    files.galleryRouteActive = LocalGalleryRouteActive.current
    val galleryActive = files.galleryRouteActive()
    LaunchedEffect(files, galleryActive) { if (!galleryActive) files.cancelGalleryOpen() }
    val place = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) { answer ->
        files.placed(answer.data?.data.takeIf { answer.resultCode == Activity.RESULT_OK })
    }
    files.pick = { place.launch(it) }
    files.Shown()
    return files
}

internal class FileActions(private val context: Context, private val scope: CoroutineScope, private val placing: MutableState<String?>) {
    var failed: (String) -> Unit = {}
    var forward: ((Forwarded) -> Unit)? = null
    var galleryRouteActive: () -> Boolean = { true }
    var pick: (Intent) -> Unit = {}
    /** Makes a sticker of the picture of a message, where it can be one. */
    var sticker: (JSONObject) -> (() -> Unit)? = { null }
    private var shown by mutableStateOf<ChatFile?>(null)
    /** Photos and videos over the whole screen, each with its message, and the first one to show. */
    private data class Viewing(val pages: List<Pair<JSONObject, ViewerPage>>, val first: Int, val bubble: BubblePicture? = null)
    private var viewing by mutableStateOf<Viewing?>(null)
    private var openingGallery: Job? = null
    private var homeless by mutableStateOf<ChatFile?>(null)

    /** The file, if the library showed it in a chat. */
    private fun find(item: JSONObject, failed: (String) -> Unit = this.failed): ChatFile? {
        val path = item.optJSONObject("file")?.string("path").orEmpty()
        if (!hasFile(item) || !FriendsHost.wasOffered(path)) {
            failed("Open the chat again to use this file.")
            return null
        }
        return try {
            val file = fileOfChats(context, path)
            // A channel's photos come without the name they had.
            val name = item.optJSONObject("file")?.string("name").orEmpty()
                .ifBlank { if (file.path.contains("/feedback/")) "Photo.${file.extension}" else file.name }
            ChatFile(file, name, path)
        } catch (_: FileNotFoundException) {
            failed("This file is no longer on this phone.")
            null
        } catch (_: Exception) {
            failed("This file can’t be opened.")
            null
        }
    }

    fun cancelGalleryOpen() { openingGallery?.cancel() }

    /** As a tap on the message does. [among]: the messages of the chat, oldest first, for the next and previous photo. */
    fun open(item: JSONObject, among: List<JSONObject> = listOf(item), bubble: BubblePicture? = null) {
        if (!galleryRouteActive()) return
        cancelGalleryOpen()
        val connection = FriendsHost.connectionGeneration.value
        val profile = FriendsHost.listProfile.value
        fun sameSession() = connection == FriendsHost.connectionGeneration.value && profile == FriendsHost.listProfile.value
        val found = find(item) ?: return
        if (!found.seen) return if (found.inApp) shown = found else elsewhere(found)

        openingGallery = scope.launch {
            try {
                val (gallery, unavailable) = withContext(Dispatchers.IO) {
                    fun small(message: JSONObject) = messagePicture(message)?.takeIf { it.path.isNotBlank() }
                    val key = item.string("item_id")
                    val selected = item to ViewerPage(found.file, found.name, small(item))
                    val pages = among.mapNotNull { message ->
                        ensureActive()
                        if (message.string("item_id") == key) selected
                        else if (!hasFile(message) || isVoice(message) || isSticker(message)) null
                        else find(message) { }?.takeIf(ChatFile::seen)?.let { neighbor ->
                            message to ViewerPage(neighbor.file, neighbor.name, loadSmall = {
                                val picture = withContext(Dispatchers.IO) {
                                    if (!sameSession() || find(message) { }?.file != neighbor.file) null
                                    else small(message)?.takeIf { find(message) { }?.file == neighbor.file }
                                }
                                picture?.takeIf { galleryRouteActive() && sameSession() && FriendsHost.wasOffered(neighbor.path) }
                            })
                        }
                    }
                    var unavailable: String? = null
                    val current = find(item) { unavailable = it }
                    if (current?.file != found.file) return@withContext null to (unavailable ?: "This file can’t be opened.")
                    val at = pages.indexOfFirst { it.first === item }
                    val gallery = if (at < 0) Viewing(listOf(selected), 0, bubble) else Viewing(pages, at, bubble)
                    gallery to null
                }
                if (!galleryRouteActive() || !sameSession()) return@launch
                if (gallery != null && FriendsHost.wasOffered(found.path)) viewing = gallery
                else failed(unavailable ?: "Open the chat again to use this file.")
            } finally {
                if (openingGallery === coroutineContext.job) openingGallery = null
            }
        }
    }

    /** What a tap on a message with a file does. Null: nothing, as for a sticker, or nothing of it can be shown yet. */
    fun tap(item: JSONObject, among: () -> List<JSONObject>): (() -> Unit)? {
        if (isSticker(item)) return null
        if (hasFile(item)) return { open(item, among()) }
        // The file isn't here, only the small picture that came with it.
        val small = messagePicture(item)?.path?.takeIf { it.isNotBlank() } ?: return null
        return {
            if (galleryRouteActive()) {
                cancelGalleryOpen()
                val file = runCatching { privateFile(small) }.getOrNull()
                if (file == null) failed("This picture is no longer on this phone.")
                else viewing = Viewing(listOf(item to ViewerPage(file, mediaName(item).ifBlank { file.name })), 0)
            }
        }
    }

    fun save(item: JSONObject) { find(item)?.let(::save) }
    fun share(item: JSONObject) { find(item)?.let(::share) }
    fun saveAs(item: JSONObject) {
        val found = find(item) ?: return
        placing.value = found.file.path
        try {
            pick(Intent(Intent.ACTION_CREATE_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType(found.type ?: UNKNOWN)
                .putExtra(Intent.EXTRA_TITLE, found.name))
        } catch (_: ActivityNotFoundException) {
            placing.value = null
            save(found)
        }
    }

    /** For the menu of a message. Empty while its file isn't here. */
    fun choices(item: JSONObject): List<MenuChoice> {
        if (!hasFile(item)) return emptyList()
        val name = item.optJSONObject("file")?.string("name").orEmpty()
        val type = fileType(name).orEmpty()
        val gallery = item.string("media") in setOf("photo", "video") || type.startsWith("image/") || type.startsWith("video/")
        val inApp = name.substringAfterLast('.', "").lowercase() in privateFormats + videoForms
        return listOfNotNull(
            MenuChoice("Open", if (inApp || item.string("media") in setOf("photo", "video")) R.drawable.msg_view_file else R.drawable.msg_openin) { open(item) }.takeIf { !isVoice(item) && !isSticker(item) },
            MenuChoice("Open in another app", R.drawable.msg_openin) { find(item)?.let(::elsewhere) }
                .takeIf { inApp && !isVoice(item) && !isSticker(item) },
            MenuChoice(if (gallery) "Save to photos" else "Save to Downloads", R.drawable.msg_download) { save(item) },
            MenuChoice("Save as…", R.drawable.msg_addfolder) { saveAs(item) }.takeIf { !gallery && !isVoice(item) },
            MenuChoice("Share", R.drawable.msg_shareout) { share(item) },
        )
    }

    private fun elsewhere(found: ChatFile) = hand("Couldn’t open this file. Try again.") {
        val uri = withContext(Dispatchers.IO) { ChatFileProvider.address(context, found.file.path, found.name) }
        // An app to install goes to Android's own installer, which asks first.
        val view = Intent(Intent.ACTION_VIEW).setDataAndType(uri, found.type ?: UNKNOWN).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        try { context.startActivity(if (found.type == null) anyApp(view) else view) }
        catch (_: ActivityNotFoundException) { homeless = found }
        catch (_: SecurityException) { homeless = found }
    }

    /** For a file of a kind that Android doesn't know. Google's services offer to open each of them as a ticket for the wallet, and then fail. */
    private fun anyApp(view: Intent): Intent {
        val able = context.packageManager.queryIntentActivities(view, 0).map { ComponentName(it.activityInfo.packageName, it.activityInfo.name) }
        val wallet = able.filter { it.packageName == "com.google.android.gms" }
        if (able.size == wallet.size) throw ActivityNotFoundException()
        return Intent.createChooser(view, null).putExtra(Intent.EXTRA_EXCLUDE_COMPONENTS, wallet.toTypedArray())
    }

    private fun share(found: ChatFile) = hand("Couldn’t share this file. Try again.") { shareFile(context, found.file, found.name) }

    private fun hand(failure: String, run: suspend () -> Unit) {
        scope.launch {
            try { run() }
            catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { failed(failure) }
        }
    }

    private fun save(found: ChatFile) {
        val gallery = found.type?.let { it.startsWith("image/") || it.startsWith("video/") } == true
        keep(found.file, if (gallery) "Saved to your photos" else "Saved to Downloads") { saveFile(it, found.file, found.name) }
    }

    /** What the person picked for [saveAs]. Null: nothing. */
    fun placed(uri: Uri?) {
        val path = placing.value ?: return
        placing.value = null
        if (uri == null) return
        keep(File(path), "Saved") { app ->
            try {
                withContext(Dispatchers.IO) {
                    val file = fileOfChats(app, path)
                    checkNotNull(app.contentResolver.openOutputStream(uri, "wt")).use { out -> file.inputStream().use { it.copyTo(out, 1 shl 18) } }
                }
            } catch (failure: Throwable) {
                runCatching { DocumentsContract.deleteDocument(app.contentResolver, uri) }
                throw failure
            }
        }
    }

    private fun keep(file: File, done: String, run: suspend (Context) -> Unit) {
        val app = context.applicationContext
        fun say(text: String) = Toast.makeText(app, text, Toast.LENGTH_SHORT).show()
        if (file.length() > 100L * 1024 * 1024) say("Saving…")
        saving.launch {
            say(try { run(app); done }
                catch (cancel: CancellationException) { throw cancel }
                catch (failure: Exception) { if (noSpace(failure)) "There isn’t enough space on this phone." else "Couldn’t save this file. Try again." })
        }
    }

    @Composable
    fun Shown() {
        shown?.let { found -> PrivatePreview(found.path, found.name, { shown = null; elsewhere(found) }) { shown = null } }
        viewing?.let { (pages, first, bubble) ->
            MediaViewer(pages.map { it.second }, first, forward = forward?.takeIf { pages.all { (item, _) -> hasFile(item) } }?.let { send -> { at ->
                forwarded(pages[at].first)?.let { viewing = null; send(it) }
            } }, elsewhere = { at -> pages[at].second.let { elsewhere(ChatFile(it.file, it.name)) } },
                sticker = { at -> pages[at].first.let(sticker) }, bubble = bubble) { viewing = null }
        }
        homeless?.let { found ->
            AlertDialog(onDismissRequest = { homeless = null },
                title = { Text(found.name, maxLines = 2, overflow = TextOverflow.Ellipsis) },
                text = { Text("No app on this phone can open this file.") },
                dismissButton = { TextButton({ homeless = null; save(found) }) { Text("Save to Downloads") } },
                confirmButton = { TextButton({ homeless = null; share(found) }) { Text("Share") } })
        }
    }
}

private fun noSpace(failure: Throwable): Boolean = generateSequence(failure) { it.cause }.any {
    it is android.system.ErrnoException && it.errno == android.system.OsConstants.ENOSPC || it.message?.contains("ENOSPC") == true
}

/** Gives a file of a chat to the app that the person picks. */
internal suspend fun shareFile(context: Context, file: File, name: String) {
    val uri = withContext(Dispatchers.IO) { ChatFileProvider.address(context, file.path, name) }
    val send = Intent(Intent.ACTION_SEND).setType(fileType(name) ?: UNKNOWN).putExtra(Intent.EXTRA_STREAM, uri)
        .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
    send.clipData = ClipData.newRawUri(null, uri)
    // To a chat it goes with Forward.
    val own = arrayOf(ComponentName(context, MainActivity::class.java))
    context.startActivity(Intent.createChooser(send, null).putExtra(Intent.EXTRA_EXCLUDE_COMPONENTS, own).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
}
