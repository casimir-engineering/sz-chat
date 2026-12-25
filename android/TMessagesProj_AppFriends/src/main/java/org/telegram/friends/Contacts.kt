package org.telegram.friends

import android.icu.text.AlphabeticIndex
import android.icu.text.Collator
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.conflate
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.util.Locale

/** Somebody to write to. [chat] is the conversation with them, [app] the linked app they are in, null for SZ Chat's own. */
internal data class Contact(val chat: String, val name: String, val avatar: JSONObject?, val app: PluginApp?)

/** One letter of the list and the people under it. */
internal data class Letter(val label: String, val people: List<Contact>)

/** Sorts names under letters: Chinese ones by how they are spoken, what begins with no letter at the end. */
internal object Alphabet {
    private val index by lazy {
        // Above its limit of 99 it leaves out letters, and their people stand under another one.
        AlphabeticIndex<Unit>(Locale.CHINA).setMaxLabelCount(1000).addLabels(Locale.getDefault())
            .addLabels(Locale("ru"), Locale("el")).buildImmutableIndex()
    }

    @Synchronized
    fun sort(people: List<Contact>): List<Letter> {
        val order = Collator.getInstance(Locale.CHINA)
        val buckets = people.groupBy { index.getBucketIndex(it.name.trim()) }
        val (letters, other) = buckets.toSortedMap().entries.partition {
            index.getBucket(it.key).labelType == AlphabeticIndex.Bucket.LabelType.NORMAL
        }
        fun sorted(some: List<Contact>) = some.sortedWith { a, b -> order.compare(a.name, b.name) }
        val rest = sorted(other.flatMap { it.value })
        return letters.map { Letter(index.getBucket(it.key).label, sorted(it.value)) } +
            if (rest.isEmpty()) emptyList() else listOf(Letter("#", rest))
    }
}

/** The person's friends, from the list of chats. */
internal fun friendContacts(list: JSONObject?): List<Contact> = dialogs(list, null).filter {
    val id = it.string("conversation_id")
    id != "you" && !isLinkedRef(id) && !isAppRequest(id) && it.string("kind") !in setOf("you", "group") &&
        // A file that waits doesn't matter. Whom one has only asked can't be written to yet.
        !it.optBoolean("blocked") && it.optJSONObject("waiting")?.string("kind") != "request" && it.string("request_direction") != "outgoing"
}.map { Contact(it.string("conversation_id"), it.string("title"), it.optJSONObject("avatar"), null) }

/** The people in the linked apps. */
internal class AppContacts {
    /** By app. An app that has not answered yet is missing. */
    var people by mutableStateOf<Map<String, List<Contact>>>(emptyMap())
        private set
    var failed by mutableStateOf(emptySet<String>())
        private set

    suspend fun load(app: PluginApp) {
        try {
            val found = mutableListOf<Contact>()
            var read = 0
            do {
                val page = FriendsHost.call("plugin_threads", JSONObject().put("app_id", app.id).put("offset", read))
                val rows = page.entries("threads")
                read += rows.size
                rows.filterNot { it.optBoolean("group") }.mapTo(found) { Contact(it.string("ref"), it.string("title"), null, app) }
            } while (page.optBoolean("more") && rows.isNotEmpty())
            // A chat that moved meanwhile can be on two pages.
            people = people + (app.id to found.distinctBy { it.chat })
            failed = failed - app.id
        } catch (_: TimeoutCancellationException) { failed = failed + app.id }
        catch (cancel: CancellationException) { throw cancel }
        catch (_: Exception) { failed = failed + app.id }
    }
}

