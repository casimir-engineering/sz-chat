package org.telegram.friends

import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.util.Base64
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import app.shenzhen.friends.plugin.FriendsException
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.launch
import org.json.JSONObject

/** Whether the library can check that a contact is really that person: by scanning their code, or by three words. */
internal fun canCompare() = "compare" in FriendsHost.helperCapabilities()

/** Opens the three words with a contact: the chat and its name. */
internal val LocalCompare = compositionLocalOf<(String, String) -> Unit> { { _, _ -> } }

/** Says what the library found in a scanned code. [chat]: the scan began on this contact's page. Null: it couldn't look. */
internal suspend fun scanContact(found: Scanned, chat: String? = null): JSONObject? = try {
    FriendsHost.call("scan_contact", JSONObject().put("text", found.text).put("camera", found.camera).apply {
        found.raw?.let { put("raw", Base64.encodeToString(it, Base64.NO_WRAP)) }
        chat?.let { put("conversation_id", it) }
    })
} catch (_: TimeoutCancellationException) { null }
catch (cancel: CancellationException) { throw cancel }
catch (_: Exception) { null }

/** What a scan found, in the library's words. Nothing where it has none. */
@Composable
internal fun ScanOutcome(said: JSONObject, close: () -> Unit) {
    // A window of its own: it waits until the app is unlocked.
    if (AppLock.locked) return
    val title = said.string("title")
    if (title.isBlank()) {
        LaunchedEffect(said) { close() }
        return
    }
    val warning = said.string("result") == "wrong"
    AlertDialog(onDismissRequest = close,
        title = { Text(title, color = if (warning) MaterialTheme.colorScheme.error else Color.Unspecified) },
        text = said.string("text").takeIf { it.isNotBlank() }?.let { { Text(it) } },
        confirmButton = { TextButton(close) { Text("OK") } })
}

/** "Did Ada just scan your code?", as long as the library asks it. */
@Composable
internal fun ScanQuestion(question: JSONObject?) {
    // A window of its own: it waits until the app is unlocked.
    if (AppLock.locked) return
    if (question == null) return
    val chat = question.string("conversation_id")
    val scope = rememberCoroutineScope()
    var busy by remember(chat) { mutableStateOf(false) }
    var failed by remember(chat) { mutableStateOf(false) }
    // It goes with its answer. A tap beside it is none.
    AlertDialog(onDismissRequest = {}, title = { Text(question.string("title")) },
        text = { Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(question.string("text"))
            if (failed) Text("Couldn’t send your answer. Try again.", Modifier.semantics { liveRegion = LiveRegionMode.Polite },
                color = MaterialTheme.colorScheme.error)
        } },
        confirmButton = { Row {
            question.entries("actions").filter { it.string("action") == "scan_answer" }.sortedBy { it.optBoolean("yes") }.forEach { action ->
                TextButton({
                    busy = true
                    failed = false
                    scope.launch {
                        failed = !answer("scan_answer", JSONObject().put("conversation_id", chat).put("yes", action.optBoolean("yes")))
                        busy = false
                    }
                }, enabled = !busy) { Text(action.string("label")) }
            }
        } })
}

/** False: it didn't get through, and can be tried again. What is asked no longer needs no second try. */
private suspend fun answer(kind: String, fields: JSONObject): Boolean = try {
    FriendsHost.call(kind, fields)
    true
} catch (_: TimeoutCancellationException) { false }
catch (cancel: CancellationException) { throw cancel }
catch (failure: Exception) { (failure as? FriendsException)?.code == "stale" }

