package org.telegram.friends

import android.content.ContentProvider
import android.content.ContentValues
import android.content.Context
import android.database.MatrixCursor
import android.net.Uri
import android.os.ParcelFileDescriptor
import android.provider.OpenableColumns
import android.webkit.MimeTypeMap
import org.json.JSONObject
import java.io.File
import java.io.FileNotFoundException
import java.util.UUID

/** Where files of chats are: those that came, those sent from here, the person's stickers, and a channel's. Never anything else of the account. */
private val chatFolders = listOf("received", "Outgoing", "stickers", "feedback/in", "feedback/out", "feedback/posts")

/** The file at [path], if it is one of a chat. */
internal fun fileOfChats(context: Context, path: String): File {
    val home = File(context.noBackupFilesDir, "Friends")
    val file = File(path).canonicalFile
    require(chatFolders.any { file.toPath().startsWith(File(home, it).canonicalFile.toPath()) }) { "Not a file of a chat" }
    if (!file.isFile) throw FileNotFoundException("The file is gone")
    return file
}

internal fun fileType(name: String): String? = when (val end = name.substringAfterLast('.', "").lowercase()) {
    "" -> null
    "md" -> "text/markdown"
    else -> MimeTypeMap.getSingleton().getMimeTypeFromExtension(end)
}

/**
 * Lets another app read one file that the person opened with it or shared, without a copy. Each time gets an address that nobody
 * can guess and that is good for a day. It never says where the file is.
 */
class ChatFileProvider : ContentProvider() {
    override fun onCreate() = true

    private class Given(val file: File, val name: String)

    private fun given(uri: Uri): Given {
        val token = uri.pathSegments.firstOrNull().orEmpty()
        if (!token.matches(Regex("[0-9a-f-]{36}"))) throw FileNotFoundException()
        val note = File(notes(context!!), token)
        if (!note.isFile || old(note)) throw FileNotFoundException()
        val said = JSONObject(note.readText())
        return Given(fileOfChats(context!!, said.getString("path")), said.getString("name"))
    }

    override fun openFile(uri: Uri, mode: String): ParcelFileDescriptor {
        if (mode != "r") throw SecurityException("This file can only be read")
        return try { ParcelFileDescriptor.open(given(uri).file, ParcelFileDescriptor.MODE_READ_ONLY) }
            catch (failure: FileNotFoundException) { throw failure }
            catch (_: Exception) { throw FileNotFoundException() }
    }

    override fun query(uri: Uri, projection: Array<out String>?, selection: String?, args: Array<out String>?, sort: String?): MatrixCursor {
        val known = setOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE)
        val columns = projection?.filter { it in known } ?: known.toList()
        return MatrixCursor(columns.toTypedArray(), 1).apply {
            val found = runCatching { given(uri) }.getOrNull() ?: return@apply
            addRow(columns.map<String, Any> { if (it == OpenableColumns.SIZE) found.file.length() else found.name })
        }
    }

    override fun getType(uri: Uri) = fileType(uri.lastPathSegment.orEmpty()) ?: "application/octet-stream"
    override fun insert(uri: Uri, values: ContentValues?): Uri = throw UnsupportedOperationException()
    override fun update(uri: Uri, values: ContentValues?, selection: String?, args: Array<out String>?) = throw UnsupportedOperationException()
    override fun delete(uri: Uri, selection: String?, args: Array<out String>?) = throw UnsupportedOperationException()

    companion object {
        private fun notes(context: Context) = File(context.noBackupFilesDir, "OpenedFiles")
        private fun old(note: File) = System.currentTimeMillis() - note.lastModified() !in 0..24 * 3600 * 1000L

        /** An address for this one file, for whoever the person gives it to. */
        internal fun address(context: Context, path: String, name: String): Uri {
            val file = fileOfChats(context, path)
            val notes = notes(context).apply { mkdirs() }
            notes.listFiles()?.filter(::old)?.forEach { it.delete() }
            val token = UUID.randomUUID().toString()
            File(notes, token).writeText(JSONObject().put("path", file.path).put("name", name).toString())
            return Uri.Builder().scheme("content").authority("${context.packageName}.files").appendPath(token).appendPath(name).build()
        }
    }
}
