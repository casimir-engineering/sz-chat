package org.telegram.friends

import android.Manifest
import android.app.Application
import android.content.pm.PackageManager
import android.os.Build
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import androidx.lifecycle.compose.LocalLifecycleOwner
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.flow.first

private const val NICKNAME_BYTES = 32
private const val MESSAGE_BYTES = 96

private fun peerNickname(raw: String) = raw.filterNot {
    it.isISOControl() || it in '\u202a'..'\u202e' || it in '\u2066'..'\u2069' ||
        it in "\u061c\u200e\u200f"
}.replace('\u2028', ' ').replace('\u2029', ' ').trim().ifBlank { "Unnamed peer" }

internal class BitchatAccess {
    private data class JoinRequest(val nickname: String, val profile: FriendsHost.ListProfile)
    private var pendingJoin: JoinRequest? = null
    private var approvedJoin: JoinRequest? = null
    private var asking by mutableStateOf(false)
    private var joiningAt by mutableStateOf<Long?>(null)
    var error by mutableStateOf<String?>(null)
        private set
    val busy get() = asking || approvedJoin != null || joiningAt != null

    fun cancelPending() {
        pendingJoin = null
        approvedJoin = null
        error = null
        joiningAt = null
        BitchatSession.cancelPending()
    }

    fun leave() {
        cancelPending()
        BitchatSession.leave()
    }

    private fun stop() {
        if (joiningAt != null || BitchatSession.state.value.joined) BitchatSession.leave()
        joiningAt = null
    }

    private fun missing(app: Application): List<String> {
        val permissions = if (Build.VERSION.SDK_INT >= 31)
            listOf(Manifest.permission.BLUETOOTH_SCAN, Manifest.permission.BLUETOOTH_CONNECT,
                Manifest.permission.BLUETOOTH_ADVERTISE)
        else listOf(Manifest.permission.ACCESS_FINE_LOCATION)
        return permissions.filter { app.checkSelfPermission(it) != PackageManager.PERMISSION_GRANTED }
    }

    private fun resume(app: Application, profile: FriendsHost.ListProfile?, visible: Boolean) {
        val request = approvedJoin ?: return
        approvedJoin = null
        if (!visible || request.profile != profile || FriendsHost.listProfile.value != request.profile) return
        if (missing(app).isNotEmpty()) {
            error = if (Build.VERSION.SDK_INT >= 31) "Allow Nearby devices to join."
                else "Allow location access to find Bluetooth devices."
            return
        }
        joiningAt = BitchatSession.state.value.joinRevision
        if (!BitchatSession.join(app, request.nickname, request.profile)) joiningAt = null
    }

    @Composable
    fun bind(app: Application, profile: FriendsHost.ListProfile?, visible: () -> Boolean): (String) -> Unit {
        val owner = LocalLifecycleOwner.current
        val currentVisible by rememberUpdatedState(visible)
        fun resumed() = owner.lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED)
        val permission = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) {
            asking = false
            val request = pendingJoin
            pendingJoin = null
            if (request != null && request.profile == profile && currentVisible()) {
                approvedJoin = request
                if (resumed()) resume(app, profile, true)
            }
        }
        LifecycleEventEffect(Lifecycle.Event.ON_RESUME) { resume(app, profile, currentVisible()) }
        LifecycleEventEffect(Lifecycle.Event.ON_PAUSE) { stop() }
        LifecycleEventEffect(Lifecycle.Event.ON_STOP) { leave() }
        DisposableEffect(owner, profile) { onDispose { leave() } }
        joiningAt?.let { revision ->
            LaunchedEffect(revision) {
                BitchatSession.state.first { it.joinRevision != revision }
                if (joiningAt == revision) joiningAt = null
            }
        }
        return join@ { nickname ->
            if (profile == null || !currentVisible() || !resumed() || busy || BitchatSession.state.value.joined) return@join
            val request = JoinRequest(nickname, profile)
            error = null
            val required = missing(app)
            if (required.isEmpty()) {
                approvedJoin = request
                resume(app, profile, true)
            } else {
                pendingJoin = request
                asking = true
                permission.launch(required.toTypedArray())
            }
        }
    }
}

internal data class NearbySend(val text: String, val previousOwnId: String?, val revision: Long)

/** Survives navigation only in memory. Never restores a room or resubmits a message. */
internal class BitchatDraft {
    val text = mutableStateOf("")
    val pending = mutableStateOf<NearbySend?>(null)
}

@Composable
private fun nearbySnapshot(profile: FriendsHost.ListProfile?, observe: Boolean): BitchatState {
    if (profile == null) return BitchatState()
    // Outgoing content can stay composed for navigation. Keep its picture without collecting new room updates.
    val session = if (observe) BitchatSession.state.collectAsState().value
        else remember(profile) { BitchatSession.state.value }
    return session.takeIf { it.account == profile.account } ?: BitchatState()
}

@Composable
internal fun BitchatHeader(profile: FriendsHost.ListProfile?, active: Boolean, settings: () -> Unit) {
    val snapshot = nearbySnapshot(profile, active)
    Header("bitchat", if (snapshot.joined) "${snapshot.peers} nearby" else "Public nearby chat") {
        if (active) TelegramButton(R.drawable.tab_settings, "bitchat settings", onClick = settings)
    }
}

