package org.telegram.friends

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.provider.Settings
import android.widget.Toast
import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.*
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.*
import app.shenzhen.friends.embed.SZFriends
import app.shenzhen.friends.home.FriendsHome
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.*
import org.json.JSONObject

/** One protocol subscription for the lifetime of this screen and account. */
@Composable
internal fun nativeView(view: String): JSONObject? {
    val list by FriendsHost.list.collectAsState()
    val ready by FriendsHost.ready.collectAsState()
    val account = list?.optJSONObject("footer")?.string("friends_id").orEmpty()
    var data by remember(account, ready, view) { mutableStateOf<JSONObject?>(null) }
    LaunchedEffect(account, ready, view) {
        if (!ready || account.isEmpty()) return@LaunchedEffect
        watchNativeView(view, account) { data = it }
    }
    return data
}

internal suspend fun watchNativeView(view: String, account: String, accept: (JSONObject) -> Unit) = coroutineScope {
    while (isActive) {
        var subscription: String? = null
        try {
            withContext(NonCancellable) {
                val routed = FriendsHost.request(FriendsHost.HOST, "subscribe", JSONObject().put("view", view))
                val id = routed.reply.optJSONObject("result")?.string("subscription")
                if (id.isNullOrBlank()) return@withContext
                subscription = id
                fun update(frame: JSONObject) {
                    if (FriendsHost.list.value?.optJSONObject("footer")?.string("friends_id") == account)
                        frame.optJSONObject("data")?.let(accept)
                }
                routed.snapshot?.let(::update)
                FriendsHost.watch(id, ::update)
            }
            if (subscription == null) break
            awaitCancellation()
        } catch (cancel: CancellationException) {
            throw cancel
        } catch (_: Exception) {
            delay(1500)
        } finally {
            subscription?.let { id ->
                FriendsHost.unwatch(id)
                withContext(NonCancellable) {
                    runCatching { FriendsHost.call("unsubscribe", JSONObject().put("subscription", id), 2000) }
                }
            }
        }
    }
}