/** [back] is null where the page is not opened from another one. [bottom]: what stands over its end. */
@Composable
internal fun Contacts(list: JSONObject?, ready: Boolean, plugins: PluginStore, back: (() -> Unit)?, addFriends: () -> Unit,
    newGroup: (() -> Unit)?, bottom: Dp = 0.dp, onSearching: (Boolean) -> Unit = {}, open: (Contact) -> Unit) {
    val apps = plugins.apps.filter { it.linked }
    val book = remember(plugins) { AppContacts() }
    val change = list?.opt("plugins_revision")
    LaunchedEffect(book, ready, apps.map { it.id }) {
        if (!ready) return@LaunchedEffect
        FriendsHost.list.map { it?.opt("plugins_revision") }.distinctUntilChanged().conflate().collect {
            do {
                for (app in apps) book.load(app)
                delay(2_000)
            } while (apps.any { it.id in book.failed })
        }
    }
    var tabId by rememberSaveable { mutableStateOf<String?>(null) }
    var query by rememberSaveable { mutableStateOf<String?>(null) }
    BackHandler(query != null) { query = null }
    val searching by rememberUpdatedState(onSearching)
    LaunchedEffect(query != null) { searching(query != null) }
    val rows = remember(list) { list?.entries("rows").orEmpty().associateBy { it.string("conversation_id") } }
    val own = ordinaryChats()
    val friends = remember(own) { own?.let(::friendContacts) }
    val tabs = listOf(null) + apps
    val tab = tabs.indexOfFirst { it?.id == tabId }.coerceAtLeast(0)
    val places = rememberSaveableStateHolder()
    fun peopleOf(app: PluginApp?) = if (app == null) friends else book.people[app.id]
    Column(Modifier.fillMaxSize()) {
        SearchBar(query, "Search contacts", { query = it?.take(120) }) {
            Header("Contacts", back = back) { TelegramButton(R.drawable.msg_search, "Search contacts") { query = "" } }
        }
        val words = query
        if (!words.isNullOrBlank()) {
            // The person's own friends come first, then the apps in the order of their tabs.
            val hits by produceState<List<Contact>?>(null, words, friends, book.people, apps.map { it.id }) {
                value = withContext(Dispatchers.Default) {
                    tabs.flatMap { app -> Alphabet.sort(peopleOf(app).orEmpty().filter { found(words, it.name) }).flatMap { it.people } }
                }
            }
            LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = bottom)) {
                if (hits?.isEmpty() == true) item { NothingFound(Modifier.padding(horizontal = 18.dp)) }
                itemsIndexed(hits.orEmpty(), key = { _, it -> it.chat }) { _, one ->
                    PersonRow(one, rows[one.chat], change, badge = true) { open(one) }
                }
            }
            return@Column
        }
        val pager = tabPages(tab, tabs.map { it?.id }) { place -> if (place in tabs.indices) tabId = tabs[place]?.id }
        if (apps.isNotEmpty()) PrimaryScrollableTabRow(tab, Modifier.keepClear(), edgePadding = 4.dp,
            containerColor = MaterialTheme.colorScheme.surface) {
            tabs.forEachIndexed { place, app ->
                val name = app?.name ?: "SZ Chat"
                val count = peopleOf(app)?.size
                Tab(tab == place, { tabId = app?.id }, selectedContentColor = nearbyInk(), text = {
                    Row(Modifier.widthIn(max = 200.dp).clearAndSetSemantics {
                        contentDescription = name + when (count) { null -> ""; 1 -> ", 1 person"; else -> ", $count people" }
                    }, verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        if (app != null) AppIcon(app.source, app.name, 20.dp, icon = app.icon)
                        Text(name, Modifier.weight(1f, fill = false), maxLines = 1, overflow = TextOverflow.Ellipsis)
                        if (count != null) Text(count.toString().asLabel(), color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                })
            }
        }
        HorizontalPager(pager, Modifier.weight(1f), key = { tabs.getOrNull(it)?.id ?: "own:$it" }, userScrollEnabled = tabs.size > 1) { place ->
            val app = tabs.getOrNull(place)
            places.SaveableStateProvider(app?.id ?: "own") {
                ContactList(peopleOf(app), rows, change, app != null && app.id in book.failed, bottom, open) {
                    if (app == null) {
                        ContactsAction(R.drawable.msg_addcontact, "Add friends", addFriends)
                        if (newGroup != null) ContactsAction(R.drawable.msg_groups_create, "New group", newGroup)
                    } else if (!peopleOf(app).isNullOrEmpty()) Text("People you have a chat with",
                        Modifier.padding(start = 16.dp, end = 32.dp, top = 12.dp, bottom = 6.dp),
                        color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 14.sp)
                }
            }
        }
    }
}

