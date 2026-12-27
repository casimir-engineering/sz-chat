package org.telegram.friends

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.launch

/** The page of the apps whose conversations are here, or can be. The code of a new one is scanned from its top bar. */
@Composable
internal fun LinkedApps(plugins: PluginStore, pictures: Boolean, back: () -> Unit) = Column {
    Header("Linked apps", back = back)
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = 12.dp)) { PluginAppsPanel(plugins, pictures) }
}

@Composable
private fun PluginAppsPanel(store: PluginStore, pictures: Boolean) {
    val list by app.shenzhen.friends.plugin.FriendsHost.list.collectAsState()
    // The friend whose chat carries the app. Null for an app that was connected by its own code.
    fun sender(app: PluginApp): String? {
        if (store.connections.any { it.peerId == app.peerId }) return null
        val name = list?.entries("rows")?.firstOrNull { it.string("conversation_id") == app.peerId }?.string("title")
        return name?.takeIf { it.isNotBlank() && it != app.name && it != app.peerId }
    }
    val bring = LocalBringOlder.current
    val scope = rememberCoroutineScope()
    var pending by remember { mutableStateOf<Pair<PluginApp, Boolean>?>(null) }
    var query by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    val context = androidx.compose.ui.platform.LocalContext.current
    var pictured by remember { mutableStateOf<PluginApp?>(null) }
    val choosePicture = rememberPicturePicker { image -> pictured?.let { store.setPicture(it, image) } }
    val action = pending
    if (action != null) {
        val (app, linked) = action
        val friend = sender(app)
        AlertDialog(onDismissRequest = { if (!busy) pending = null },
            title = { Text(if (linked) "Link ${app.name}?" else "Unlink ${app.name}?") },
            text = { Text(when {
                linked && friend != null -> "$friend sends its conversations. They will have their own tab, " +
                    "and your chat with $friend will be hidden until you unlink the app."
                linked -> "Its conversations will have their own tab."
                friend != null -> "Its tab will close, and your chat with $friend will be back in Chats. " +
                    "Link it again to see its conversations."
                else -> "Its tab will close. Link it again to see its conversations."
            }) },
            confirmButton = { TextButton(enabled = !busy, onClick = {
                busy = true
                scope.launch {
                    try { store.link(app, linked); pending = null }
                    catch (_: Exception) { }
                    finally { busy = false }
                }
            }) { Text(if (linked) "Link app" else "Unlink") } },
            dismissButton = { TextButton(enabled = !busy, onClick = { pending = null }) { Text("Cancel") } })
    }
    Column(Modifier.fillMaxWidth().padding(bottom = 8.dp)) {
        store.failure?.let { Text(it, Modifier.padding(6.dp), color = MaterialTheme.colorScheme.error) }
        if (store.apps.isEmpty() && !store.loading) {
            Text(if (appsInFolders()) "No apps yet. To add one, scan the QR code it shows." else "No apps have sent messages yet.", Modifier.padding(horizontal = 6.dp, vertical = 8.dp),
                color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        ListSearch(query, store.apps.size, Modifier.padding(horizontal = 6.dp, vertical = 4.dp)) { query = it }
        val shown = store.apps.filter { found(query, it.name, sender(it).orEmpty()) }
        if (shown.isEmpty() && store.apps.isNotEmpty()) NothingFound(Modifier.padding(horizontal = 6.dp))
        shown.forEach { app ->
            Row(Modifier.fillMaxWidth().padding(vertical = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                if (pictures && app.linked) Box(Modifier.padding(start = 6.dp, end = 12.dp)) {
                    ChangeablePicture(app.ownIcon, "Use original picture", !busy, { pictured = app; choosePicture() }, {
                        scope.launch { changePicture(context) { store.setPicture(app, null) } }
                    }) { AppIcon(app.source, app.name, 42.dp, icon = app.icon) }
                }
                Column(Modifier.weight(1f).padding(end = 8.dp)) {
                    Text(app.name, fontSize = 16.sp, fontWeight = FontWeight.Medium)
                    sender(app)?.let {
                        Text("From $it", fontSize = 13.sp, color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                    Text(((if (app.threadCount == 1) "1 conversation" else "${app.threadCount} conversations") +
                        if (app.unread > 0) " · ${app.unread} unread" else "").asLabel(),
                        fontSize = 13.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
                TextButton(enabled = !busy, onClick = { pending = app to !app.linked }) {
                    Text(if (app.linked) "Unlink" else if (sender(app) != null) "Review and link" else "Link")
                }
            }
            rememberOlder(app.id.takeIf { app.linked })?.takeIf { it.canStart && it.ways.isNotEmpty() || it.going }?.let {
                TextButton({ bring(app.id, null) }) { Text("Bring older messages") }
            }
            if (app.linked && app.ai) TranslateApp(app)
            // What was being asked about it goes too.
            if (!app.ai) LaunchedEffect(app.id) { Translation.leave(null) }
            HorizontalDivider(thickness = 0.5.dp)
        }
    }
}