@Composable
internal fun ChatSettings(back: () -> Unit, profile: () -> Unit, appearance: () -> Unit, updates: () -> Unit,
                          devices: () -> Unit, notifications: () -> Unit, storage: () -> Unit, mesh: () -> Unit, folders: () -> Unit, assistant: () -> Unit,
                          phoneAssistant: () -> Unit, translation: () -> Unit, privacy: () -> Unit, lock: () -> Unit, calls: () -> Unit) {
    val context = LocalContext.current
    val list by FriendsHost.list.collectAsState()
    val footer = list?.optJSONObject("footer")
    val id = footer?.string("friends_id").orEmpty()
    // Until the host has confirmed a new ID it could still become another, so nobody gets to see it.
    val given = id.isNotEmpty() && idReady(footer)
    val waiting = nativeView("profile")?.optJSONObject("id")?.takeIf { it.string("state") in setOf("waiting", "setting_up") }
    var qr by remember(id) { mutableStateOf(false) }
    Column(Modifier.fillMaxSize()) {
        Header("Settings", back = back) { ThemeToggle() }
        Column(Modifier.verticalScroll(rememberScrollState())) {
            Row(Modifier.fillMaxWidth().clickable(onClickLabel = "Edit profile", onClick = profile)
                .padding(horizontal = 16.dp, vertical = 18.dp), verticalAlignment = Alignment.CenterVertically) {
                FriendsAvatar(footer?.optJSONObject("avatar"), 64.dp)
                Column(Modifier.weight(1f).padding(horizontal = 14.dp)) {
                    Text(footer?.string("name").orEmpty().ifBlank { "My profile" }, fontSize = 20.sp,
                        fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    if (given) Text("@$id", color = MaterialTheme.colorScheme.primary, fontSize = 15.sp, style = LocalTextStyle.current.leftToRight())
                    else footer?.string("id_label")?.takeIf(String::isNotBlank)?.let {
                        Text(it, color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 15.sp)
                    }
                }
                if (given) TelegramButton(R.drawable.msg_qrcode, "My QR code") { qr = true }
            }
            waiting?.string("note")?.takeIf(String::isNotBlank)?.let {
                Text(it, Modifier.padding(start = 16.dp, end = 16.dp, bottom = 16.dp), color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 14.sp)
            }
            HorizontalDivider(thickness = 0.5.dp)
            SettingsLink(R.drawable.msg_edit, "Edit profile", profile)
            if ("calls.direct" in FriendsHost.helperCapabilities()) SettingsLink(R.drawable.msg_calls, "Calls", calls)
            SettingsLink(R.drawable.msg_notifications, "Notifications and sounds", notifications)
            SettingsLink(R.drawable.msg_permissions, "Privacy", privacy)
            SettingsLink(R.drawable.msg_secret, "App lock", lock)
            SettingsLink(R.drawable.msg_newphone, "Devices", devices)
            SettingsLink(R.drawable.msg_filled_storageusage, "Data and storage", storage)
            if ("mesh.relay" in FriendsHost.helperCapabilities()) SettingsLink(R.drawable.msg_link, "Help people nearby", mesh)
            AppearanceLink(appearance)
            if (Translation.offered) SettingsLink(R.drawable.msg_translate, "Translation", translation)
            if ("chat.folders" in FriendsHost.helperCapabilities()) {
                SettingsLink(R.drawable.msg_folders, "Chat folders", folders)
                SettingsLink(R.drawable.msg_bot, "Assistant", assistant)
            }
            val assistantAvailable by produceState(false) { value = PhoneAssistant.available(context.applicationContext) }
            if (assistantAvailable) SettingsLink(R.drawable.msg_bot, "Phone assistant", phoneAssistant)
            if (Feedback.available) {
                val activity = androidx.activity.compose.LocalActivity.current
                val button = FeedbackButton.of(context)
                SettingsLink(R.drawable.feedback, "Send feedback", { activity?.let { Feedback.open(it, "Settings") } })
                Preference("Feedback button", button.shown, "A small tab at the edge of the screen", button::show)
            }
            if (BuildConfig.UPDATE_ENABLED) UpdateLink(updates)
        }
    }
    val bitmap by key(id) { produceState<android.graphics.Bitmap?>(null, id, given) {
        if (given) value = withContext(Dispatchers.Default) { runCatching { friendsIdBitmap(id) }.getOrNull() }
    } }
    LaunchedEffect(given) { if (!given) qr = false }
    if (qr && given) ProfileCode(id, bitmap) { qr = false }
}

internal fun idReady(footer: JSONObject?) = footer?.optBoolean("id_ready", true) != false

@Composable
private fun ProfileCode(id: String, bitmap: android.graphics.Bitmap?, close: () -> Unit) {
    val context = LocalContext.current
    AlertDialog(onDismissRequest = close, title = { Text("@$id", style = LocalTextStyle.current.leftToRight()) }, text = {
        bitmap?.let { Image(it.asImageBitmap(), "My QR code", Modifier.fillMaxWidth().aspectRatio(1f)) }
    }, confirmButton = {
        TextButton(onClick = {
            context.getSystemService(ClipboardManager::class.java)?.setPrimaryClip(ClipData.newPlainText("Username", id))
            close()
        }) { Text("Copy username") }
    }, dismissButton = { TextButton(onClick = close) { Text("Close") } })
}

@Composable
private fun SettingsLink(icon: Int, title: String, open: () -> Unit, destructive: Boolean = false) {
    val colors = MaterialTheme.colorScheme
    Row(Modifier.fillMaxWidth().clickable(onClick = open).heightIn(min = 58.dp).padding(horizontal = 18.dp),
        verticalAlignment = Alignment.CenterVertically) {
        Icon(painterResource(icon), null, Modifier.size(26.dp), tint = if (destructive) colors.error else colors.primary)
        Text(title, Modifier.weight(1f).padding(start = 20.dp), fontSize = 17.sp,
            color = if (destructive) colors.error else colors.onSurface)
    }
    HorizontalDivider(Modifier.padding(start = 64.dp), thickness = 0.5.dp)
}

@Composable
internal fun Preference(title: String, value: Boolean, note: String = "", set: (Boolean) -> Unit) {
    Row(Modifier.fillMaxWidth().toggleable(value, role = Role.Switch, onValueChange = set)
        .heightIn(min = 58.dp).padding(horizontal = 18.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f).padding(end = 16.dp)) {
            Text(title, fontSize = 17.sp)
            if (note.isNotBlank()) Text(note, fontSize = 14.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        Switch(value, onCheckedChange = null)
    }
}

@Composable
internal fun settingsAction(): (String, JSONObject) -> Unit {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    return { action, fields ->
        scope.launch {
            try { FriendsHost.call(action, fields) }
            catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { Toast.makeText(context, "Couldn’t save changes", Toast.LENGTH_SHORT).show() }
        }
    }
}

@Composable
internal fun AlertSettings(settings: JSONObject?, back: () -> Unit) {
    val context = LocalContext.current
    val block = settings?.optJSONObject("notifications")
    val run = settingsAction()
    Column(Modifier.fillMaxSize()) {
        Header("Notifications and sounds", back = back)
        Column(Modifier.verticalScroll(rememberScrollState())) {
            for (field in listOf("enabled", "preview", "mobile_data")) {
                val option = block?.optJSONObject(field) ?: continue
                val note = when (field) {
                    "preview" -> "When off, alerts show only the sender."
                    "mobile_data" -> "Allow mobile data even when Wi-Fi is connected."
                    else -> option.string("note")
                }
                Preference(option.string("label").asLabel(), option.optBoolean("value"), note) {
                    run("set_notifications", JSONObject().put(field, it))
                }
            }
            BackgroundSettings()
            SettingsLink(R.drawable.msg_notifications, "Android notification settings", {
                val intent = Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS)
                    .putExtra(Settings.EXTRA_APP_PACKAGE, context.packageName)
                if (intent.resolveActivity(context.packageManager) != null) context.startActivity(intent)
            })
        }
    }
}

/** What the assistant built into the phone may do here. */
@Composable
internal fun PhoneAssistantSettings(account: String, back: () -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var saving by remember { mutableStateOf(false) }
    val access = PhoneAssistant.access(context, account)
    fun set(next: AssistantAccess) {
        if (saving || account.isBlank()) return
        saving = true
        scope.launch {
            try { PhoneAssistant.set(context.applicationContext, account, next) }
            catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { Toast.makeText(context, "Couldn’t save changes", Toast.LENGTH_SHORT).show() }
            finally { saving = false }
        }
    }
    Column(Modifier.fillMaxSize()) {
        Header("Phone assistant", back = back)
        Column(Modifier.verticalScroll(rememberScrollState())) {
            Text("Choose what the assistant on your phone can do in SZ Chat when you ask it. Not every assistant works with SZ Chat yet.",
                Modifier.padding(18.dp), color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 15.sp)
            Preference("Find chats, message and call", access.use,
                "It sees the names of your friends and groups, and sends messages without asking you again. You confirm each call.") {
                set(AssistantAccess(it, it && access.read))
            }
            if (access.use) Preference("Read messages", access.read,
                "It can read your chats. The company behind the assistant may receive what it reads.") {
                set(AssistantAccess(true, it))
            }
        }
    }
}

@Composable
internal fun StorageSettings(settings: JSONObject?, back: () -> Unit) {
    val run = settingsAction()
    val auto = settings?.optJSONObject("auto_accept")
    var pending by remember { mutableStateOf<String?>(null) }
    var query by remember { mutableStateOf("") }
    val use = rememberStorageUse()
    Column(Modifier.fillMaxSize()) {
        Header("Data and storage", back = back)
        LazyColumn {
            item {
                Column(Modifier.padding(18.dp)) {
                    Text("Received files", fontSize = 17.sp)
                    Text("Stored privately in SZ Chat", color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
            storageUse(use)
            item { AutoFiles(settings) }
            if (auto != null) {
                item { Text(auto.string("label").asLabel(), Modifier.padding(18.dp), color = MaterialTheme.colorScheme.primary,
                    fontWeight = FontWeight.SemiBold) }
                val friends = auto.entries("friends")
                item { ListSearch(query, friends.size, Modifier.padding(horizontal = 18.dp, vertical = 4.dp)) { query = it } }
                val shown = friends.filter { found(query, it.string("title")) }
                if (shown.isEmpty() && friends.isNotEmpty()) item { NothingFound(Modifier.padding(horizontal = 18.dp)) }
                items(shown, key = { it.string("conversation_id") }) { friend ->
                    Preference(friend.string("title"), friend.optBoolean("enabled")) {
                        run("set_auto_accept", JSONObject().put("conversation_id", friend.string("conversation_id")).put("enabled", it))
                    }
                }
            }
            for (field in listOf("history", "reset")) {
                val row = settings?.optJSONObject(field) ?: continue
                if (row.optJSONObject("confirm") != null) item {
                    SettingsLink(R.drawable.msg_delete, if (field == "history") "Delete history" else "Reset account",
                        { pending = field }, destructive = true)
                }
            }
        }
    }
    val field = pending ?: return
    val confirm = settings?.optJSONObject(field)?.optJSONObject("confirm") ?: return
    AlertDialog(onDismissRequest = { pending = null }, title = { Text(confirm.string("title")) },
        text = { Text(confirm.string("body")) }, confirmButton = {
            TextButton(onClick = {
                pending = null
                if (field == "history") run("delete_history", JSONObject())
                else run("reset_friends", JSONObject().put("confirm", "reset"))
            }) { Text(confirm.string("confirm_label"), color = MaterialTheme.colorScheme.error) }
        }, dismissButton = { TextButton(onClick = { pending = null }) { Text("Cancel") } })
}

@Composable
internal fun AccountNotice(notice: FriendsHome.Notice) {
    Column(Modifier.fillMaxSize().safeDrawingPadding().padding(24.dp), verticalArrangement = Arrangement.Center,
        horizontalAlignment = Alignment.CenterHorizontally) {
        when (notice) {
            is FriendsHome.Notice.Moving -> Text("Moving your account from ${notice.from}…")
            is FriendsHome.Notice.Asking -> Text("Approve access in ${notice.home}")
            is FriendsHome.Notice.Outdated -> {
                Text("Update ${notice.apps.joinToString(" and ")} to use your account")
                TextButton(onClick = { SZFriends.startAnyway() }) { Text("Create a new account") }
            }
            is FriendsHome.Notice.NotAllowed -> {
                Text("Allow access in ${notice.home} to continue")
                TextButton(onClick = { SZFriends.askAgain() }) { Text("Ask again") }
            }
        }
    }
}

@Composable
internal fun MeshSettings(settings: JSONObject?, back: () -> Unit) {
    val mesh = MeshOptions.read(settings?.optJSONObject("mesh"))
    val run = settingsAction()
    val context = LocalContext.current
    fun set(field: String, value: Any) = run("set_mesh", JSONObject().put(field, value))
    Column(Modifier.fillMaxSize()) {
        Header("Help people nearby", back = back)
        if (mesh == null) return@Column
        Column(Modifier.verticalScroll(rememberScrollState())) {
            Text("Your phone passes on encrypted messages for people nearby while SZ Chat is open, or all the time if it stays connected in the background.", Modifier.padding(18.dp),
                color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 15.sp)
            Preference("SZ Chat", mesh.friends) { set("friends", it) }
            Preference("Other apps nearby", mesh.bitChat, "Bluetooth only") { set("bitchat", it) }
            if (mesh.bitChat && !MeshRelay.granted(context)) {
                val access = if (android.os.Build.VERSION.SDK_INT >= 31) "Nearby devices" else "Location"
                Text("To relay over Bluetooth, allow $access in Android settings.",
                    Modifier.fillMaxWidth().clickable {
                        val details = Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
                            android.net.Uri.fromParts("package", context.packageName, null))
                        if (details.resolveActivity(context.packageManager) != null) context.startActivity(details)
                    }.padding(horizontal = 18.dp, vertical = 10.dp),
                    color = MaterialTheme.colorScheme.primary, fontSize = 15.sp)
            }
            HorizontalDivider(Modifier.padding(vertical = 10.dp), thickness = 0.5.dp)
            MeshLimit("Maximum hops", mesh.hops, (1..7).toList(), Int::toString) { set("hops", it) }
            MeshLimit("SZ Chat picture limit", mesh.pictureKiB, listOf(0, 16, 32, 64, 128, 256),
                ::meshBytes) { set("picture_kib", it) }
            MeshLimit("Hourly relay limit", mesh.budgetKiB, (4..14).map { 1 shl it },
                ::meshBytes) { set("budget_kib_hour", it) }
        }
    }
}

private fun meshBytes(kib: Int) = when {
    kib == 0 -> "Off"
    kib % 1024 == 0 -> "${kib / 1024} MiB"
    else -> "$kib KiB"
}

@Composable
private fun MeshLimit(title: String, value: Int, options: List<Int>, label: (Int) -> String, set: (Int) -> Unit) {
    val choices = remember(value) { (options + value).distinct().sorted() }
    var index by remember(value) { mutableIntStateOf(choices.indexOf(value)) }
    Column(Modifier.padding(horizontal = 18.dp, vertical = 8.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(title, Modifier.weight(1f), fontSize = 17.sp)
            Text(label(choices[index]), color = MaterialTheme.colorScheme.primary)
        }
        Slider(index.toFloat(), onValueChange = { index = it.toInt().coerceIn(choices.indices) },
            valueRange = 0f..choices.lastIndex.toFloat(), steps = choices.size - 2,
            onValueChangeFinished = {
                if (choices[index] != value) set(choices[index])
                index = choices.indexOf(value)
            })
    }
}
