package org.telegram.friends

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.SystemClock
import android.provider.OpenableColumns
import android.system.ErrnoException
import android.system.OsConstants
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.platform.LocalContext
import app.shenzhen.friends.plugin.FriendsHost
import java.io.File
import java.io.InputStream

private const val SZ_FILES = "com.intuition.szfiles"

private fun chooser(several: Boolean, kinds: String = "*/*") = Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType(kinds)
    .putExtra(Intent.EXTRA_ALLOW_MULTIPLE, several)

/** Whether SZ Files is on this phone, in a version that other apps can choose files with. */
internal fun hasSzFiles(context: Context) =
    runCatching { chooser(true).setPackage(SZ_FILES).resolveActivity(context.packageManager) }.getOrNull()?.packageName == SZ_FILES

internal class FileChooser(val open: () -> Unit, val elsewhere: () -> Unit)

/**
 * Chooses files: [FileChooser.open] in SZ Files if it is there, [FileChooser.elsewhere] always in the phone's own chooser, which
 * also has Drive and the like. It has to stay in the composition, because the answer comes later.
 */
@Composable
internal fun rememberFileChooser(several: Boolean, failed: () -> Unit, kinds: String = "*/*", take: (List<Uri>) -> Unit): FileChooser {
    val context = LocalContext.current
    // When SZ Files was opened, or 0 for the phone's own chooser.
    var since by rememberSaveable { mutableLongStateOf(0) }
    var again by remember { mutableStateOf(false) }
    val launcher = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) { answer ->
        val data = answer.data
        if (answer.resultCode == Activity.RESULT_OK && data != null) {
            val clip = data.clipData
            val uris = (clip?.let { all -> (0 until all.itemCount).mapNotNull { all.getItemAt(it).uri } }.orEmpty() + listOfNotNull(data.data)).distinct()
            if (uris.isNotEmpty()) take(uris)
        } else if (since > 0 && SystemClock.elapsedRealtime() - since < 700) again = true // Nobody is that quick: it closed by itself.
        since = 0
    }
    fun elsewhere() {
        since = 0
        try { launcher.launch(chooser(several, kinds)) } catch (_: Exception) { failed() }
    }
    LaunchedEffect(again) { if (again) { again = false; elsewhere() } }
    return FileChooser({
        if (hasSzFiles(context)) {
            since = SystemClock.elapsedRealtime()
            try { launcher.launch(chooser(several, kinds).setPackage(SZ_FILES)) } catch (_: Exception) { elsewhere() }
        } else elsewhere()
    }, ::elsewhere)
}

/** What [uri] is called where it was chosen, as a name that a file here can have. */
internal fun givenName(context: Context, uri: Uri): String {
    val name = runCatching {
        context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { if (it.moveToFirst()) it.getString(0) else null }
    }.getOrNull() ?: uri.lastPathSegment.orEmpty().substringAfterLast('/')
    val plain = name.map { if (it in "/\\" || it.isISOControl()) '_' else it }.joinToString("").trim().trimStart('.')
    val end = plain.substringAfterLast('.', "").takeIf { it.length in 1..12 }?.let { ".$it" }.orEmpty()
    // A name can have 255 bytes. Only a longer one is shortened, by whole letters.
    var start = plain.removeSuffix(end).take(1000)
    while ((start + end).toByteArray().size > 200) start = start.substring(0, start.offsetByCodePoints(start.length, -1))
    return (start.trim() + end).ifBlank { "File" }
}

/** Whether another app gives [uri]. An address of this app's own files would be something that nobody chose. */
internal fun fromElsewhere(context: Context, uri: Uri): Boolean {
    // Android leaves out what stands before an @, which names a user of the phone.
    val owner = uri.authority.orEmpty().substringAfterLast('@')
    return uri.scheme == "content" && owner.isNotEmpty() && !owner.startsWith(context.packageName)
}

internal fun openGiven(context: Context, uri: Uri): InputStream {
    require(fromElsewhere(context, uri))
    return checkNotNull(context.contentResolver.openInputStream(uri))
}

/** Copies of the chosen [uris] in a folder of their own, under the names they have. What can’t be read is left out.
 * Throws [NoRoom] if the phone is full. */
internal fun keepFiles(context: Context, uris: List<Uri>, folder: File = FriendsHost.newOutgoingFolder()): List<File> {
    val files = uris.mapIndexedNotNull { index, uri ->
        val place = placeOfFile(folder, index).apply { mkdirs() }
        try {
            File(place, givenName(context, uri)).also { copy ->
                openGiven(context, uri).use { input -> copy.outputStream().use { input.copyTo(it, 64 * 1024) } }
            }
        } catch (failure: Exception) {
            place.deleteRecursively()
            if (full(failure)) { folder.deleteRecursively(); throw NoRoom() }
            null
        }
    }
    if (files.isEmpty()) folder.deleteRecursively()
    return files
}

internal class NoRoom : Exception("There isn’t enough space on this phone.")

internal fun full(failure: Exception) = generateSequence<Throwable>(failure) { it.cause }.take(5).any { (it as? ErrnoException)?.errno == OsConstants.ENOSPC }

internal fun unread(missing: Int, all: Int) = when {
    all == 1 -> "Couldn’t read this file."
    missing == all -> "Couldn’t read these files."
    else -> "$missing of $all files couldn’t be read."
}
