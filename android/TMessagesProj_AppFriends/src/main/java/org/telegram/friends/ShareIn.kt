package org.telegram.friends

import android.annotation.SuppressLint
import android.content.Context
import android.content.Intent
import android.content.SharedPreferences
import android.net.Uri
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.IntentCompat
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import app.shenzhen.friends.plugin.FriendsHost
import org.json.JSONObject
import java.io.File

/** As many files as one message takes. */
private const val MOST = 20

/** What another app shared with this one: words, files or both. */
internal class SharedIn(val text: String, uris: List<Uri>) {
    private val uris = uris.distinct()

    /** Null while they are being read. */
    var files by mutableStateOf<List<File>?>(if (this.uris.isEmpty()) emptyList() else null)
        private set
    var note by mutableStateOf<String?>(null)
        private set
    private var taken = false
    private var over = false

    private fun read(context: Context) = work.launch {
        val some = uris.take(MOST)
        val found = try {
            withContext(Dispatchers.IO) { keep(context, some) }
        } catch (none: NoRoom) {
            note = none.message
            emptyList()
        }
        if (over) return@launch forget(found)
        if (note == null) note = when {
            found.size < some.size -> unread(some.size - found.size, some.size)
            some.size < uris.size -> "Only the first $MOST of ${uris.size} files are here. Share the others separately."
            else -> null
        }
        files = found
    }

    /** They go into a chat's writing field, which looks after them from here on. False if they already did: they go to one chat, once. */
    fun take(): Boolean {
        if (taken) return false
        taken = true
        // Before the draft is saved, so that the next start never finds them both there and here.
        files?.let(Waiting::done)
        return true
    }

    /** Nobody is going to send them. */
    fun drop() {
        over = true
        if (!taken) files?.let(::forget)
    }

    companion object {
        private val work = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
        val arrived = MutableStateFlow<SharedIn?>(null)

        fun open(context: Context, intent: Intent?) {
            Waiting.open(context)
            if (intent == null || intent.action != Intent.ACTION_SEND && intent.action != Intent.ACTION_SEND_MULTIPLE ||
                intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY != 0) return
            // The other app wrote this, and it can hold anything.
            val given = runCatching {
                val uris = if (intent.action == Intent.ACTION_SEND) listOfNotNull(IntentCompat.getParcelableExtra(intent, Intent.EXTRA_STREAM, Uri::class.java))
                    else IntentCompat.getParcelableArrayListExtra(intent, Intent.EXTRA_STREAM, Uri::class.java).orEmpty().filterNotNull()
                val words = intent.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString().orEmpty().replace("\u0000", "").trim()
                val about = intent.getStringExtra(Intent.EXTRA_SUBJECT).orEmpty().replace("\u0000", "").trim()
                // A link says more with the title of its page.
                val link = words.startsWith("http://") || words.startsWith("https://")
                SharedIn(if (about.isNotEmpty() && (link || words.isEmpty() && uris.isEmpty())) listOf(about, words).filter(String::isNotEmpty).joinToString("\n") else words, uris)
            }.getOrNull() ?: return
            if (given.text.isEmpty() && given.uris.isEmpty()) return
            // Read at once: the right to read them ends with this screen.
            if (given.uris.isNotEmpty()) given.read(context.applicationContext)
            arrived.value?.drop()
            arrived.value = given
        }

        private fun forget(files: List<File>) {
            work.launch(Dispatchers.IO) {
                files.forEach { it.delete(); it.parentFile?.delete(); it.parentFile?.parentFile?.delete() }
                Waiting.done(files)
            }
        }

        /** Photos and videos without the place where they were taken, as from the gallery. All in the order they came in. */
        private fun keep(context: Context, uris: List<Uri>): List<File> {
            val made = mutableListOf<File>()
            try { return copies(context, uris) { made += it } } catch (none: NoRoom) { forget(made); throw none }
        }

        private fun copies(context: Context, uris: List<Uri>, made: (List<File>) -> Unit): List<File> {
            val seen = uris.filter { uri ->
                fromElsewhere(context, uri) && runCatching { context.contentResolver.getType(uri) }.getOrNull().orEmpty().let {
                    // Drawings and the files of picture editors go as they are.
                    it.startsWith("image/") && it != "image/svg+xml" && !it.startsWith("image/vnd.") || it.startsWith("video/")
                }
            }
            fun photos(some: List<Uri>) = try { keepPictures(context, GivenPictures(some, Unit), Waiting.place()).also(made) } catch (failure: Exception) {
                if (full(failure)) throw NoRoom()
                null
            }
            // One that can't be read doesn't take the others with it.
            val together = if (seen.isEmpty()) null else photos(seen)
            return uris.mapNotNull { uri ->
                val at = seen.indexOf(uri)
                if (at < 0) keepFiles(context, listOf(uri), Waiting.place()).also(made).firstOrNull() else if (together != null) together[at] else photos(listOf(uri))?.firstOrNull()
            }
        }
    }
}

/**
 * The folders of copies for which no chat is chosen yet. If Android ends the app meanwhile, the next start deletes them. No
 * others: also a photo that was sent long ago is shown from a folder beside them.
 */
internal object Waiting {
    private var saved: SharedPreferences? = null
    private val now = mutableSetOf<String>()
    private var swept = false

