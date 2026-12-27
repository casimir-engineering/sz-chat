package org.telegram.friends

import android.system.Os
import android.system.OsConstants
import app.shenzhen.friends.plugin.FriendsHost
import java.io.File
import java.io.FileOutputStream
import java.util.UUID

/**
 * The app's own copies of what was chosen for a message. Only a folder made by [place] is ever tidied, at the start of the
 * app, and never one that a draft or a waiting message still uses. Of a sent message, exactly the files that were
 * handed over stay: the chat shows them from there, and "Try again" sends them again.
 */
internal object OwnCopies {
    /** Nothing in it was sent. */
    private const val NEW = ".new"
    /** Sent perhaps, so all of it stays. One for each time it is sent. */
    private const val GOING = ".going-"
    /** Sent. The files to keep, one in each line. */
    private const val SENT = ".sent"
    private const val DAY = 24 * 3600_000L
    private val names = Regex("[0-9a-f]{32}")

    fun place(): File = FriendsHost.newOutgoingFolder().also { File(it, NEW).createNewFile() }

    /** For a changed [photo]: tidied like the one it comes from. */
    fun placeFor(photo: File): File = if (folderOf(photo)?.let { File(it, NEW).isFile } == true) place() else FriendsHost.newOutgoingFolder()

    private fun folderOf(file: File) = file.parentFile?.parentFile?.takeIf { it.parentFile?.name == "Outgoing" && names.matches(it.name) }

    /** Just before [files] are sent. The answer, one mark in each folder, is for [sent]. */
    fun sending(files: List<File>): List<File> = files.mapNotNull(::folderOf).distinct().mapNotNull { folder ->
        val going = File(folder, GOING + UUID.randomUUID())
        val unused = File(folder, NEW)
        val sent = File(folder, SENT)
        val marked = when {
            unused.isFile -> unused.renameTo(going)
            sent.isFile || isGoing(folder) -> runCatching { going.createNewFile() }.getOrDefault(false)
            else -> return@mapNotNull null
        }
        // Without its mark the folder is never tidied again.
        if (!marked) { unused.delete(); sent.delete() }
        // On the disk before the message is, also if the phone loses power now.
        runCatching {
            val open = Os.open(folder.path, OsConstants.O_RDONLY, 0)
            try { Os.fsync(open) } finally { Os.close(open) }
        }
        going.takeIf { marked }
    }

    private fun isGoing(folder: File) = folder.list()?.any { it.startsWith(GOING) } != false

    /** The message is out with [given]. */
    fun sent(marks: List<File>, given: List<File>) {
        for (going in marks) {
            val folder = going.parentFile ?: continue
            val kept = given.filter { folderOf(it) == folder }.map { it.toRelativeString(folder) }
            if (kept.isEmpty()) continue
            FileOutputStream(File(folder, SENT), true).use { list ->
                list.write(kept.joinToString("") { it + "\n" }.toByteArray())
                list.fd.sync()
            }
            going.delete()
        }
    }

    /** Once the drafts are known. [drafts]: all of them. */
    fun sweep(home: File, drafts: Collection<Draft>) {
        val used = drafts.flatMap { it.pending + it }.flatMap(Draft::files).mapNotNull { folderOf(it)?.name }.toSet()
        for (folder in File(home, "Friends/Outgoing").listFiles().orEmpty()) {
            if (!names.matches(folder.name) || folder.name in used) continue
            val unused = File(folder, NEW)
            val sent = File(folder, SENT)
            if (unused.isFile) {
                if (System.currentTimeMillis() - unused.lastModified() > DAY) folder.deleteRecursively()
            } else if (sent.isFile && !isGoing(folder)) {
                val list = sent.readText()
                if (!list.endsWith("\n")) continue
                val kept = list.lines().toSet()
                for (file in folder.walkBottomUp()) {
                    // Of the folders only empty ones can be deleted.
                    if (file != folder && file != sent && (file.isDirectory || file.toRelativeString(folder) !in kept)) file.delete()
                }
                sent.delete()
            }
        }
    }
}
