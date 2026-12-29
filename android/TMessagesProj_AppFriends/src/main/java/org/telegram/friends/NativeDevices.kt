package org.telegram.friends

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import app.shenzhen.friends.plugin.FriendsException
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.json.JSONObject

internal data class DeviceIntent(val name: String, val fields: JSONObject = JSONObject())

private val joinIdentifier = Regex("[0-9a-f]{32}")
private val deviceIdentifier = Regex("d_[0-9a-f]{16}")

// Use only the device actions and fields understood by this page.
internal fun deviceIntent(action: JSONObject, owner: String = ""): DeviceIntent? {
    val name = action.string("action")
    val fields = JSONObject()
    when (name) {
        "approve_join", "deny_join" -> {
            val id = action.string("join_id")
            if (id != owner || !joinIdentifier.matches(id)) return null
            fields.put("join_id", id)
        }
        "revoke_device" -> {
            val id = action.string("device_id")
            if (id != owner || !deviceIdentifier.matches(id) || action.optJSONObject("confirm") == null) return null
            fields.put("device_id", id)
        }
        "join_profile" -> {
            val id = action.string("friends_id").trim()
            if (id.isEmpty() || id.length > 128) return null
            fields.put("friends_id", id)
        }
        "copy_from_devices" -> {
            val id = action.string("device_id")
            if (id.isNotEmpty() && !deviceIdentifier.matches(id)) return null
            if (id.isNotEmpty()) fields.put("device_id", id)
            if (action.optBoolean("stop")) fields.put("stop", true)
        }
        "cancel_join" -> Unit
        "reset_friends" -> {
            if (action.string("then") != "open_join" || action.optJSONObject("confirm") == null) return null
            fields.put("confirm", "reset")
        }
        else -> return null
    }
    return DeviceIntent(name, fields)
}

/** The states of linking this device in which it can go on. */
internal val JOINING = setOf("waiting", "checking", "wrong_code", "not_reached", "denied", "expired", "too_many_attempts")

private data class DeviceConfirmation(val words: JSONObject, val intent: DeviceIntent, val openJoin: Boolean = false)