    @Synchronized fun open(context: Context) {
        if (saved == null) saved = context.applicationContext.getSharedPreferences("shared_in", Context.MODE_PRIVATE)
    }

    private fun names() = saved?.getStringSet("waiting", null).orEmpty()

    @SuppressLint("ApplySharedPref") // It has to be there before the copies are, and gone before a draft has them.
    private fun keep(names: Set<String>) { saved?.edit()?.putStringSet("waiting", names)?.commit() }

    /** A new folder for copies. */
    @Synchronized fun place(): File = FriendsHost.newOutgoingFolder().also { now += it.name; keep(names() + it.name) }

    /** These are in a writing field, or deleted. */
    @Synchronized fun done(files: List<File>) {
        val gone = files.mapNotNull { it.parentFile?.parentFile?.name }.toSet()
        if (gone.isNotEmpty()) keep(names() - gone)
    }

    /** Once, when the drafts are known. */
    @Synchronized fun sweep(context: Context, drafts: Collection<Draft>) {
        open(context)
        if (swept) return
        swept = true
        val used = drafts.flatMap { it.pending + it }.flatMap(Draft::files).mapNotNull { it.parentFile?.parentFile?.name }.toSet()
        val left = names() - now
        if (left.isEmpty()) return
        for (name in left - used) if (name.matches(Regex("[0-9a-f]{32}"))) File(context.noBackupFilesDir, "Friends/Outgoing/$name").deleteRecursively()
        keep(names() - left)
    }
}

/** The chats that can take these files, or any text without them. */
internal fun takers(list: JSONObject?, groups: JSONObject?, files: List<File>, search: String = ""): List<JSONObject> {
    val taking = groups?.entries("groups").orEmpty().filter { groupTakes(it, files) }.map { it.string("group_id") }.toSet()
    val open = inboxWithGroups(JSONObject(), groups)?.entries("rows").orEmpty().filter {
        it.string("kind") == "group" && it.string("group_id") in taking && it.string("group_state") == "active" &&
            found(search, it.string("title"))
    }
    val direct = forwardRecipients(list, search, files.isNotEmpty()).filter { takesFiles(it.string("conversation_id"), files) }
    return newestFirst(open + direct, emptyList())
}

/** Puts what was shared behind what is already in the writing field. Null if there are too many files. */
internal fun Draft.with(given: SharedIn): Draft? {
    val all = files + given.files.orEmpty()
    if (all.size > MOST) return null
    val words = if (body.isBlank()) given.text else if (given.text.isEmpty()) body else body.trimEnd() + "\n" + given.text
    return withBody(words).withFiles(all)
}

/** Asks for the chat. Nothing is sent: it waits in that chat's writing field. Whoever shows this drops [given] at the end. */
@Composable
internal fun ShareTo(given: SharedIn, library: ChatLibrary, back: () -> Unit, open: (JSONObject) -> Unit) {
    val chats = shownChats()
    val groups = LocalGroups.current
    val files = given.files
    var query by remember { mutableStateOf("") }
    var failure by remember { mutableStateOf<String?>(null) }
    val colors = MaterialTheme.colorScheme
    // The chat that was open before keeps its writing field until it has slid away.
    var settled by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) { delay(350); settled = true }
    Column(Modifier.fillMaxSize()) {
        Header("Send to", back = back)
        if (files == null || chats == null) {
            // Most are read before anybody could see a sign of it.
            var slow by remember { mutableStateOf(false) }
            LaunchedEffect(Unit) { delay(400); slow = true }
            if (slow) Box(Modifier.fillMaxSize(), Alignment.Center) { CircularProgressIndicator() }
            return@Column
        }
        (failure ?: given.note)?.let { Text(it, Modifier.fillMaxWidth().padding(horizontal = Sizes.rowSide, vertical = 10.dp), color = colors.error) }
        if (files.isEmpty() && given.text.isEmpty()) return@Column
        val all = remember(chats, groups, files) { takers(chats, groups, files) }
        val shown = remember(all, query) { all.filter { found(query, it.string("title")) } }
        ListSearch(query, all.size, Modifier.padding(horizontal = 12.dp, vertical = 8.dp), "Search chats") { query = it }
        if (shown.isEmpty()) if (query.isBlank()) Text("No chat can take this now.", Modifier.padding(horizontal = Sizes.rowSide, vertical = 12.dp), color = colors.onSurfaceVariant)
            else NothingFound(Modifier.padding(horizontal = Sizes.rowSide))
        LazyColumn(Modifier.fillMaxSize()) {
            items(shown, key = { it.string("conversation_id") }) { row ->
                Row(Modifier.fillMaxWidth().clickable(enabled = library.loaded && settled) {
                    val id = row.string("conversation_id")
                    val next = (library.state.drafts[id] ?: Draft()).with(given)
                    if (next == null) failure = "This chat still has files that aren’t sent. Send or remove them first."
                    else if (given.take()) {
                        library.update(library.state.edit(id, next))
                        open(row)
                    }
                }.padding(horizontal = Sizes.rowSide, vertical = 9.dp), verticalAlignment = Alignment.CenterVertically) {
                    ChatAvatar(row, 48.dp)
                    Text(row.string("title"), Modifier.padding(start = 14.dp), fontSize = 16.sp, fontWeight = FontWeight.Medium,
                        maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
            }
        }
    }
}