/** The person's own code as the library gives it: `size` rows of `size` squares, eight to a byte, 1 is dark. */
internal fun ownCode(data: JSONObject?): Bitmap? {
    val size = data?.optInt("size")?.takeIf { it in 21..177 } ?: return null
    val squares = runCatching { Base64.decode(data.string("squares"), Base64.DEFAULT) }.getOrNull() ?: return null
    if (squares.size < (size * size + 7) / 8) return null
    val edge = 4
    val wide = size + 2 * edge
    // Every square gets the same number of pixels, so that none is wider than its neighbour.
    val each = maxOf(1, 1024 / wide)
    val side = wide * each
    val pixels = IntArray(side * side) { at ->
        val x = at % side / each - edge
        val y = at / side / each - edge
        val bit = y * size + x
        if (x in 0 until size && y in 0 until size && squares[bit / 8].toInt() shr (7 - bit % 8) and 1 == 1) android.graphics.Color.BLACK else android.graphics.Color.WHITE
    }
    return Bitmap.createBitmap(pixels, side, side, Bitmap.Config.ARGB_8888)
}

/** On a contact's page, below whether they were checked: the two ways to do it. */
@Composable
internal fun CompareChoices(chat: String, title: String, verification: JSONObject, enabled: Boolean) {
    val context = LocalContext.current
    val compare = LocalCompare.current
    val scope = rememberCoroutineScope()
    var scanning by remember(chat) { mutableStateOf(false) }
    var looking by remember(chat) { mutableStateOf(false) }
    var outcome by remember(chat) { mutableStateOf<JSONObject?>(null) }
    var failed by remember(chat) { mutableStateOf<String?>(null) }
    val camera = remember { context.packageManager.hasSystemFeature(PackageManager.FEATURE_CAMERA_ANY) }
    if (scanning) FriendsScanner({ scanning = false }, anyCode = true) { found ->
        scanning = false
        looking = true
        failed = null
        scope.launch {
            val said = scanContact(found, chat)
            looking = false
            when {
                !said?.string("title").isNullOrBlank() -> outcome = said
                said == null && readScan(found.text) is Scan.Friend -> failed = "Couldn’t check this code. Try again."
                // Somebody nobody here knows, or no contact code at all.
                else -> failed = "That isn’t $title’s code. Ask them to open My QR code in SZ Chat, and scan that."
            }
        }
    }
    outcome?.let { ScanOutcome(it) { outcome = null } }
    ScanQuestion(verification.optJSONObject("question"))
    failed?.let { Text(it, Modifier.padding(horizontal = Sizes.rowSide, vertical = 4.dp).semantics { liveRegion = LiveRegionMode.Polite },
        fontSize = 13.sp, lineHeight = 18.sp, color = MaterialTheme.colorScheme.error) }
    if (verification.optBoolean("scan") && camera) ContactRow("Scan QR code", tint = MaterialTheme.colorScheme.primary, enabled = enabled && !looking) { scanning = true }
    if (verification.optBoolean("compare")) ContactRow("Compare", tint = MaterialTheme.colorScheme.primary, enabled = enabled) { compare(chat, title) }
}