/** The people of one tab under their letters. [top] stands above them. */
@Composable
private fun ContactList(people: List<Contact>?, rows: Map<String, JSONObject>, change: Any?, failed: Boolean, bottom: Dp,
    open: (Contact) -> Unit, top: @Composable () -> Unit) {
    val letters by produceState<List<Letter>?>(null, people) {
        if (people != null) value = withContext(Dispatchers.Default) { Alphabet.sort(people) }
    }
    val state = rememberLazyListState()
    val scope = rememberCoroutineScope()
    val shown = letters
    if (shown == null) return Box(Modifier.fillMaxSize(), Alignment.Center) {
        if (failed) Text("Couldn’t load these contacts.", color = MaterialTheme.colorScheme.onSurfaceVariant)
        else CircularProgressIndicator()
    }
    val lines = remember(shown) { shown.flatMap { letter -> letter.people.mapIndexed { at, one -> one to letter.label.takeIf { at == 0 } } } }
    var touched by remember { mutableStateOf<String?>(null) }
    // Few people need no strip of letters.
    val strip = lines.size >= 20 && shown.size >= 4
    Box(Modifier.fillMaxSize()) {
        LazyColumn(Modifier.fillMaxSize(), state, PaddingValues(bottom = bottom + 24.dp)) {
            item(key = "top") { Column(Modifier.fillMaxWidth()) { top() } }
            if (lines.isEmpty()) item(key = "none") {
                Text("No contacts yet", Modifier.fillMaxWidth().padding(34.dp), textAlign = TextAlign.Center,
                    color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            itemsIndexed(lines, key = { _, (one) -> one.chat }) { _, (one, letter) ->
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Box(Modifier.width(44.dp).clearAndSetSemantics { }, Alignment.CenterEnd) {
                        if (letter != null) Text(letter.asLabel(), Modifier.width(28.dp), fontSize = 22.sp, fontWeight = FontWeight.Medium,
                            textAlign = TextAlign.Center, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                    PersonRow(one, rows[one.chat], change, badge = false, Modifier.padding(end = if (strip) 20.dp else 0.dp)) { open(one) }
                }
            }
        }
        if (strip) LetterStrip(shown.map { it.label }, Modifier.align(Alignment.CenterEnd).padding(bottom = bottom)) { at ->
            touched = at?.let { shown[it].label }
            if (at != null) scope.launch { state.scrollToItem(1 + shown.take(at).sumOf { it.people.size }) }
        }
        touched?.let {
            Box(Modifier.align(Alignment.Center).size(72.dp).background(MaterialTheme.colorScheme.primary, CircleShape), Alignment.Center) {
                Text(it.asLabel(), fontSize = 32.sp, fontWeight = FontWeight.Medium, color = MaterialTheme.colorScheme.onPrimary)
            }
        }
    }
}

/** The letters at the right edge: a finger on them moves the list. TalkBack has the search for that. */
@Composable
private fun LetterStrip(letters: List<String>, modifier: Modifier, touch: (Int?) -> Unit) {
    val current by rememberUpdatedState(touch)
    BoxWithConstraints(modifier.fillMaxHeight().padding(vertical = 8.dp).width(24.dp), Alignment.Center) {
        // Where they don't all fit, some are left out; the finger still finds them.
        val step = ((letters.size * 13 + maxHeight.value.toInt() - 1) / maxHeight.value.toInt().coerceAtLeast(1)).coerceAtLeast(1)
        val height = (maxHeight / letters.size).coerceAtMost(18.dp)
        Column(Modifier.fillMaxWidth().keepClear().clearAndSetSemantics { }.pointerInput(letters) {
            awaitEachGesture {
                val down = awaitFirstDown()
                down.consume()
                var last = -1
                fun at(y: Float) {
                    val place = (y / size.height * letters.size).toInt().coerceIn(letters.indices)
                    if (place != last) current(place)
                    last = place
                }
                at(down.position.y)
                try {
                    while (true) {
                        val change = awaitPointerEvent().changes.firstOrNull { it.id == down.id } ?: break
                        if (!change.pressed) break
                        at(change.position.y)
                        change.consume()
                    }
                } finally { current(null) }
            }
        }, horizontalAlignment = Alignment.CenterHorizontally) {
            letters.forEachIndexed { place, letter ->
                Box(Modifier.height(height).fillMaxWidth(), Alignment.Center) {
                    if (place % step == 0) Text(letter.asLabel(), fontSize = 11.sp, lineHeight = 12.sp, fontWeight = FontWeight.Medium,
                        maxLines = 1, color = MaterialTheme.colorScheme.primary)
                }
            }
        }
    }
}

/** [row] is their chat in the list, which has their picture too. An older chat is not in there: then their profile is asked. */
@Composable
private fun PersonRow(one: Contact, row: JSONObject?, change: Any?, badge: Boolean, modifier: Modifier = Modifier, open: () -> Unit) {
    val known = row?.optJSONObject("avatar") ?: one.avatar
    val asked by produceState<JSONObject?>(null, one.chat, change, known == null) {
        // A picture that is still on its way comes with a later change.
        if (known != null || value?.string("kind") == "image") return@produceState
        delay(120)
        try { value = FriendsHost.call("person", JSONObject().put("conversation_id", one.chat)).optJSONObject("avatar") }
        catch (_: TimeoutCancellationException) { }
        catch (cancel: CancellationException) { throw cancel }
        catch (_: Exception) { }
    }
    val face = remember(known, asked, one, badge) {
        JSONObject().put("avatar", known ?: asked ?: initialsAvatar(one.name)).apply {
            if (badge && one.app != null) put("app", JSONObject().put("source", one.app.source).put("name", one.app.name).put("icon", one.app.icon))
        }
    }
    Row(modifier.fillMaxWidth().clickable(onClick = open).height(58.dp).padding(start = 12.dp, end = 16.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(11.dp)) {
        ChatAvatar(face, 46.dp, badge)
        Text(one.name, Modifier.weight(1f), fontSize = 16.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

@Composable
private fun ContactsAction(icon: Int, label: String, action: () -> Unit) {
    Row(Modifier.fillMaxWidth().clickable(onClick = action).height(50.dp).padding(start = 21.dp, end = 16.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(20.dp)) {
        Icon(painterResource(icon), null, Modifier.size(24.dp), tint = MaterialTheme.colorScheme.primary)
        Text(label, fontSize = 16.sp, fontWeight = FontWeight.Medium, color = MaterialTheme.colorScheme.primary)
    }
}
