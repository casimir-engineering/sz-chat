package org.telegram.friends

import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.provider.Settings
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import app.shenzhen.friends.plugin.FriendsException
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.json.JSONObject

private const val GB = 1_000_000_000L

/** Where the person is while nothing is being copied. */
private enum class OlderStep { INTRO, CHOOSE, CHECK, NO_WAY }

/** Leads through bringing the older messages of [app] from the phone: what it is, the checks, the start, the copying, the end. */
@Composable
internal fun BringOlder(app: String, wanted: String?, back: () -> Unit) {
    val context = LocalContext.current
    val list by FriendsHost.list.collectAsState()
    val listed = remember(list, app) { OlderMessages.of(list, app) }
    // The answers have the numbers of the moment. One asked for before the last change is out of date.
    var changes by remember(app) { mutableIntStateOf(0) }
    var said by remember(app) { mutableStateOf<OlderMessages?>(null) }
    LaunchedEffect(listed?.rev, listed?.state, listed?.id) { changes++; said = null }
    val row = said ?: listed
    LaunchedEffect(row == null) { if (row == null) { delay(3_000); back() } }
    if (row == null) { Sheet(back) { }; return }

    var chat by rememberSaveable(app) { mutableStateOf(wanted) }
    // Until a first chat has worked.
    var first by rememberSaveable(app) { mutableStateOf(row.first && row.state != "done") }
    var way by rememberSaveable(app) { mutableStateOf(row.way.ifEmpty { nearest(row) }) }
    var step by rememberSaveable(app) { mutableStateOf(if (first || wanted != null) OlderStep.INTRO else OlderStep.CHECK) }
    // The copying whose last page the person has left with a button.
    var passed by rememberSaveable(app) { mutableStateOf(row.id.takeIf { row.over && (row.seen || wanted != null) }.orEmpty()) }
    var opened by rememberSaveable(app) { mutableStateOf<String?>(null) }
    var absent by rememberSaveable(app) { mutableStateOf(false) }
    var problem by remember(app) { mutableStateOf<String?>(null) }
    // The computer is changing over to the hotspot. Meanwhile it is away.
    var joining by rememberSaveable(app) { mutableStateOf(false) }
    val starting = app in OlderMessagesHere.starting
    val scope = rememberCoroutineScope()

    val gone = row.id == OlderMessagesHere.left && row.copying
    val left = gone && row.id != passed
    // From its end it can go on again, if the phone came back in time.
    val running = !gone && (if (row.over || row.state == "ended") row.id != passed else row.going)
    val checking = !running && !left && step == OlderStep.CHECK

    val owner = LocalLifecycleOwner.current
    // Whoever looks at this page needs no notification of it.
    LaunchedEffect(app, owner) {
        owner.repeatOnLifecycle(Lifecycle.State.RESUMED) { MessageNotifications.focus(context, OlderMessagesHere.thread(app)) }
    }
    LaunchedEffect(app, owner, OlderMessagesHere.left) {
        owner.repeatOnLifecycle(Lifecycle.State.RESUMED) { OlderMessagesService.forget(context) }
    }
    // It goes on: the next time it stops is a new end.
    LaunchedEffect(row.state, row.id, gone) { if (!gone && (row.state == "running" || row.state == "quiet")) passed = "" }
    LaunchedEffect(row.checks) { if (way == "hotspot" && row.checks?.lastOrNull()?.name == "joined") joining = true }
    val numbers = row.state == "running" || row.state == "quiet" || row.state == "reading"
    LaunchedEffect(app, checking, numbers, way, first, chat, owner) {
        if (!checking && !numbers) return@LaunchedEffect
        owner.repeatOnLifecycle(Lifecycle.State.STARTED) {
            while (true) {
                val before = changes
                val ask = JSONObject().put("app_id", app).putOpt("conversation_id", chat)
                if (checking) ask.put("check", JSONObject().put("way", way).put("first", first)
                    .put("wifi", PhoneNetwork.wifi(context)).put("vpn", PhoneNetwork.vpn(context)))
                try {
                    val answer = FriendsHost.call("import_state", ask, 10_000).let { it.optJSONObject("row") ?: it }
                    if (before == changes) said = OlderMessages(answer)
                } catch (cancel: CancellationException) { if (cancel !is TimeoutCancellationException) throw cancel }
                catch (_: FriendsException) { /* Asked again. */ }
                delay(2_000)
            }
        }
    }
    // Opened once, as soon as the request is really there, and only from in front of the person.
    val here = OlderMessagesHere.isMine(row)
    LaunchedEffect(row.state, row.id, here) {
        if (row.state == "waiting" && here && opened != row.id && owner.lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED)) {
            opened = row.id
            absent = !OlderMessagesHere.open(context, row)
        }
    }
    LaunchedEffect(row.state) { if (row.state != "none") problem = null }

    fun openIt() { absent = !OlderMessagesHere.open(context, row) }
    fun check(to: String = way) { if (to != "hotspot") joining = false; way = to; problem = null; step = OlderStep.CHECK }
    fun start() {
        if (starting) return
        problem = null
        scope.launch {
            try { OlderMessagesHere.start(app, way, first, chat) }
            catch (cancel: CancellationException) { if (cancel is TimeoutCancellationException) problem = FAILED else throw cancel }
            catch (e: FriendsException) { if (e.code != "not_ready" && e.code != "busy") problem = FAILED }
        }
    }
    fun again(others: Boolean = false) {
        passed = row.id
        if (others) { first = false; chat = null }
        else { first = row.first; chat = row.chat.takeIf { it.isNotEmpty() } }
        // Which phone it was, only the person knows, if it was started somewhere else.
        val known = row.way == "other_phone" || OlderMessagesHere.isMine(row)
        way = if (known) row.way else nearest(row)
        step = if (known) OlderStep.CHECK else OlderStep.INTRO
        joining = false
        problem = null
        if (row.over) OlderMessagesHere.seen(app, row.id)
    }
    fun finish() { OlderMessagesHere.seen(app, row.id); passed = row.id; back() }

    val name = row.name
    val yours = "your ${row.place}"
    val other = if ((running || left) && !starting) row.way == "other_phone" || !here else way == "other_phone"
    val hotspot = (if (running || left) row.way else way) == "hotspot"
    fun back1() = when {
        running || left -> back()
        step == OlderStep.CHOOSE || step == OlderStep.NO_WAY -> step = OlderStep.INTRO
        step == OlderStep.CHECK && (first || chat != null) -> { step = OlderStep.INTRO; way = nearest(row) }
        else -> back()
    }
    BackHandler(!running && !left && (step != OlderStep.INTRO) && (first || chat != null || step != OlderStep.CHECK)) { back1() }

    if (step == OlderStep.CHOOSE && !running && !left) {
        ChooseChat(app, list, ::back1) { chat = it; check() }
        return
    }
    Sheet(::back1) {
        when {
            left -> Stopped(row, "phone_network", other, hotspot, ::again, ::finish)
            running -> when (row.state) {
                "checking" -> Ready(row, first, other, null, true) { }
                "waiting" -> {
                    Waiting(if (other) "Waiting for the other phone" else "Waiting for you in $name")
                    Steps(row.steps)
                    if (!other) {
                        if (absent) Words("Open $name on the phone you use it on.")
                        if (row.open.isNotEmpty()) Main("Open $name") { openIt() }
                    }
                    row.help.forEach { Words(it) }
                    Second("Not now", back)
                }
                "running", "quiet" -> {
                    Title(if (other) "Copying from the other phone" else "Copying from your phone")
                    LinearProgressIndicator(Modifier.fillMaxWidth().padding(top = 12.dp), color = Tones.accent.now)
                    if (row.received > 0) Text("About ${amount(row.received)} so far".asLabel(), Modifier.padding(top = 10.dp).semantics { liveRegion = LiveRegionMode.Polite },
                        style = Texts.row, fontWeight = Texts.strong)
                    if (row.state == "quiet") Words("Nothing new for a minute. Is $name still open on the screen?")
                    if (row.room in 0 until 10 * GB) Words("Your ${row.place} is getting full. ${roomLeft(row.room)} are left. Make room on it now, or stop the copying in $name.", true)
                    Words(if (other) "Leave $name open on the other phone. It has to stay on its Wi-Fi and must not lock."
                        else "Leave $name open on the screen and ${if (hotspot) "leave the hotspot on" else "stay on this Wi-Fi"}. Don’t let the phone lock.")
                    Words("New messages in this tab wait until it is finished.")
                    if (!other && row.open.isNotEmpty()) Main("Back to $name") { openIt() }
                    Small(if (other) "You can stop it in $name on the other phone. You can use this phone as you like." else "You can stop it in $name.")
                }
                "ended" -> {
                    Title("Does $name say it is finished?")
                    val after = if (row.received > 0) ", after about ${amount(row.received)}" else ""
                    Words("${if (other) "The other phone" else "Your phone"} has stopped sending$after. Look in $name. If a call or a locked screen came in between, it may not be finished.")
                    var answering by remember(row.id) { mutableStateOf(false) }
                    var unsent by remember(row.id) { mutableStateOf(false) }
                    fun answer(finished: Boolean) {
                        answering = true
                        unsent = false
                        scope.launch {
                            try {
                                FriendsHost.call("import_answer", JSONObject().put("app_id", app).put("import_id", row.id).put("finished", finished))
                                if (!finished) again()
                            } catch (cancel: CancellationException) { if (cancel !is TimeoutCancellationException) throw cancel; unsent = true }
                            // Stale: it isn't asked any more, and the page changes by itself.
                            catch (e: FriendsException) { unsent = e.code != "stale" }
                            finally { answering = false }
                        }
                    }
                    if (row.answered) Waiting("Telling $yours")
                    else {
                        if (unsent) Words("Couldn’t send your answer. Try again.", true)
                        Main("Yes, finished", !answering) { answer(true) }
                        Second("No, start again", enabled = !answering) { answer(false) }
                        if (!other && row.open.isNotEmpty()) Second("Open $name") { openIt() }
                    }
                }
                "interrupted" -> Stopped(row, row.reason, other, hotspot, ::again, ::finish)
                "expired" -> {
                    Title("That took too long")
                    Words("Nothing was copied. Start again and go to $name right away.")
                    Main("Start again") { again() }
                    Second("Later", ::finish)
                }
                "reading" -> {
                    Title(if (other) "You can use the other phone again" else "You can use your phone again")
                    Words("The messages are on $yours. The newest ones of each chat now appear here, chat by chat. This goes on by itself.")
                    if (hotspot) Words("Turn the hotspot off. Your ${row.place} can go back to its usual Wi-Fi.")
                    Main("Close", onClick = back)
                }
                "done" -> if (row.filled == 0) {
                    Title("No older messages came")
                    Words("See in $name that you chose a chat, then start again.")
                    Main("Start again") { again() }
                    Second("Later", ::finish)
                } else if (row.first) {
                    val title = list?.entries("rows")?.firstOrNull { it.string("conversation_id") == row.chat }?.string("title").orEmpty()
                    Title("It works")
                    Words(if (title.isBlank()) "The newest messages of your first chat are here." else "The newest messages with $title are here.")
                    if (row.stillComing > 0) Words(COMING)
                    Words("Now bring the others, today or any other day.")
                    Main("Bring the others") { again(others = true) }
                    Second("Later", ::finish)
                } else {
                    Title("Older messages are here")
                    if (row.filled > 0) Words("The newest ones came for ${if (row.filled == 1) "1 chat" else "${row.filled} chats"}.${if (row.stillComing > 0) "" else " For even older ones, look in $name."}")
                    if (row.stillComing > 0) Words(COMING)
                    Main("Done", onClick = ::finish)
                    Second("A chat is missing") { again(others = true) }
                }
            }
            row.ways.isEmpty() -> {
                Title("Older messages stay on your phone")
                Words("They can only be copied to a computer near your phone. ${if (row.place == "server") "Your server is somewhere else." else ""}".trim())
                Words("New messages keep arriving here.")
                Main("OK", onClick = back)
            }
            step == OlderStep.NO_WAY -> {
                Title("Not on this Wi-Fi")
                Words("It keeps your phone and $yours apart. Try again when both are on another Wi-Fi, for example at home.")
                Words("New messages keep arriving.")
                Main("OK", onClick = back)
            }
            step == OlderStep.INTRO -> {
                Title("From your phone to SZ Chat")
                val near = nearest(row) != "other_phone"
                val copies = if (near) "$name on this phone copies" else "$name on your other phone copies"
                Words(if (chat != null && !first) "$copies this chat to $yours. Then its newest messages appear here. They stay on your phone too."
                    else "$copies your chats to $yours. Then the newest messages of each appear here. They stay on your phone too.")
                val time = "choose a time when you don’t need ${if (near) "this" else "that"} phone, and plug it in."
                if (first) Words(if (chat != null) "All chats together can take long. This one shows you first that it works."
                    else "You begin with one short chat, to see that it works. All the others can take long: $time")
                else if (chat == null) Words("All chats together can take long: $time")
                Words("While it copies, new messages and your answers in this tab wait. They follow afterwards.")
                fun go(to: String) { way = to; if (row.needsChat && chat == null) { problem = null; step = OlderStep.CHOOSE } else check(to) }
                Main("Check if everything is ready") { go(nearest(row)) }
                if (near && "other_phone" in row.ways) Second("$name is on another phone") { go("other_phone") }
            }
            else -> Checks(row, way, joining, first || chat != null, other, problem ?: refusal(row), starting || row.state == "checking", ::check, { step = OlderStep.NO_WAY }, { step = OlderStep.CHOOSE }, ::start)
        }
    }
}