@Composable
internal fun NativeDevices(profile: JSONObject?, settings: JSONObject?, link: Boolean = false, back: () -> Unit) {
    val join = nativeView("join")
    val list by FriendsHost.list.collectAsState()
    val ready by FriendsHost.ready.collectAsState()
    val devices = profile?.optJSONObject("devices")
    val inactive = profile?.optJSONObject("id")?.string("state") == "waiting"
    val joinOffer = settings?.optJSONObject("join") ?: list?.optJSONObject("join")
    val account = list?.optJSONObject("footer")?.string("friends_id")
    val requests = list?.entries("join_requests").orEmpty()
    val focus = LocalFocusManager.current
    val scope = rememberCoroutineScope()
    var linking by remember { mutableStateOf(link) }
    var busy by remember { mutableStateOf(false) }
    var failure by remember { mutableStateOf<String?>(null) }
    var confirmation by remember(account) { mutableStateOf<DeviceConfirmation?>(null) }
    var renaming by remember(account) { mutableStateOf<JSONObject?>(null) }
    val joinState = join?.string("state")

    fun submit(intent: DeviceIntent, done: () -> Unit = {}) {
        if (busy || !ready) return
        val owner = account
        focus.clearFocus()
        failure = null
        busy = true
        scope.launch {
            try {
                val current = FriendsHost.list.value?.optJSONObject("footer")?.string("friends_id")
                check(FriendsHost.ready.value && current == owner)
                if (intent.name == "approve_join" || intent.name == "deny_join") {
                    check(FriendsHost.list.value?.entries("join_requests").orEmpty().any { row ->
                        row.string("join_id") == intent.fields.string("join_id") &&
                            row.entries("actions").any { it.string("action") == intent.name }
                    })
                }
                FriendsHost.call(intent.name, intent.fields)
                done()
            } catch (_: TimeoutCancellationException) {
                failure = "The device didn’t respond. Try again."
            } catch (cancel: CancellationException) {
                throw cancel
            } catch (error: Exception) {
                failure = when ((error as? FriendsException)?.code) {
                    "id_is_yours" -> "That’s this device’s Friends ID."
                    "invalid", "invalid_field", "invalid_id", "invalid_friends_id" -> "Check what you entered and try again."
                    "not_found" -> "This device or request is no longer available."
                    "not_allowed" -> "This action is no longer available."
                    else -> "Couldn’t complete that action. Try again."
                }
            } finally {
                busy = false
            }
        }
    }

    fun closeJoin() {
        failure = null
        // Whoever came for this alone goes back to where they were.
        if (link) back() else linking = false
    }

    var query by remember { mutableStateOf("") }
    BackHandler(enabled = linking, onBack = ::closeJoin)
    PageChange(linking, { _, to -> !to }, "Link a device") { joining ->
        Column(Modifier.fillMaxSize()) {
            Header(if (joining) join?.string("title").orEmpty().ifBlank { "Link a device" } else "Devices",
                back = if (joining) ::closeJoin else back)
            Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(18.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp)) {
                if (joining) {
                    if (join == null) Text("Loading…")
                    else DeviceJoin(join, ready && !busy, ::submit, ::closeJoin)
                } else {
                    if (devices == null && profile == null) Text("Loading devices…")
                    if (requests.isNotEmpty()) {
                        DeviceHeading("Link requests")
                        for (request in requests) key(request.string("join_id"), request.string("state")) {
                            DeviceApproval(request, ready && !busy, ::submit)
                            HorizontalDivider()
                        }
                    }
                    if (devices != null) {
                        DeviceHeading(devices.string("title").ifBlank { "Your devices" })
                        val rows = devices.entries("rows")
                        val shown = rows.filter { found(query, it.string("name"), it.string("title")) }
                        ListSearch(query, rows.size) { query = it }
                        if (shown.isEmpty() && rows.isNotEmpty()) NothingFound()
                        for (row in shown) {
                            DeviceRow(row, ready && !busy,
                                rename = { renaming = row },
                                remove = {
                                    val action = row.optJSONObject("remove")
                                    val words = action?.optJSONObject("confirm")
                                    val intent = action?.let { deviceIntent(it, row.string("device_id")) }
                                    if (words != null && intent != null && !row.optBoolean("this_computer")) {
                                        confirmation = DeviceConfirmation(words, intent)
                                    }
                                })
                            HorizontalDivider()
                        }
                        devices.optJSONObject("files")?.let { files ->
                            val action = files.optJSONObject("action")
                            val intent = action?.let { deviceIntent(it) }?.takeIf { it.name == "copy_from_devices" }
                            Row(Modifier.findable(files.string("label")).fillMaxWidth(), Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
                                Text(files.string("label"), Modifier.weight(1f), color = MaterialTheme.colorScheme.onSurfaceVariant)
                                if (intent != null) TextButton({ submit(intent) }, enabled = ready && !busy) { Text(action.string("label")) }
                            }
                        }
                        devices.optJSONObject("only_here")?.string("label")?.takeIf { it.isNotBlank() }?.let {
                            Text(it, color = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                        val own = account.orEmpty().removePrefix("@")
                        if (devices.optJSONObject("add") != null && own.isNotBlank()) {
                            DeviceHeading("Link another device")
                            Text("On your other device, choose Use my existing profile and enter your Friends ID, \u2066@$own\u2069." +
                                if (inactive) " Your ID isn’t active yet, so keep both devices next to each other." else "",
                                color = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                    }
                    when {
                        joinState in JOINING ->
                            Button(onClick = { linking = true }, modifier = Modifier.findable("Continue linking").fillMaxWidth()) {
                                Text("Continue linking")
                            }
                        joinOffer != null -> {
                            val action = joinOffer.optJSONObject("action")
                            if (action != null) {
                                OutlinedButton(onClick = {
                                    if (action.string("action") == "open_join") linking = true
                                    else {
                                        val words = action.optJSONObject("confirm")
                                        val intent = deviceIntent(action)
                                        if (words != null && intent?.name == "reset_friends")
                                            confirmation = DeviceConfirmation(words, intent, openJoin = true)
                                    }
                                }, enabled = ready && !busy, modifier = Modifier.findable(action.string("label").ifBlank { "Use my existing profile" }).fillMaxWidth()) {
                                    Text(action.string("label").ifBlank { "Use my existing profile" })
                                }
                            }
                        }
                    }
                }
                failure?.let {
                    Text(it, color = MaterialTheme.colorScheme.error,
                        modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite })
                }
            }
        }
    }

    confirmation?.let { pending ->
        val words = pending.words
        AlertDialog(onDismissRequest = { confirmation = null },
            title = { Text(words.string("title")) },
            text = { Column {
                Text(words.string("body"))
                val action = words.optJSONObject("files")?.optJSONObject("action")
                val copy = action?.let { deviceIntent(it) }?.takeIf { it.name == "copy_from_devices" }
                if (copy != null) TextButton({ confirmation = null; submit(copy) }, enabled = ready && !busy) { Text(action.string("label")) }
            } },
            dismissButton = { TextButton(onClick = { confirmation = null }) { Text(words.string("cancel_label").ifBlank { "Cancel" }) } },
            confirmButton = {
                TextButton(onClick = {
                    confirmation = null
                    submit(pending.intent) { if (pending.openJoin) linking = true }
                }, enabled = ready && !busy) {
                    Text(words.string("confirm_label"), color = MaterialTheme.colorScheme.error)
                }
            })
    }
    val row = renaming
    val options = row?.optJSONObject("rename")
    if (row != null && options != null) {
        val limit = options.optInt("max_bytes", 64).coerceIn(1, 256)
        var value by remember(row.string("device_id")) { mutableStateOf(row.string("name")) }
        val name = value.trim()
        AlertDialog(onDismissRequest = { if (!busy) renaming = null },
            title = { Text("Rename this device") },
            text = {
                OutlinedTextField(value, { if (it.toByteArray().size <= limit) value = it }, singleLine = true,
                    label = { Text(options.string("placeholder").ifBlank { "Device name" }) }, enabled = !busy)
            },
            dismissButton = { TextButton(onClick = { renaming = null }, enabled = !busy) { Text("Cancel") } },
            confirmButton = {
                TextButton(onClick = {
                    if (devices?.entries("rows").orEmpty().any {
                            it.string("device_id") == row.string("device_id") && it.optBoolean("this_computer") &&
                                it.optJSONObject("rename") != null
                        }) submit(DeviceIntent("rename_device", JSONObject().put("name", name))) { renaming = null }
                }, enabled = ready && !busy && name.isNotBlank() && name != row.string("name")) {
                    Text(options.string("button_label").ifBlank { "Save" })
                }
            })
    }
}

@Composable
private fun DeviceHeading(text: String) {
    if (text.isNotBlank()) Text(text, Modifier.findable(text), style = MaterialTheme.typography.titleMedium,
        fontWeight = FontWeight.Medium, color = MaterialTheme.colorScheme.primary)
}

@Composable
private fun DeviceRow(row: JSONObject, enabled: Boolean, rename: () -> Unit, remove: () -> Unit) {
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
            Text(row.string("name"), style = MaterialTheme.typography.bodyLarge)
            Text(row.string("detail"), color = MaterialTheme.colorScheme.onSurfaceVariant,
                style = MaterialTheme.typography.bodyMedium)
        }
        connection(row.optJSONObject("route"))?.let { RouteIndicator(it) }
        if (row.optBoolean("this_computer")) {
            row.optJSONObject("rename")?.let { action ->
                TextButton(onClick = rename, enabled = enabled) { Text(action.string("label")) }
            }
        } else row.optJSONObject("remove")?.let { action ->
            TextButton(onClick = remove, enabled = enabled) {
                Text(action.string("label"), color = MaterialTheme.colorScheme.error)
            }
        }
    }
}