/** Above the writing field, while the contact has the three words open and the person doesn't. */
@Composable
internal fun CompareLine(waiting: JSONObject?, open: () -> Unit) {
    if (waiting == null) return
    Row(Modifier.fillMaxWidth().background(MaterialTheme.colorScheme.primary.copy(alpha = .12f)).clickable(role = Role.Button, onClick = open)
        .heightIn(min = 44.dp).padding(horizontal = 14.dp, vertical = 8.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
        Text(waiting.string("text"), Modifier.weight(1f), fontSize = 15.sp, lineHeight = 20.sp, color = MaterialTheme.colorScheme.onSurface)
        Text(waiting.optJSONObject("action")?.string("label").orEmpty().ifBlank { "Compare" }, fontSize = 15.sp, fontWeight = FontWeight.Medium, color = nearbyInk())
    }
}

/** Being on this page tells the other side that the person is there, so it is only watched while it is on the screen. */
@Composable
private fun compareView(chat: String): JSONObject? {
    val list by FriendsHost.list.collectAsState()
    val ready by FriendsHost.ready.collectAsState()
    val account = list?.optJSONObject("footer")?.string("friends_id").orEmpty()
    var data by remember(account, ready, chat) { mutableStateOf<JSONObject?>(null) }
    val owner = LocalLifecycleOwner.current
    LaunchedEffect(account, ready, chat, owner) {
        if (!ready || account.isEmpty()) return@LaunchedEffect
        owner.repeatOnLifecycle(Lifecycle.State.STARTED) {
            // The words are new each time the page comes back.
            try { watchNativeView("compare", account, JSONObject().put("conversation_id", chat)) { data = it } }
            finally { data = null }
        }
    }
    return data
}

/** Three words that both people should see. The library says what the page shows and what can be chosen. */
@Composable
internal fun ComparePage(chat: String, title: String, back: () -> Unit) {
    val data = compareView(chat)
    val scope = rememberCoroutineScope()
    val round = data?.string("round").orEmpty()
    val state = data?.string("state").orEmpty()
    var busy by remember(chat) { mutableStateOf(false) }
    var failed by remember(chat, round, state) { mutableStateOf(false) }
    val view = LocalView.current
    // The other one may take a while to open it too, and a dark screen would end it.
    DisposableEffect(view) {
        view.keepScreenOn = true
        onDispose { view.keepScreenOn = false }
    }
    fun choose(action: JSONObject) {
        val kind = action.string("action")
        val fields = JSONObject().put("conversation_id", chat)
        when (kind) {
            "compare_answer" -> fields.put("round", round).put("same", action.optBoolean("same"))
            "compare_again" -> Unit
            else -> return
        }
        busy = true
        failed = false
        scope.launch {
            failed = !answer(kind, fields)
            busy = false
        }
    }
    SettingsPage(title.ifBlank { "Compare" }, back) {
        if (data == null) {
            LinearProgressIndicator(Modifier.fillMaxWidth().padding(horizontal = 30.dp, vertical = 24.dp))
            return@SettingsPage
        }
        Column(Modifier.fillMaxWidth().padding(horizontal = 30.dp).padding(top = 20.dp, bottom = 4.dp).semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite },
            Arrangement.spacedBy(8.dp), Alignment.CenterHorizontally) {
            Text(data.string("title"), Modifier.semantics { heading() }, style = Texts.dialogTitle, textAlign = TextAlign.Center,
                color = if (state == "different") MaterialTheme.colorScheme.error else Tones.text.now)
            data.string("text").takeIf { it.isNotBlank() }?.let { Text(it, fontSize = 15.sp, lineHeight = 21.sp, textAlign = TextAlign.Center, color = Tones.textGray.now) }
        }
        val words = data.entries("words")
        if (words.isNotEmpty()) SettingsCard { Column(Modifier.fillMaxWidth().padding(horizontal = Sizes.rowSide, vertical = 10.dp)) {
            words.forEach { word ->
                Row(Modifier.fillMaxWidth().padding(vertical = 10.dp), Arrangement.spacedBy(18.dp), Alignment.CenterVertically) {
                    Text(word.string("emoji"), Modifier.widthIn(min = 48.dp).clearAndSetSemantics {}, fontSize = 38.sp, lineHeight = 46.sp, textAlign = TextAlign.Center)
                    Text(word.string("name"), Modifier.weight(1f), fontSize = 26.sp, lineHeight = 32.sp, fontWeight = FontWeight.Medium, color = Tones.text.now)
                }
            }
        } }
        val actions = data.entries("actions")
        if (actions.isNotEmpty()) Column(Modifier.fillMaxWidth().padding(horizontal = 30.dp), Arrangement.spacedBy(10.dp), Alignment.CenterHorizontally) {
            // All of them look alike: neither answer is the expected one.
            actions.forEach { action ->
                FilledTonalButton({ choose(action) }, Modifier.widthIn(max = 420.dp).fillMaxWidth().heightIn(min = 50.dp), enabled = !busy) {
                    Text(action.string("label"), fontSize = 16.sp, textAlign = TextAlign.Center)
                }
            }
            if (failed) Text("Couldn’t send that. Try again.", Modifier.semantics { liveRegion = LiveRegionMode.Polite }, color = MaterialTheme.colorScheme.error)
        }
    }
}