private const val COMING = "Older messages keep coming in over the next days."
private const val FAILED = "That didn’t work. Try again."

private fun nearest(row: OlderMessages) = row.ways.firstOrNull { it == "wifi" || it == "hotspot" } ?: row.ways.firstOrNull().orEmpty()

private fun refusal(row: OlderMessages) = when (row.refused?.string("why")) {
    "no_answer" -> "Your ${row.place} didn’t answer. Try again."
    "other" -> FAILED
    else -> null
}

/** The page while something may still be missing. It looks again by itself. */
@Composable
private fun ColumnScope.Checks(row: OlderMessages, way: String, joining: Boolean, first: Boolean, other: Boolean, problem: String?, starting: Boolean,
    go: (String) -> Unit, noWay: () -> Unit, choose: () -> Unit, start: () -> Unit) {
    val context = LocalContext.current
    val checks = row.checks
    if (checks != null && row.ready) return Ready(row, first, other, problem, starting, start)
    val last = checks?.lastOrNull()?.takeIf { it.state != "ok" }
    val missing = last?.name.takeIf { last?.state == "missing" }
    // One try can fail by chance.
    var apart by remember(way) { mutableIntStateOf(0) }
    LaunchedEffect(row) {
        // With the hotspot nobody says this: then it is still the answer for the Wi-Fi.
        if (missing != "kept_apart" || way == "hotspot") apart = 0
        else if (++apart >= 2) if ("hotspot" in row.ways) go("hotspot") else noWay()
    }
    // The computer is away while it changes over, and is looked at anew afterwards.
    if (way == "hotspot" && (last?.name == "joined" || joining && (last == null || last.state == "looking" || missing == "computer"))) {
        Title("Use your phone’s hotspot")
        Words("This Wi-Fi keeps your phone and ${row.place} apart. Guest Wi-Fi often does.")
        Steps(listOf("Turn on the hotspot on this phone", "On your ${row.place}, join it like any Wi-Fi"))
        Waiting("Waiting for your ${row.place} to join")
        Main("Open hotspot settings") { settings(context, Intent().setClassName("com.android.settings", "com.android.settings.TetherSettings"), Intent(Settings.ACTION_WIRELESS_SETTINGS)) }
        Second("My ${row.place} can’t join it", noWay)
        Small("The copy itself uses no mobile data. Other things your ${row.place} does online will.")
        return
    }
    if (way == "other_phone" && last?.name == "other_phone" && last.page.isNotEmpty()) {
        Title("Take the other phone")
        Words("Join the Wi-Fi at the place where your ${row.place} is. Then scan this with its camera app, not with ${row.name} or SZ Chat.")
        val code = remember(last.page) { qrBitmap(last.page).asImageBitmap() }
        Image(code, "QR code for the other phone", Modifier.align(Alignment.CenterHorizontally).padding(vertical = 16.dp).size(220.dp)
            .border(8.dp, Color(0xFF555555), RoundedCornerShape(6.dp)).padding(8.dp).background(Color.White))
        var long by remember(last.page) { mutableStateOf(false) }
        LaunchedEffect(last.page) { delay(30_000); long = true }
        if (long) Words("Nothing yet. Does the other phone show an error? Then it isn’t on the same Wi-Fi as your ${row.place}, or a VPN is on. Change that and scan again.")
        else Waiting("Waiting for the other phone")
        return
    }
    val yours = "your ${row.place}"
    checks.orEmpty().filter { it.state == "ok" }.forEach { check ->
        when (check.name) {
            "computer" -> "Your ${row.place} is on"
            "signed_in" -> "${row.name} is signed in there"
            "room" -> check.free.takeIf { it >= 0 }?.let { "${roomLeft(it)} free on $yours" }
            "wifi" -> "This phone is on Wi-Fi"
            else -> null
        }?.let { Mark(it, true) }
    }
    if (missing == null || missing == "kept_apart" || missing == "joined" || missing == "other_phone") {
        Waiting(if (last == null || last.name in setOf("computer", "signed_in", "room", "computer_vpn", "chat", "other_phone")) "Checking $yours" else "Checking if this phone reaches $yours")
        problem?.let { Words(it, true) }
        return
    }
    val wifi = "Open Wi-Fi settings" to { settings(context, Intent(Settings.ACTION_WIFI_SETTINGS)) }
    val (title, text, button) = when (missing) {
        "computer" -> Triple("Your ${row.place} can’t be reached", if (row.place == "server") "See if it is online." else "Wake it up and see if it is online.", null)
        "chat" -> Triple("Which chat first?", "Choose a short one, to see that it works.", "Choose a chat" to choose)
        "signed_in" -> Triple("${row.name} is signed out on $yours", listOf("Sign in there again first.", row.page, "Not there now? New messages are still in ${row.name} on your phone.").filter(String::isNotEmpty).joinToString(" "), null)
        "room" -> Triple("Your ${row.place} is nearly full", listOfNotNull(last?.free?.takeIf { it >= 0 }?.let { "${roomLeft(it)} are free." },
            last?.needed?.takeIf { it > 0 }?.let { "Make room for at least ${roomLeft(it)}." } ?: "Make room on it.").joinToString(" "), null)
        "computer_vpn" -> Triple("The VPN on $yours keeps ${if (other) "the other phone" else "your phone"} out", "On the ${row.place}, turn it off until the copying is over.", null)
        "wifi" -> Triple("This phone isn’t on Wi-Fi", "Join the Wi-Fi at the place where $yours is.", wifi)
        "phone_vpn" -> Triple("The VPN on this phone is in the way", "Turn it off until the copying is over.", "Open VPN settings" to { settings(context, Intent(Settings.ACTION_VPN_SETTINGS)) })
        "other_network" -> Triple("Your phone seems to be on another Wi-Fi", "Join the one at the place where $yours is.", wifi)
        else -> Triple("Something is still missing", "Update SZ Chat to see what it is.", null)
    }
    Mark(title, false, text)
    problem?.let { Words(it, true) }
    button?.let { (says, act) -> Main(says, onClick = act) }
    if (missing == "other_network") Second("It is the right one") { if ("hotspot" in row.ways) go("hotspot") else noWay() }
    if (missing != "chat") Small("Continues by itself once this is done.")
    if (!first && way != "other_phone" && "other_phone" in row.ways) Second("${row.name} is on another phone") { go("other_phone") }
}

