package org.telegram.friends

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.widget.Toast
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch

internal data class ConnectionCode(val id: String, val source: String, val name: String, val code: String,
    val key: String, val endpoint: String?, val relay: String?, val direct: List<String>?)

internal sealed interface Scan {
    data class Connect(val code: ConnectionCode) : Scan
    data class Friend(val id: String) : Scan
    data class Link(val address: String) : Scan
    /** Lets this phone read a feedback channel. */
    data class Channel(val name: String) : Scan
    data object Other : Scan
}

private const val CONNECT = "szchat://connect?"
private val sourceId = Regex("[A-Za-z0-9][A-Za-z0-9._-]{0,127}")
private val connectSecret = Regex("[0-9a-f]{32}")
// Only their shape. The library checks them itself.
private val identityKey = Regex("[A-Za-z0-9._~:=+/-]{16,256}")
private val endpointId = Regex("[A-Za-z0-9_-]{43}")
private val relayAddress = Regex("https://[!-~]{1,192}")
private val directAddress = Regex("""(\d{1,3}(\.\d{1,3}){3}|\[[0-9A-Fa-f:.]{2,45}\]):\d{1,5}""")
private val requiredFields = setOf("v", "id", "source", "name", "code", "key")
private val optionalFields = setOf("endpoint", "relay", "direct")

// Only known fields, once each. Anything else is not a connection code.
private fun connectionCode(text: String): ConnectionCode? {
    if (!text.startsWith(CONNECT) || text.length > 4096) return null
    val fields = mutableMapOf<String, String>()
    for (part in text.removePrefix(CONNECT).split('&')) {
        if (fields.put(part.substringBefore('=', ""), Uri.decode(part.substringAfter('='))) != null) return null
    }
    if (fields.keys - optionalFields != requiredFields || fields["v"] != "1") return null
    val endpoint = fields["endpoint"]
    val relay = fields["relay"]
    val direct = fields["direct"]?.also { if (it.length > 400) return null }?.split(',')
    if (endpoint?.let(endpointId::matches) == false || relay?.let(relayAddress::matches) == false ||
        direct != null && (direct.size > 6 || !direct.all(directAddress::matches))) return null
    // The addresses lead nowhere without it.
    if (endpoint == null && (relay != null || direct != null)) return null
    val id = scannedQrId(fields.getValue("id")) ?: return null
    val name = fields.getValue("name").trim()
    if (!sourceId.matches(fields.getValue("source")) || !connectSecret.matches(fields.getValue("code")) ||
        !identityKey.matches(fields.getValue("key")) || !validGroupTitle(name) || '\uFFFD' in name) return null
    return ConnectionCode(id, fields.getValue("source"), name, fields.getValue("code"), fields.getValue("key"),
        endpoint, relay, direct)
}

private const val CHANNEL = "szchat://channel?"
private val channelKey = Regex("[A-Za-z0-9_-]{43}")

// The library reads the link itself. This is for the question, and to refuse what it would.
private fun channelName(text: String): String? {
    if (!text.startsWith(CHANNEL) || text.length > 2048) return null
    val fields = mutableMapOf<String, String>()
    for (part in text.removePrefix(CHANNEL).split('&')) {
        if (fields.put(part.substringBefore('=', ""), Uri.decode(part.substringAfter('='))) != null) return null
    }
    if (fields.keys != setOf("v", "host", "name", "key") || fields["v"] != "1") return null
    val host = Uri.parse(fields.getValue("host"))
    val name = fields.getValue("name")
    val named = name.isNotBlank() && name == name.trim() && name.codePointCount(0, name.length) <= 64 && '\uFFFD' !in name &&
        name.none { it.isISOControl() || it.category == CharCategory.FORMAT }
    return name.takeIf { named && host.scheme == "https" && !host.host.isNullOrBlank() && channelKey.matches(fields.getValue("key")) }
}

internal fun readScan(text: String): Scan {
    scannedQrId(text)?.let { return Scan.Friend(it) }
    connectionCode(text)?.let { return Scan.Connect(it) }
    channelName(text)?.let { return Scan.Channel(it) }
    val address = text.trim()
    val plain = address.none { it.isWhitespace() || it.isISOControl() || it.category == CharCategory.FORMAT }
    val uri = Uri.parse(address)
    return if (plain && uri.scheme.equals("https", true) && !uri.host.isNullOrBlank()) Scan.Link(address)
        else Scan.Other
}

/** Opens the scanner from any top bar. */
internal val LocalScan = compositionLocalOf<(() -> Unit)?> { null }

@Composable
internal fun ScanButton() {
    LocalScan.current?.let { TelegramButton(R.drawable.scan_code, "Scan QR code", onClick = it) }
}