@Composable
internal fun BitchatScreen(marketplace: PluginMarketplace, access: BitchatAccess, draft: BitchatDraft, profile: FriendsHost.ListProfile?, active: Boolean,
                           join: (String) -> Unit) {
    val app = LocalContext.current.applicationContext
    val supported = remember(app) { app.packageManager.hasSystemFeature(PackageManager.FEATURE_BLUETOOTH_LE) }
    var nickname by remember(profile?.account) { mutableStateOf(marketplace.nickname) }
    var message by draft.text
    var pending by draft.pending
    // A send already accepted by the session can finish during the outgoing animation.
    val snapshot = nearbySnapshot(profile, active || pending != null)
    val newestOwn = snapshot.messages.lastOrNull { it.mine }
    val focus = LocalFocusManager.current
    val nicknameToSend = nickname.trim()
    val nameReady = nicknameToSend.isNotBlank() && nicknameToSend.toByteArray().size <= NICKNAME_BYTES &&
        nicknameToSend.none { it.isISOControl() }
    val messageReady = message.isNotBlank() && message.toByteArray().size <= MESSAGE_BYTES &&
        message.none { it != '\n' && it.isISOControl() }

    LaunchedEffect(draft, snapshot.sendRevision, snapshot.joined) {
        val sent = pending ?: return@LaunchedEffect
        if (!snapshot.joined || snapshot.sendRevision != sent.revision) {
            if (newestOwn != null && newestOwn.id != sent.previousOwnId && newestOwn.text == sent.text &&
                message == sent.text) message = ""
            pending = null
        }
    }

    val keyboardShown = WindowInsets.ime.getBottom(LocalDensity.current) > 0
    Column(Modifier.fillMaxSize().background(Tones.page.now).padding(bottom = if (keyboardShown) 0.dp else barSpace)) {
        if (snapshot.messages.isEmpty()) {
            Box(Modifier.fillMaxWidth().weight(1f).padding(20.dp), contentAlignment = Alignment.Center) {
                if (snapshot.joined) Text("No messages yet", color = Tones.textGray.now, style = Texts.note)
            }
        } else {
            LazyColumn(Modifier.fillMaxWidth().weight(1f), reverseLayout = true,
                contentPadding = PaddingValues(horizontal = 16.dp, vertical = 10.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp)) {
                items(snapshot.messages.takeLast(100).asReversed(), key = { it.id }) { line ->
                    Column(Modifier.fillMaxWidth(), horizontalAlignment = if (line.mine) Alignment.End else Alignment.Start) {
                        Surface(shape = RoundedCornerShape(16.dp), color = Tones.card.now, contentColor = Tones.text.now) {
                            Column(Modifier.padding(horizontal = 14.dp, vertical = 8.dp).semantics(mergeDescendants = true) {}) {
                                Text(if (line.mine) "You" else "Peer", style = Texts.note,
                                    color = Tones.text.now, fontWeight = FontWeight.SemiBold)
                                if (!line.mine) Text("Nickname: \u2068${peerNickname(line.nickname)}\u2069", style = Texts.note,
                                    color = Tones.textGray.now, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                Text(line.text)
                            }
                        }
                    }
                }
            }
        }
        Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal = 16.dp, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp)) {
            val problem = access.error ?: snapshot.error
            if (problem != null) Text(problem, color = Tones.danger.now, style = Texts.note)
            if (snapshot.joined) {
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically) {
                    Text("Public Bluetooth chat", style = Texts.note, color = Tones.textGray.now)
                    TextButton(onClick = access::leave, enabled = active) { Text("Leave") }
                }
                if (snapshot.linkTooSmall && problem == null) {
                    Text("A nearby Bluetooth link is too small to start a chat.", color = Tones.textGray.now, style = Texts.note)
                }
                OutlinedTextField(message, { message = it }, Modifier.fillMaxWidth(),
                    label = { Text("Message") }, maxLines = 3, enabled = active,
                    supportingText = if (message.toByteArray().size > MESSAGE_BYTES) ({ Text("Shorten your message to 96 bytes.") }) else null)
                Button(onClick = {
                    val current = BitchatSession.state.value
                    if (active && profile != null && current.account == profile.account &&
                        current.peers > 0 && pending == null && BitchatSession.send(message, profile)) {
                        pending = NearbySend(message, current.messages.lastOrNull { it.mine }?.id, current.sendRevision)
                    }
                }, enabled = active && snapshot.peers > 0 && messageReady && pending == null, modifier = Modifier.align(Alignment.End)) {
                    Text("Send")
                }
            } else if (!supported) {
                Text("Bluetooth chat is unavailable on this device.", color = Tones.textGray.now, style = Texts.note)
            } else {
                Text(BITCHAT_PUBLIC_NOTICE, style = Texts.note, color = Tones.textGray.now)
                Text(BITCHAT_FOREGROUND_NOTICE, style = Texts.note, color = Tones.textGray.now)
                OutlinedTextField(nickname, { nickname = it }, Modifier.fillMaxWidth(), label = { Text("Public nickname") },
                    singleLine = true, enabled = active && !access.busy,
                    supportingText = if (nicknameToSend.toByteArray().size > NICKNAME_BYTES) ({ Text("Shorten your nickname to 32 bytes.") }) else null)
                Button(onClick = {
                    focus.clearFocus()
                    marketplace.rememberNickname(nicknameToSend)
                    join(nicknameToSend)
                }, enabled = active && nameReady && !access.busy, modifier = Modifier.align(Alignment.End)) {
                    Text(if (access.busy) "Joining…" else "Join")
                }
            }
        }
    }
}