@Composable
private fun DeviceApproval(
    row: JSONObject, enabled: Boolean, submit: (DeviceIntent, () -> Unit) -> Unit,
) {
    val id = row.string("join_id")
    var sent by remember { mutableStateOf(false) }
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Text(row.string("title"), style = MaterialTheme.typography.titleMedium)
        Text(row.string("subtitle"), color = MaterialTheme.colorScheme.onSurfaceVariant)
        if (row.string("state") == "approved") {
            row.string("code").takeIf(String::isNotBlank)?.let { code ->
                Text(code, style = MaterialTheme.typography.headlineMedium.leftToRight(), fontWeight = FontWeight.Medium,
                    modifier = Modifier.semantics {
                        contentDescription = row.string("code_accessibility_label").ifBlank { code }
                    })
            }
            row.string("code_note").takeIf(String::isNotBlank)?.let { Text(it) }
        }
        for (action in row.entries("actions")) {
            val intent = deviceIntent(action, id) ?: continue
            key(action.string("action")) {
                val arm = action.optJSONObject("arm")
                var armed by remember { mutableStateOf(false) }
                LaunchedEffect(armed) {
                    if (armed) {
                        delay((arm?.optInt("seconds", 4) ?: 4).coerceIn(1, 10) * 1000L)
                        armed = false
                    }
                }
                val label = if (armed) arm?.string("label").orEmpty() else action.string("label")
                val act = {
                    if (arm != null && !armed) armed = true
                    else submit(intent) { sent = true }
                }
                if (intent.name == "approve_join") Button(onClick = act, enabled = enabled && !sent) { Text(label) }
                else TextButton(onClick = act, enabled = enabled && !sent) { Text(label) }
            }
        }
    }
}