/** Everything is there: read first, then start. The words for the other app are its own. */
@Composable
private fun ColumnScope.Ready(row: OlderMessages, first: Boolean, other: Boolean, problem: String?, starting: Boolean, start: () -> Unit) {
    Mark(if (other) "The other phone reaches your ${row.place}" else "Everything is ready", true)
    if (!first) Words("Before you start, set ${if (other) "that" else "this"} phone so that it doesn’t lock: Settings › Display › Screen timeout, the longest time. Set it back afterwards.")
    Words(if (other) "Open ${row.name} on the other phone now. There you will:" else "What you will do in ${row.name}:")
    Steps(row.steps)
    row.help.forEach { Words(it) }
    problem?.let { Words(it, true) }
    Main(if (starting) "Starting…" else if (other) "${row.name} is open: start" else if (row.open.isEmpty()) "Start" else "Start and open ${row.name}", !starting, start)
    Small("After that you have about 3 minutes to choose and confirm.")
}

@Composable
private fun ColumnScope.Stopped(row: OlderMessages, reason: String, other: Boolean, hotspot: Boolean, again: (Boolean) -> Unit, later: () -> Unit) {
    val yours = "Your ${row.place}"
    Title("The copying has stopped")
    when (reason) {
        "phone_network" -> if (hotspot && !other) "The hotspot went off, or your ${row.place} left it. Turn it on and join it again, then start again."
            else "${if (other) "The other phone" else "This phone"} left the Wi-Fi. Join it again, then start again."
        "computer_network" -> "$yours is on another network now."
        "computer_slept" -> "$yours went to sleep or offline. Wake it up, then start again."
        "computer_vpn" -> "The VPN on your ${row.place} keeps ${if (other) "the other phone" else "your phone"} out. Turn it off there, then start again."
        "full" -> "$yours is full. New messages wait until there is room. Make room on it."
        else -> null
    }?.let { Words(it) }
    Words("Everything you see in SZ Chat stays. ${row.name} may copy some chats a second time.")
    Main("Start again") { again(false) }
    Second("Later", later)
}

