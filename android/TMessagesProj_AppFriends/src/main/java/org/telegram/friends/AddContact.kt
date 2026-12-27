package org.telegram.friends

import android.view.inputmethod.EditorInfo
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.platform.InterceptPlatformTextInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.platform.PlatformTextInputInterceptor
import androidx.compose.ui.platform.PlatformTextInputMethodRequest
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.shenzhen.friends.plugin.FriendsException
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.security.SecureRandom

// Adding a contact in a linked app: one search for a username or a phone number, at most one person, one button.
// Only a tap or Return of the person here may search or add. No link, notification, shortcut or assistant leads to this
// page, and it takes nothing that would fill it in. What is typed and who is found stays in the memory of the open page.

/** One way to find somebody, and what the app itself calls it. */
internal data class FindBy(val by: String, val label: String) {
    val phone get() = by == "phone"
}

/** What is typed on the open page. Never saved, and gone with the page. */
private class ContactSearch(ways: List<FindBy>) {
    var way by mutableStateOf(ways.first().by)
    val typed = mutableStateMapOf<String, String>()
    var country by mutableStateOf<Country?>(null)
    /** As the library shows it: what the search found, or what became of the request. */
    var view by mutableStateOf<JSONObject?>(null)
    /** What the last search went by: "Check the spelling." has no place under a phone number. */
    var searched by mutableStateOf<String?>(null)
    /** Between the press and what the library says about it. */
    var pressed by mutableStateOf(false)
    /** The find that the button was pressed for. It never gets the button back, unless nothing went out. */
    var asked by mutableStateOf<String?>(null)
    /** Between the press on that button and what the library says about it. Until then no new search, or it could be asked twice. */
    var asking by mutableStateOf(false)
    var failure by mutableStateOf<String?>(null)
    var greeting by mutableStateOf("")
    var remark by mutableStateOf("")

    val busy get() = pressed || asking || view?.string("state") in setOf("searching", "sending")

    fun able(way: FindBy): Boolean {
        val now = typed[way.by].orEmpty()
        return !busy && view != null && if (way.phone) now.any(Char::isDigit) && country != null else now.isNotBlank()
    }

    fun show(next: JSONObject) {
        val before = view?.optJSONObject("person")?.string("found_id")
        val now = next.optJSONObject("person")?.string("found_id")
        // What was written to one person never stands under another.
        if (now != null && now != before) { greeting = ""; remark = "" }
        view = next
        pressed = false
        if (next.string("state") != "found" || next.entries("actions").none { it.string("action") == "add_contact" }) asking = false
    }
}

/** Keeps [view] open for as long as this runs. */
private suspend fun watchView(view: String, params: JSONObject, update: (JSONObject) -> Unit) {
    val sub = withContext(NonCancellable) {
        val routed = FriendsHost.request(FriendsHost.HOST, "subscribe", JSONObject().put("view", view).put("params", params))
        val id = routed.reply.optJSONObject("result")?.string("subscription")
        check(!id.isNullOrBlank())
        fun receive(frame: JSONObject) { frame.optJSONObject("data")?.let(update) }
        routed.snapshot?.let(::receive)
        FriendsHost.watch(id, ::receive)
        id
    }
    try { awaitCancellation() }
    finally {
        withContext(NonCancellable) {
            FriendsHost.unwatch(sub)
            runCatching { FriendsHost.call("unsubscribe", JSONObject().put("subscription", sub)) }
        }
    }
}

private fun requestId() = ByteArray(16).also(SecureRandom()::nextBytes).joinToString("") { "%02x".format(it) }