/** A connection code that another app opened as a link. */
internal object ScanLinks {
    val opened = MutableStateFlow<String?>(null)
    fun open(intent: Intent?) {
        val link = intent?.data ?: return
        if (intent.action != Intent.ACTION_VIEW || link.scheme != "szchat" ||
            intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY != 0) return
        opened.value = link.toString()
    }
}

/** What a scanned code asks for. Nothing happens before the person chooses. */
@Composable
internal fun ScannedCode(text: String, ready: Boolean, plugins: PluginStore, connecting: (String) -> Unit, close: () -> Unit) {
    val scan = remember(text) { readScan(text) }
    when {
        // While the app starts, it can't tell yet whether it is able to connect.
        scan is Scan.Connect && (!ready || appsInFolders()) -> ConnectApp(scan.code, ready, plugins, connecting, close)
        scan is Scan.Link -> OpenLink(scan.address, close)
        else -> {
            val context = LocalContext.current
            AlertDialog(onDismissRequest = close, properties = folderDialog,
                title = { Text("SZ Chat can’t use this code.") },
                confirmButton = { TextButton({ copy(context, text); close() }) { Text("Copy") } },
                dismissButton = { TextButton(close) { Text("Close") } })
        }
    }
}

private fun copy(context: Context, text: String) {
    copyPrivateText(context, "QR code", text)
    // Newer versions of Android show what was copied.
    if (Build.VERSION.SDK_INT < 33) Toast.makeText(context, "Copied", Toast.LENGTH_SHORT).show()
}

@Composable
private fun OpenLink(address: String, close: () -> Unit) {
    val context = LocalContext.current
    AlertDialog(onDismissRequest = close, properties = folderDialog, title = { Text("Open this link?") },
        text = {
            SelectionContainer { Text(address, Modifier.heightIn(max = 260.dp).verticalScroll(rememberScrollState())) }
        },
        confirmButton = { TextButton({
            openLink(context, address)
            close()
        }) { Text("Open") } },
        dismissButton = { Row {
            TextButton(close) { Text("Cancel") }
            TextButton({ copy(context, address); close() }) { Text("Copy") }
        } })
}

@Composable
private fun ConnectApp(code: ConnectionCode, ready: Boolean, plugins: PluginStore, connecting: (String) -> Unit, close: () -> Unit) {
    val scope = rememberCoroutineScope()
    var busy by remember(code) { mutableStateOf(false) }
    var failed by remember(code) { mutableStateOf(false) }
    AlertDialog(onDismissRequest = { if (!busy) close() }, properties = folderDialog,
        title = { Text("Connect ${code.name}?") },
        text = { Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Text("Its chats will appear in SZ Chat, in their own tab.")
            if (failed) Text("Couldn’t connect. Show a new code and scan it again.",
                Modifier.semantics { liveRegion = LiveRegionMode.Polite }, color = MaterialTheme.colorScheme.error)
        } },
        confirmButton = { TextButton(enabled = ready && !busy, onClick = {
            busy = true
            failed = false
            scope.launch {
                try {
                    plugins.connect(code)
                    connecting(code.source)
                } catch (cancel: CancellationException) { throw cancel }
                catch (_: Exception) { failed = true }
                finally { busy = false }
            }
        }) { Text("Connect") } },
        dismissButton = { TextButton(close, enabled = !busy) { Text("Cancel") } })
}

/** From the person's yes until the app's folder is there. */
@Composable
internal fun AppConnection(source: String, plugins: PluginStore, scan: () -> Unit, open: (String) -> Unit, close: () -> Unit) {
    val link = plugins.connection(source)
    val app = plugins.connectedApp(source)
    LaunchedEffect(app?.id) { app?.let { plugins.forget(source); open(it.id) } }
    if (app != null) return
    // Keeps its name if the library already dropped the connection.
    val name = remember(source) { link?.name ?: source }
    if (link != null && (link.waiting || link.status == "connected")) {
        AlertDialog(onDismissRequest = close, properties = folderDialog, title = { Text("Connecting $name…") },
            text = { Column(verticalArrangement = Arrangement.spacedBy(16.dp)) {
                Text("Keep the code open on the other screen. This can take a minute.")
                LinearProgressIndicator(Modifier.fillMaxWidth())
            } }, confirmButton = { TextButton(close) { Text("Hide") } })
    } else {
        fun done(next: () -> Unit) { plugins.forget(source); next() }
        AlertDialog(onDismissRequest = { done(close) }, properties = folderDialog, title = { Text("$name didn’t connect") },
            text = { Text("Show a new code and scan it again.") },
            confirmButton = { TextButton({ done { close(); scan() } }) { Text("Scan again") } },
            dismissButton = { TextButton({ done(close) }) { Text("Close") } })
    }
}
