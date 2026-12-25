package org.telegram.friends

import android.content.ContentValues
import android.content.Context
import android.os.Environment
import android.provider.MediaStore
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.io.File

/** Puts a copy where the phone keeps such files, at the person's request: photos and videos with the others, the rest in Downloads. */
internal suspend fun saveFile(context: Context, file: File, name: String) = withContext(Dispatchers.IO) {
    val type = fileType(name)
    val (collection, folder) = when {
        type?.startsWith("image/") == true -> MediaStore.Images.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY) to Environment.DIRECTORY_PICTURES + "/SZ Chat"
        type?.startsWith("video/") == true -> MediaStore.Video.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY) to Environment.DIRECTORY_MOVIES + "/SZ Chat"
        else -> MediaStore.Downloads.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY) to Environment.DIRECTORY_DOWNLOADS
    }
    val store = context.contentResolver
    val item = checkNotNull(store.insert(collection, ContentValues().apply {
        put(MediaStore.MediaColumns.DISPLAY_NAME, name)
        if (type != null) put(MediaStore.MediaColumns.MIME_TYPE, type)
        put(MediaStore.MediaColumns.RELATIVE_PATH, folder)
        put(MediaStore.MediaColumns.IS_PENDING, 1)
    }))
    try {
        checkNotNull(store.openOutputStream(item)).use { out -> file.inputStream().use { it.copyTo(out, 1 shl 18) } }
        check(store.update(item, ContentValues().apply { put(MediaStore.MediaColumns.IS_PENDING, 0) }, null, null) == 1)
    } catch (failure: Throwable) {
        runCatching { store.delete(item, null, null) }
        throw failure
    }
}