/** [message] opens the chat with somebody who is a contact, [begin] their profile while the app still makes the chat. */
@Composable
internal fun AddContact(app: PluginApp, ready: Boolean, back: () -> Unit, needsYou: () -> Unit, begin: (PersonRef) -> Unit, message: (String) -> Unit) {
    val context = LocalContext.current
    val search = remember { ContactSearch(app.findBy) }
    var choosing by remember { mutableStateOf(false) }
    var retry by remember { mutableIntStateOf(0) }
    LaunchedEffect(Unit) { if (search.country == null) search.country = Countries.here(context) }
    LaunchedEffect(app.id, ready, retry) {
        if (!ready) return@LaunchedEffect
        try {
            watchView("add_contact", JSONObject().put("app_id", app.id)) {
                if (search.failure == AWAY) search.failure = null
                search.show(it)
            }
        } catch (cancel: CancellationException) { throw cancel }
        catch (_: Exception) { search.failure = AWAY }
        finally {
            // Whoever was found counts only for as long as the page was connected.
            search.view = null
            search.pressed = false
            search.asking = false
        }
    }
    FeedbackWithoutPicture()
    PageChange(choosing, { _, to -> !to }, "Country") { countries ->
        if (countries) {
            BackHandler { choosing = false }
            CountryPage(search.country, { choosing = false }) { search.country = it; choosing = false }
        } else Column(Modifier.fillMaxSize()) {
            Header("Add a contact in ${app.name}", back = back, shrinks = true)
            Column(Modifier.fillMaxWidth().weight(1f).verticalScroll(rememberScrollState()).padding(18.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp)) {
                SearchFor(app, search, ready) { choosing = true }
                val view = search.view
                if (view != null && !search.pressed && (search.searched ?: search.way) == search.way) Found(app, view, search, ready, needsYou, begin, message)
                search.failure?.let {
                    Text(it, Modifier.semantics { liveRegion = LiveRegionMode.Polite }, color = MaterialTheme.colorScheme.error)
                    if (ready && view == null) TextButton({ retry++ }) { Text("Try again") }
                }
            }
        }
    }
}

/** What to look for, and the button. Return does the same as the button. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun SearchFor(app: PluginApp, search: ContactSearch, ready: Boolean, choose: () -> Unit) {
    val scope = rememberCoroutineScope()
    val keyboard = LocalSoftwareKeyboardController.current
    val way = app.findBy.firstOrNull { it.by == search.way } ?: app.findBy.first()
    val typed = search.typed[way.by].orEmpty()
    val busy = search.busy
    val able = ready && search.able(way)
    // A tap that got no answer at all must not leave the page without a button.
    LaunchedEffect(search.pressed) { if (search.pressed) { delay(35_000); search.pressed = false } }
    LaunchedEffect(search.asking) { if (search.asking) { delay(35_000); search.asking = false } }
    fun find() {
        // Asked anew: Return can come before the page was drawn with the last letter.
        if (!ready || !search.able(way)) return
        val typed = search.typed[way.by].orEmpty()
        val fields = JSONObject().put("app_id", app.id).put("by", way.by)
        val wrong = if (way.phone) "Check the number and the country." else "Check the spelling."
        if (way.phone) {
            // A country code that there isn't.
            if (typed.trimStart().startsWith("+")) { search.failure = wrong; return }
            val (country, before) = search.country!!.dialled()
            fields.put("country", country).put("value", (before + typed.trim()).take(FIND_MAX))
        } else fields.put("value", typed.trim())
        // The field keeps the focus, or a second Return would press the back arrow.
        keyboard?.hide()
        search.failure = null
        search.asked = null
        search.searched = way.by
        search.pressed = true
        scope.launch {
            try { FriendsHost.call("find_contact", fields) }
            catch (_: TimeoutCancellationException) { search.pressed = false; search.failure = "Couldn’t search. Try again." }
            catch (cancel: CancellationException) { throw cancel }
            catch (error: Exception) {
                search.pressed = false
                search.failure = when ((error as? FriendsException)?.code) {
                    "invalid_field" -> wrong
                    // The library is at it already, and says so itself.
                    "busy" -> null
                    else -> "Couldn’t search. Try again."
                }
            }
        }
    }
    if (app.findBy.size > 1) SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
        app.findBy.forEachIndexed { index, one ->
            SegmentedButton(one == way, { search.way = one.by; search.failure = null }, SegmentedButtonDefaults.itemShape(index, app.findBy.size),
                enabled = !busy, icon = {}) {
                Text(one.label, fontSize = 14.sp, fontWeight = if (one == way) FontWeight.SemiBold else FontWeight.Normal)
            }
        }
    }
    if (way.phone) CountryField(search.country, !busy, choose)
    Unremembered {
        OutlinedTextField(typed, { entered ->
            // Not disabled meanwhile: that would take the focus away.
            if (search.busy) return@OutlinedTextField
            search.failure = null
            if (!way.phone) { val plain = entered.withoutMarks(); if (plain.length <= FIND_MAX) search.typed[way.by] = plain }
            else {
                val (country, number) = Countries.read(entered.take(FIND_MAX), search.country)
                search.country = country
                search.typed[way.by] = number.trimStart()
            }
        }, Modifier.fillMaxWidth(), textStyle = LocalTextStyle.current.leftToRight(), label = { Text(way.label) }, singleLine = true,
            isError = search.failure != null, keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, imeAction = ImeAction.Search,
                keyboardType = if (way.phone) KeyboardType.Phone else KeyboardType.Ascii),
            keyboardActions = KeyboardActions(onSearch = { find() }))
    }
    Button(::find, Modifier.fillMaxWidth(), enabled = able) { Text("Search") }
}

/** Looks like a field and opens the list of countries. */
@Composable
private fun CountryField(country: Country?, enabled: Boolean, choose: () -> Unit) {
    val shown = country?.let { "${it.flag}  ${it.name} +${it.code}" }.orEmpty()
    Box(Modifier.clearAndSetSemantics {
        contentDescription = "Country: " + (country?.let { "${it.name}, +${it.code}" } ?: "not chosen")
        role = Role.Button
        if (enabled) onClick("Choose country") { choose(); true }
    }) {
        OutlinedTextField(shown, {}, Modifier.fillMaxWidth().focusProperties { canFocus = false }, enabled = enabled, readOnly = true,
            label = { Text("Country") }, singleLine = true)
        Box(Modifier.matchParentSize().clickable(enabled, onClick = choose))
    }
}