@Composable
private fun DeviceJoin(
    join: JSONObject, enabled: Boolean, submit: (DeviceIntent, () -> Unit) -> Unit, done: () -> Unit,
) {
    val state = join.string("state")
    val owner = join.string("friends_id")
    var id by remember { mutableStateOf("") }
    var code by remember(owner) { mutableStateOf("") }
    var scanning by remember { mutableStateOf(false) }
    if (scanning) FriendsScanner(onCancel = { scanning = false }, onText = {
        scanning = false
        id = it.text
    })

    val message = when (state) {
        "idle" -> "Enter the Friends ID from your other device."
        "waiting" -> "Approve on your other device, then enter the code it shows."
        "checking" -> "Checking the code…"
        "joined" -> "Your friends and chats appear here while both devices are on."
        else -> join.string("message")
    }
    if (message.isNotBlank()) Text(message)
    join.string("hint").takeIf(String::isNotBlank)?.let { Text(it, color = MaterialTheme.colorScheme.onSurfaceVariant) }
    connection(join.optJSONObject("route"))?.let { RouteIndicator(it) }
    join.optJSONObject("id_field")?.let { field ->
        OutlinedTextField(id, { if (it.length <= 128) id = it }, Modifier.fillMaxWidth(),
            textStyle = LocalTextStyle.current.leftToRight(), label = { Text(field.string("placeholder").ifBlank { "Friends ID" }) },
            singleLine = true, enabled = enabled,
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Ascii, autoCorrectEnabled = false))
        OutlinedButton(onClick = { scanning = true }, modifier = Modifier.fillMaxWidth(), enabled = enabled) {
            Text("Scan ID or QR code")
        }
        val intent = deviceIntent(JSONObject().put("action", "join_profile").put("friends_id", id.trim().removePrefix("@")))
        Button(onClick = { intent?.let { submit(it) {} } }, enabled = enabled && intent != null,
            modifier = Modifier.fillMaxWidth()) {
            Text(field.string("button"))
        }
    }
    join.optJSONObject("code_field")?.let { field ->
        val size = field.optInt("length", 8).coerceIn(1, 16)
        val editable = enabled && field.optBoolean("enabled")
        OutlinedTextField(code, { code = joinCode(it, size) }, Modifier.fillMaxWidth(),
            label = { Text(field.string("placeholder").ifBlank { "Link code" }) },
            singleLine = true, enabled = editable, keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number))
        Button(onClick = {
            submit(DeviceIntent("enter_join_code", JSONObject().put("code", code))) { code = "" }
        }, enabled = editable && code.length == size, modifier = Modifier.fillMaxWidth()) {
            Text(field.string("button"))
        }
    }
    join.string("error").takeIf(String::isNotBlank)?.let {
        Text(it, color = MaterialTheme.colorScheme.error,
            modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite })
    }
    for (action in join.entries("actions")) {
        val intent = deviceIntent(action)?.takeIf { it.name == "cancel_join" || it.name == "join_profile" }
            ?: continue
        TextButton(onClick = { submit(intent) {} }, enabled = enabled) { Text(action.string("label")) }
    }
    if (state == "joined") Button(onClick = done, modifier = Modifier.fillMaxWidth()) { Text("Done") }
}

internal fun joinCode(value: String, limit: Int): String =
    value.filter { it in '0'..'9' }.take(limit)
