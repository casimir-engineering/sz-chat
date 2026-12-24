package org.telegram.friends

import android.content.ClipData
import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.os.Environment
import android.provider.MediaStore
import android.webkit.MimeTypeMap
import androidx.core.content.FileProvider
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.io.File
import java.util.UUID

private fun pictureType(file: File) =
    MimeTypeMap.getSingleton().getMimeTypeFromExtension(file.extension.lowercase())?.takeIf { it.startsWith("image/") } ?: "image/*"

/** Puts a copy among the phone's pictures, at the person's request. */
internal suspend fun savePicture(context: Context, file: File) = withContext(Dispatchers.IO) {
    val store = context.contentResolver
    val item = checkNotNull(store.insert(MediaStore.Images.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY), ContentValues().apply {
        put(MediaStore.Images.Media.DISPLAY_NAME, file.name)
        put(MediaStore.Images.Media.MIME_TYPE, pictureType(file))
        put(MediaStore.Images.Media.RELATIVE_PATH, Environment.DIRECTORY_PICTURES + "/SZ Chat")
        put(MediaStore.Images.Media.IS_PENDING, 1)
    }))
    try {
        checkNotNull(store.openOutputStream(item)).use { out -> file.inputStream().use { it.copyTo(out) } }
        check(store.update(item, ContentValues().apply { put(MediaStore.Images.Media.IS_PENDING, 0) }, null, null) == 1)
    } catch (failure: Throwable) {
        runCatching { store.delete(item, null, null) }
        throw failure
    }
}

/** Gives a copy to the app that the person picks. The original stays private. */
internal suspend fun sharePicture(context: Context, file: File) {
    val uri = withContext(Dispatchers.IO) {
        val root = File(context.cacheDir, "szfriends-share")
        // Copies from earlier days go. A recent one may still be open in another app.
        root.listFiles()?.forEach { if (System.currentTimeMillis() - it.lastModified() > 24 * 3600 * 1000L) it.deleteRecursively() }
        val copy = File(File(root, UUID.randomUUID().toString()).apply { check(mkdirs()) }, file.name)
        file.copyTo(copy)
        FileProvider.getUriForFile(context, "${context.packageName}.szfriends.share", copy)
    }
    val send = Intent(Intent.ACTION_SEND).setType(pictureType(file)).putExtra(Intent.EXTRA_STREAM, uri)
        .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
    send.clipData = ClipData.newRawUri(null, uri)
    context.startActivity(Intent.createChooser(send, null).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
}