/** Who was found, or why nobody was, or what became of the request. All its words are the library's. */
@Composable
private fun Found(app: PluginApp, view: JSONObject, search: ContactSearch, ready: Boolean, needsYou: () -> Unit, begin: (PersonRef) -> Unit, message: (String) -> Unit) {
    val scope = rememberCoroutineScope()
    val focus = LocalFocusManager.current
    val colors = MaterialTheme.colorScheme
    val person = view.optJSONObject("person")
    val id = person?.string("found_id").orEmpty()
    val name = person?.string("name").orEmpty()
    var opening by remember { mutableStateOf(false) }
    val actions = view.entries("actions").filterNot { it.string("action") == "add_contact" && (id.isBlank() || search.asked == id) }
    val adding = actions.any { it.string("action") == "add_contact" }
    val going = view.string("state") in setOf("searching", "sending")

    fun add() {
        if (!ready || id.isBlank() || search.asked == id) return
        // Taken away here, not when the library answers: one press is one request, however often the page is drawn.
        search.asked = id
        search.asking = true
        search.failure = null
        val fields = JSONObject().put("app_id", app.id).put("found_id", id).put("request_id", requestId())
        if (view.optJSONObject("greeting") != null && search.greeting.isNotBlank()) fields.put("greeting", search.greeting.trim())
        if (view.optJSONObject("remark") != null && search.remark.isNotBlank()) fields.put("remark", search.remark.trim())
        focus.clearFocus()
        scope.launch {
            try { FriendsHost.call("add_contact", fields) }
            catch (_: TimeoutCancellationException) { search.asking = false; search.failure = UNHEARD }
            catch (cancel: CancellationException) { throw cancel }
            catch (error: Exception) {
                search.asking = false
                search.failure = when ((error as? FriendsException)?.code) {
                    "connection_lost" -> UNHEARD
                    "busy" -> null
                    else -> "Nothing was sent. Search again."
                }
            }
        }
    }

    fun write() {
        val to = view.optJSONObject("message") ?: return
        if (!ready || opening) return
        opening = true
        search.failure = null
        scope.launch {
            try {
                val chat = FriendsHost.call("start_chat", JSONObject().put("conversation_id", to.string("conversation_id")).put("member_id", to.string("member_id")))
                    .string("conversation_id")
                if (chat.isNotBlank()) message(chat)
                else begin(PersonRef(to.string("conversation_id"), to.string("member_id"), name, person?.optJSONObject("avatar")))
            } catch (_: TimeoutCancellationException) { search.failure = "Couldn’t open the chat. Try again." }
            catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { search.failure = "Couldn’t open the chat. Try again." }
            finally { opening = false }
        }
    }

    if (person != null) Row(Modifier.fillMaxWidth().padding(top = 8.dp), verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(14.dp)) {
        PersonPicture(person.optJSONObject("avatar"), name, 64.dp)
        Column(Modifier.weight(1f).semantics { liveRegion = LiveRegionMode.Polite }, verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(name, fontSize = 18.sp, fontWeight = FontWeight.SemiBold)
            person.string("line").takeIf { it.isNotBlank() }?.let { Text(it, color = colors.onSurfaceVariant) }
        }
    }
    val title = view.string("title")
    val text = view.string("text")
    if (title.isNotBlank() || text.isNotBlank()) Column(Modifier.fillMaxWidth().padding(top = if (person == null) 8.dp else 0.dp)
        .semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite }, verticalArrangement = Arrangement.spacedBy(4.dp)) {
        if (title.isNotBlank()) Text(title, fontWeight = FontWeight.SemiBold)
        if (text.isNotBlank()) Text(text, color = colors.onSurfaceVariant)
    }
    if (going) LinearProgressIndicator(Modifier.fillMaxWidth())
    if (adding) {
        view.optJSONObject("greeting")?.let { field ->
            Written(search.greeting, "Message to $name (optional)", field.string("text"), field.optInt("max")) { search.greeting = it }
        }
        view.optJSONObject("remark")?.let { field ->
            Written(search.remark, "Your own name for $name (optional)", "Only you see it.", field.optInt("max")) { search.remark = it }
        }
    }
    for (action in actions) when (action.string("action")) {
        "add_contact" -> Button(::add, Modifier.fillMaxWidth(), enabled = ready) { Text(action.string("label")) }
        "message" -> Button(::write, Modifier.fillMaxWidth(), enabled = ready && !opening) { Text(action.string("label")) }
        "show_needs_you" -> Button(needsYou, Modifier.fillMaxWidth()) { Text(action.string("label")) }
    }
}