/** Which chat is brought first, where the other app has to be told. */
@Composable
private fun ChooseChat(app: String, list: JSONObject?, back: () -> Unit, choose: (String) -> Unit) = Column(Modifier.fillMaxSize().background(Tones.card.now)) {
    Header("Which chat first?", back = back)
    var query by rememberSaveable { mutableStateOf("") }
    val chats = remember(list, app) { list?.entries("rows").orEmpty().filter { it.string("conversation_id").startsWith("${appTab(app)}:") && !incomingRequest(it) } }
    val shown = chats.filter { found(query, it.string("title")) }
    ListSearch(query, chats.size, Modifier.padding(horizontal = 12.dp, vertical = 6.dp)) { query = it }
    LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = barSpace + 12.dp)) {
        if (query.isEmpty()) item { Text("Choose a short one, to see that it works.", Modifier.padding(horizontal = Sizes.rowSide, vertical = 8.dp), style = Texts.note, color = Tones.textNote.now) }
        items(shown, key = { it.string("conversation_id") }) { row ->
            Row(Modifier.fillMaxWidth().clickable(role = Role.Button) { choose(row.string("conversation_id")) }.heightIn(min = Sizes.personRow).padding(horizontal = 11.dp),
                Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
                ChatAvatar(row, Sizes.personPicture, badge = false)
                Text(row.string("title").legible(), style = Texts.personName, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
        }
        if (shown.isEmpty()) item { NothingFound(Modifier.padding(horizontal = Sizes.rowSide)) }
    }
}

/** On the app's tab: that its contacts are on the way. */
@Composable
internal fun GettingContacts(older: OlderMessages, modifier: Modifier = Modifier) {
    var late by remember { mutableStateOf(false) }
    LaunchedEffect(older.loadingSince) {
        if (older.loadingSince <= 0) return@LaunchedEffect
        delay((older.loadingSince + 15 * 60_000L - System.currentTimeMillis()).coerceAtLeast(0))
        late = true
    }
    Column(modifier.padding(34.dp), Arrangement.spacedBy(10.dp, Alignment.CenterVertically), Alignment.CenterHorizontally) {
        CircularProgressIndicator(Modifier.size(32.dp).padding(2.dp), strokeWidth = 3.dp, color = Tones.accent.now)
        Text(if (late) "Still getting your contacts" else "Getting your contacts", Modifier.semantics { liveRegion = LiveRegionMode.Polite },
            fontSize = 20.sp, fontWeight = FontWeight.SemiBold, textAlign = TextAlign.Center)
        Text(if (late) "This is taking longer than usual." else "This takes a few minutes. You can close SZ Chat meanwhile.",
            textAlign = TextAlign.Center, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

/** At the top of the app's tab: the offer, or how far it is. */
@Composable
internal fun OlderCard(older: OlderMessages) {
    val show = LocalBringOlder.current
    val open = { show(older.app, null) }
    val offer = older.state == "none" && older.canStart && !older.seen && !older.loading && older.ways.isNotEmpty()
    var hidden by remember(older.rev) { mutableStateOf(false) }
    val other = older.way == "other_phone" || !OlderMessagesHere.isMine(older)
    val left = older.copying && older.id == OlderMessagesHere.left
    val line = if (offer || older.over && older.seen) null else if (left) "The copying has stopped" else when (older.state) {
        "waiting" -> if (other) "Waiting for the other phone" else "Waiting for you in ${older.name}"
        "running", "quiet" -> if (other) "Copying from the other phone" else "Copying from your phone"
        "ended" -> "Does ${older.name} say it is finished?"
        "interrupted" -> "The copying has stopped"
        "expired" -> "That took too long"
        "reading" -> "Older messages now appear here, chat by chat"
        "done" -> if (older.filled == 0) "No older messages came" else if (older.first) "The newest messages of your first chat are here" else "Older messages are here"
        else -> null
    }
    val shape = Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 8.dp).clip(RoundedCornerShape(14.dp))
        .background(MaterialTheme.colorScheme.primary.copy(alpha = .12f))
    if (line != null) Text(line, shape.clickable(role = Role.Button, onClick = open).padding(horizontal = 14.dp, vertical = 12.dp), fontSize = 15.sp, fontWeight = FontWeight.Medium)
    if (!offer || hidden) return
    Column(shape.padding(start = 14.dp, end = 6.dp, top = 12.dp, bottom = 4.dp)) {
        val new = older.loadingSince > 0 && System.currentTimeMillis() - older.loadingSince < 24 * 3600_000L
        Text(if (new) "Your contacts are here" else "Bring your older messages", Modifier.semantics { heading() }, fontSize = 16.sp, fontWeight = FontWeight.SemiBold)
        val text = if (new) "New messages arrive from now on. Your chats appear one after another over the next hours. Older messages are still only on your phone."
            else "Messages from before you connected ${older.name} may still be only on your phone."
        Text(text, Modifier.padding(top = 3.dp, end = 8.dp), fontSize = 14.sp, lineHeight = 19.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
        FlowRow(Modifier.align(Alignment.End), horizontalArrangement = Arrangement.End) {
            TextButton({ hidden = true; OlderMessagesHere.seen(older.app, null) }) { Text("Later") }
            TextButton(open) { Text("Bring older messages") }
        }
    }
}

private fun settings(context: Context, vararg wanted: Intent) {
    for (intent in wanted) try {
        return context.startActivity(intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
    } catch (_: ActivityNotFoundException) { }
    catch (_: SecurityException) { }
}

@Composable
private fun Sheet(back: () -> Unit, content: @Composable ColumnScope.() -> Unit) = Column(Modifier.fillMaxSize().background(Tones.card.now)) {
    Header("Bring older messages", back = back)
    Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(start = 22.dp, end = 22.dp, top = 14.dp, bottom = 24.dp + barSpace), content = content)
}

@Composable
private fun Title(text: String) = Text(text, Modifier.padding(top = 6.dp, bottom = 4.dp).semantics { heading() }, style = Texts.dialogTitle, lineHeight = 26.sp, color = Tones.text.now)

@Composable
private fun Words(text: String, danger: Boolean = false) = Text(text, Modifier.padding(top = 10.dp).then(if (danger) Modifier.semantics { liveRegion = LiveRegionMode.Polite } else Modifier),
    style = Texts.row, lineHeight = 22.sp, color = if (danger) Tones.danger.now else Tones.text.now)

@Composable
private fun Small(text: String) = Text(text, Modifier.padding(top = 10.dp), style = Texts.note, lineHeight = 19.sp, color = Tones.textGray.now)

@Composable
private fun Steps(steps: List<String>) = steps.forEachIndexed { i, step ->
    Row(Modifier.fillMaxWidth().padding(top = 10.dp).semantics(mergeDescendants = true) { }) {
        Text("${i + 1}.", Modifier.width(26.dp), style = Texts.row, lineHeight = 22.sp, color = Tones.textGray.now)
        Text(step, Modifier.weight(1f), style = Texts.row, lineHeight = 22.sp, color = Tones.text.now)
    }
}

@Composable
private fun Mark(title: String, done: Boolean, text: String = "") = Row(Modifier.fillMaxWidth().padding(vertical = 9.dp).semantics(mergeDescendants = true) { }) {
    Box(Modifier.size(24.dp).background(if (done) Tones.check.now else Color(0xFFE8962E), CircleShape), Alignment.Center) {
        if (done) Icon(painterResource(R.drawable.list_check), "Done", Modifier.size(18.dp), tint = Color.White)
        else Text("!", Modifier.clearAndSetSemantics { contentDescription = "Still missing" }, color = Color.White, fontSize = 15.sp, lineHeight = 15.sp, fontWeight = FontWeight.Bold)
    }
    Column(Modifier.weight(1f).padding(start = 12.dp, top = 1.dp)) {
        Text(title, style = Texts.row, lineHeight = 22.sp, fontWeight = if (done) null else Texts.strong, color = Tones.text.now)
        if (text.isNotEmpty()) Text(text, Modifier.padding(top = 3.dp), style = Texts.row, lineHeight = 22.sp, color = Tones.text.now)
    }
}

@Composable
private fun Waiting(text: String) = Row(Modifier.fillMaxWidth().padding(vertical = 9.dp).semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite }, verticalAlignment = Alignment.CenterVertically) {
    CircularProgressIndicator(Modifier.size(24.dp).padding(2.dp), strokeWidth = 2.5.dp, color = Tones.accent.now)
    Text(text, Modifier.padding(start = 12.dp), style = Texts.row, color = Tones.text.now)
}

@Composable
private fun Main(text: String, enabled: Boolean = true, onClick: () -> Unit) = Button(onClick, Modifier.fillMaxWidth().padding(top = 18.dp).heightIn(min = 48.dp), enabled) {
    Text(text, fontSize = 16.sp, fontWeight = Texts.strong, textAlign = TextAlign.Center)
}

@Composable
private fun Second(text: String, enabled: Boolean = true, onClick: () -> Unit) = TextButton(onClick, Modifier.fillMaxWidth().padding(top = 4.dp).heightIn(min = 48.dp), enabled) {
    Text(text, fontSize = 16.sp, textAlign = TextAlign.Center)
}
@Composable
private fun Second(text: String, onClick: () -> Unit) = Second(text, true, onClick)