/** A field that goes along with the request, one line. [max] counts characters as people do, not bytes. */
@Composable
private fun Written(value: String, label: String, note: String, max: Int, change: (String) -> Unit) = Unremembered(suggest = true) {
    OutlinedTextField(value, { entered ->
        val line = entered.withoutMarks().replace(LINE_BREAK, " ")
        change(if (max > 0) line.takeCodePoints(max) else line)
    }, Modifier.fillMaxWidth(), label = { Text(label) }, singleLine = true, supportingText = {
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            Text(note, Modifier.weight(1f))
            if (max > 0 && value.isNotEmpty()) Text("${value.codePointCount(0, value.length)}/$max".asLabel())
        }
    })
}

/** Without the unseen marks for the direction of writing that come along when a name is copied, and that nobody's name has. */
private fun String.withoutMarks() = replace(DIRECTION_MARK, "")

private val DIRECTION_MARK = Regex("[\\u061C\\u200E\\u200F\\u202A-\\u202E\\u2066-\\u2069]")
private val LINE_BREAK = Regex("[\\r\\n\\u2028\\u2029]+")
private const val FIND_MAX = 64
private const val AWAY = "Adding contacts doesn’t work right now."
private const val UNHEARD = "No answer yet. If the request was sent, it is under Friend requests."

/** Asks the keyboard to remember nothing of what is typed in [content], and unless [suggest] to suggest nothing. */
@OptIn(ExperimentalComposeUiApi::class)
@Composable
private fun Unremembered(suggest: Boolean = false, content: @Composable () -> Unit) {
    val quiet = remember(suggest) {
        PlatformTextInputInterceptor { request, next ->
            next.startInputMethod(PlatformTextInputMethodRequest { info ->
                request.createInputConnection(info).also {
                    info.imeOptions = info.imeOptions or EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING
                    if (!suggest && info.inputType and android.text.InputType.TYPE_MASK_CLASS == android.text.InputType.TYPE_CLASS_TEXT)
                        info.inputType = info.inputType or android.text.InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
                }
            })
        }
    }
    InterceptPlatformTextInput(quiet, content)
}
