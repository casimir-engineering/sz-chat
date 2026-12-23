package org.telegram.friends

import android.Manifest
import android.app.KeyguardManager
import android.content.pm.PackageManager
import android.os.PowerManager
import android.os.SystemClock
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.zIndex
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.window.SecureFlagPolicy
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.currentStateAsState
import app.shenzhen.friends.embed.SZFriends
import app.shenzhen.friends.plugin.FriendsAvatar
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.delay
import org.json.JSONObject
import java.util.Locale

private val activeClient get() = BackgroundCalls.client
internal val inCall get() = activeClient?.let { it.call != null || it.busy } ?: false

@Composable
internal fun DirectCallButton(row: JSONObject?) {
    val client = activeClient ?: return
    if (row == null || !callablePeer(row)) return
    TelegramButton(R.drawable.msg_calls, "Direct voice call", enabled = !inCall) {
        client.confirm = DialRequest(row.string("conversation_id"), row.string("title"))
    }
}

@Composable
internal fun GroupCallButton(id: String, feed: GroupSession?) {
    val client = activeClient ?: return
    val data = feed?.data ?: return
    if (!client.groupsEnabled || feed.failure || !callableGroup(data, id)) return
    TelegramButton(R.drawable.msg_calls, "Call group", enabled = !inCall) {
        client.confirm = DialRequest(id, data.string("title"), group = feed)
    }
}

@Composable
internal fun CallOverlay(ready: Boolean, account: String) {
    if (!ready || account.isBlank() || SZFriends.role() != "standalone" ||
        "calls.direct" !in FriendsHost.helperCapabilities()) return
    val client = activeClient?.takeIf { it.belongsTo(account) } ?: return
    key(client) {
        val authorize = rememberCallAuthorization(client)
        client.confirm?.let { target ->
            AlertDialog(onDismissRequest = { client.confirm = null },
                properties = DialogProperties(securePolicy = SecureFlagPolicy.SecureOn),
                title = { Text(if (target.group != null) "Call group?" else "Call ${target.name}?") },
                text = {
                    Text(if (target.group != null) {
                        val sharing = if (client.groupMedia) "Participants on supported versions can share video or a screen. Another device may take over if you leave."
                            else "Only you can share your camera or screen."
                        "${target.name}\n\nYour microphone turns on when someone joins. Your device mixes the audio. $sharing"
                    } else "This call is direct and encrypted. Your microphone turns on when they answer.")
                },
                confirmButton = { TextButton(onClick = { authorize(target) }) { Text("Call") } },
                dismissButton = { TextButton(onClick = { client.confirm = null }) { Text("Cancel") } })
        }
        val state by LocalLifecycleOwner.current.lifecycle.currentStateAsState()
        // A call-only activity may have taken over. Retain the video
        // launchers only while Android is asking for capture permission.
        if ((client.call != null || client.busy) &&
            (state == Lifecycle.State.RESUMED || client.video?.prompt == true)) {
            CallScreen(client, authorize)
        }
        client.error?.let { reason ->
            AlertDialog(onDismissRequest = { client.error = null },
                properties = DialogProperties(securePolicy = SecureFlagPolicy.SecureOn),
                title = { Text("Voice call") },
                text = { Text(reason) },
                confirmButton = { TextButton(onClick = { client.error = null }) { Text("OK") } })
        }
    }
}

@Composable
private fun rememberCallAuthorization(client: DirectCalls): (DialRequest) -> Unit {
    val context = LocalContext.current
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    val state by lifecycle.currentStateAsState()
    val resumed = state.isAtLeast(Lifecycle.State.RESUMED)
    var requested by remember { mutableStateOf<DialRequest?>(null) }
    var granted by remember { mutableStateOf<Boolean?>(null) }
    val permission = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {
        if (requested != null) granted = it
    }
    fun authorize(target: DialRequest) {
        if (!lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED) || client.busy ||
            client.permission != null || requested != null) return
        if (target.incoming != null && !holdingIncoming(client.call, target.incoming)) return
        if (context.checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED) {
            client.connect(target)
        } else {
            granted = null
            requested = target
            client.permission = target
            try {
                permission.launch(Manifest.permission.RECORD_AUDIO)
            } catch (_: IllegalStateException) {
                requested = null
                client.end("Couldn’t request microphone access.")
            }
        }
    }
    DisposableEffect(client) {
        onDispose {
            // A permission result from a previous activity can never
            // authorize a replacement invitation or account.
            requested?.let(client::cancelPermission)
        }
    }
    LaunchedEffect(resumed, granted) {
        if (resumed && granted != null) {
            val target = requested
            requested = null
            if (target != null && target === client.permission) {
                client.permission = null
                if (granted == true && context.checkSelfPermission(Manifest.permission.RECORD_AUDIO) ==
                    PackageManager.PERMISSION_GRANTED) client.connect(target)
                else client.end("Allow microphone access in Android settings to make and answer calls.")
            }
            granted = null
        }
    }
    return ::authorize
}

// Notification taps open a separate, secure activity. Opening or waking
// the device must never act as an answer. Only the validated Answer action
// can issue a one-shot request for this invitation.
@Composable
internal fun IncomingCallContent(client: DirectCalls, answer: Boolean, locked: Boolean) {
    key(client) {
        val authorize = rememberCallAuthorization(client)
        val state by LocalLifecycleOwner.current.lifecycle.currentStateAsState()
        val invitation = remember { client.call?.takeIf { it.phase == Phase.Incoming }?.key }
        var handled by rememberSaveable { mutableStateOf(false) }
        LaunchedEffect(answer, state) {
            if (answer && !handled && state == Lifecycle.State.RESUMED) {
                handled = true
                if (invitation != null && holdingIncoming(client.call, invitation)) {
                    authorize(DialRequest(invitation.peer, "", invitation))
                }
            }
        }
        if (client.call != null && (locked || state == Lifecycle.State.RESUMED || client.video?.prompt == true)) {
            CallSurface(client, authorize, locked)
        }
    }
}

@Composable
private fun CallScreen(client: DirectCalls, accept: (DialRequest) -> Unit) {
    val playing = client.video?.gallery
    Dialog(onDismissRequest = {
        client.video?.let { video ->
            if (video.controlsHidden) video.toggleControls()
            else playing?.let {
                if (it.layout.featured(video.sources) != null) it.select(GalleryLayout(grid = true), video.sources)
                else video.dismissVideo()
            }
        }
    },
        properties = DialogProperties(dismissOnClickOutside = false,
            dismissOnBackPress = playing != null || client.video?.controlsHidden == true,
            decorFitsSystemWindows = false, usePlatformDefaultWidth = false, securePolicy = SecureFlagPolicy.SecureOn)) {
        CallSurface(client, accept, locked = false)
    }
}

@Composable
private fun CallSurface(client: DirectCalls, accept: (DialRequest) -> Unit, locked: Boolean) {
    val view = LocalView.current
    // At the ear CallAudio turns the screen off. Stay on only when it is used.
    val keepAwake = !locked && client.call?.phase == Phase.Active &&
        (client.speaker || client.video?.let { it.viewing || it.source != Source.Off } == true)
    DisposableEffect(view, keepAwake) {
        view.keepScreenOn = keepAwake
        onDispose { view.keepScreenOn = false }
    }
    if (locked) {
        CallContent(client, null, accept, locked = true)
        return
    }
    val inbox by FriendsHost.list.collectAsState()
    val peer = remember(inbox, client.call?.key) {
        if (client.call?.key?.conference == true) null else
            inbox?.entries("rows")?.firstOrNull { it.string("conversation_id") == client.call?.key?.peer }
    }
    val video = client.video
    val group = client.call?.key?.conference == true
    val canSend = client.call?.reconnecting != true || video?.source != Source.Off
    CallContent(client, peer, accept, video, if ((video?.ready == true && canSend) || video?.prompt == true)
        videoActions(video, group) else null)
}

@Composable
internal fun CallContent(client: CallControls, peer: JSONObject?, accept: (DialRequest) -> Unit,
                         video: CallVideo? = null, controls: VideoActions? = null, locked: Boolean = false) {
    val call = client.call
    val group = call?.key?.conference == true
    val hosting = call?.key?.host == true
    val sending = controls?.takeIf { call?.canPublish == true }
    val host = call?.hostName?.takeUnless { locked }.orEmpty().ifBlank { "The host" }
    val name = if (locked) "SZ Chat" else if (group) call.name.ifBlank { "Group call" }
        else peer?.string("title").orEmpty().ifBlank { call?.name.orEmpty().ifBlank { "Voice call" } }
    val count = call?.participants ?: 0
    val people = when {
        call?.reconnecting == true -> "Reconnecting…"
        count > 1 -> "$count participants"
        hosting || call?.continuing == true -> "Waiting for others…"
        else -> "Group call"
    }
    val active = call?.phase == Phase.Active
    val incoming = call?.phase == Phase.Incoming
    if (active && !locked && video != null && video.remote != Source.Off &&
        !video.viewing && !video.prompt && call?.reconnecting != true) {
        val lifecycle = LocalLifecycleOwner.current.lifecycle
        val state by lifecycle.currentStateAsState()
        val context = LocalContext.current
        val offer = video.offer
        LaunchedEffect(video, offer, video.sources, video.source, state, group) {
            val visible = lifecycle.currentState == Lifecycle.State.RESUMED &&
                context.getSystemService(KeyguardManager::class.java)?.isKeyguardLocked == false &&
                context.getSystemService(PowerManager::class.java)?.isInteractive == true
            if (client.call?.phase == Phase.Active) video.showIncomingVideo(offer, group, visible)
        }
    }
    val gallery = video?.gallery
    val hasVideo = active && video != null && video.viewing && gallery == null
    val started = client.startedAt ?: remember(active, call?.key) { SystemClock.elapsedRealtime() }
    val limited = active && video != null && controls == null && call?.reconnecting != true
    var showLimit by remember(call?.key, limited) { mutableStateOf(false) }
    LaunchedEffect(call?.key, limited) {
        if (limited) {
            delay(3000)
            showLimit = true
        }
    }
    val risk = call?.needsLeaveWarning == true
    var warn by remember(call?.key, risk) { mutableStateOf(false) }
    LaunchedEffect(call?.key, risk) {
        if (risk) {
            delay(4000)
            warn = true
        }
    }
    val showControls = video?.controlsHidden != true
    BackHandler(enabled = !showControls) { if (video?.controlsHidden == true) video.toggleControls() }
    val action = if (showControls) "Hide call controls" else "Show call controls"
    val toggle = if (hasVideo) Modifier.clickable(
        interactionSource = remember { androidx.compose.foundation.interaction.MutableInteractionSource() },
        indication = null, onClickLabel = action, onClick = video::toggleControls,
    ).semantics { contentDescription = action } else Modifier
    Box(Modifier.fillMaxSize().then(toggle).background(Brush.verticalGradient(
        listOf(Color(0xFF296981), Color(0xFF203752), Color(0xFF10233A))))) {
        if (hasVideo) {
            RemoteVideo(video)
            if (video.remoteShape == null) Box(Modifier.matchParentSize().background(Color.Black))
        }
        if (gallery != null) GalleryContent(client, video, gallery, sending, name, people, started, warn)
        else if (showControls) Column(Modifier.fillMaxSize().safeDrawingPadding().verticalScroll(rememberScrollState())
            .padding(horizontal = 14.dp, vertical = 16.dp),
            horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.SpaceEvenly) {
            if (hasVideo) {
                Row(Modifier.background(Color.Black.copy(.62f), CircleShape).padding(horizontal = 18.dp, vertical = 3.dp),
                    verticalAlignment = Alignment.CenterVertically) {
                    Text(if (group) "$name · $people" else name, Modifier.weight(1f).padding(end = 8.dp), maxLines = 1, overflow = TextOverflow.Ellipsis,
                        color = Color.White, fontWeight = FontWeight.SemiBold)
                    CallDuration(started)
                    Spacer(Modifier.width(94.dp))
                }
                Spacer(Modifier.weight(1f))
            } else {
                Text(if (group) "SZ Chat  ·  Encrypted group call" else "SZ Chat  ·  Encrypted call", color = Color.White.copy(.88f), fontSize = 15.sp)
                Column(Modifier.padding(vertical = 18.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                    FriendsAvatar(peer?.takeUnless { group }?.optJSONObject("avatar") ?: remember(name) { initialsAvatar(name) }, 118.dp)
                    Text(name, Modifier.padding(top = 18.dp), color = Color.White, fontSize = 29.sp, lineHeight = 35.sp,
                        fontWeight = FontWeight.SemiBold, maxLines = 2, overflow = TextOverflow.Ellipsis,
                        textAlign = TextAlign.Center)
                    if (active) CallDuration(started) else Text(when {
                        client.busy || call?.connecting == true -> "Connecting…"
                        group && incoming -> "Incoming group call"
                        incoming -> "Incoming call"
                        else -> "Calling…"
                    }, Modifier.padding(top = 8.dp), color = Color.White, fontSize = 19.sp)
                    if (group && !locked) {
                        Text(if (incoming) "Hosted by ${call.hostName.ifBlank { "the group creator" }}" else people,
                            Modifier.padding(top = 8.dp), color = Color.White, fontSize = 16.sp,
                            maxLines = 2, overflow = TextOverflow.Ellipsis, textAlign = TextAlign.Center)
                    }
                    if (!locked && call?.reconnecting != true) Text(when (call?.route) {
                        "mixed" -> if (call.continuing) "Mixing group audio · Direct connections"
                            else "You’re hosting · Direct connections"
                        "lan" -> "Direct · Local network"
                        "p2p_wifi" -> "Direct · Wi-Fi Direct"
                        "bluetooth" -> "Direct · Bluetooth"
                        "internet" -> "Direct · Internet"
                        else -> "Direct connection only"
                    }, Modifier.padding(top = 6.dp), color = Color.White.copy(.86f), fontSize = 15.sp)
                }
            }
            Column(if (hasVideo) Modifier.background(Color.Black.copy(.68f), androidx.compose.foundation.shape.RoundedCornerShape(26.dp))
                .padding(vertical = 8.dp) else Modifier, horizontalAlignment = Alignment.CenterHorizontally) {
                val status = when {
                    group && incoming && call.conferenceMedia -> "Answering turns on your microphone. Participants on supported versions can share video or screens. Another participant may take over mixing the audio."
                    group && incoming -> "Answering turns on your microphone. The host mixes everyone’s audio. Only the host can share video or a screen."
                    call?.reconnecting == true -> when (video?.source) {
                        Source.Screen -> "Sharing paused · Microphone off"
                        Source.Camera -> "Video paused · Microphone off"
                        else -> "Waiting for a direct connection…"
                    }
                    incoming -> "Answering turns on your microphone."
                    client.micUnavailable -> "Microphone unavailable. Tap Unmute to retry."
                    video?.sendingPaused == true && sending != null && sending.source != Source.Off ->
                        (if (sending.source == Source.Screen) "Sharing paused" else "Video paused") +
                            (if (client.muted) " · Microphone off" else " · Weak connection")
                    sending?.source == Source.Camera && video?.cameraSending == false ->
                        if (video.cameraReducing) "Adjusting camera video for Bluetooth…" else "Waiting to send camera video…"
                    sending?.source == Source.Screen -> if (client.muted) "Sharing screen · Microphone off" else "Sharing your screen"
                    video?.interrupted == Source.Screen -> "Screen sharing stopped · Voice call continues"
                    video?.interrupted == Source.Camera -> "Camera stopped · Voice call continues"
                    client.muted -> "Microphone off"
                    warn -> ""
                    hasVideo -> if (video?.remote == Source.Screen) "Shared screen" else "Encrypted video"
                    showLimit && group && !hosting && call?.conferenceMedia != true -> "Only the host can share video or a screen."
                    showLimit && video?.canReceive == true -> "Can receive video only"
                    showLimit -> "Voice only · Video unavailable"
                    active && call?.continuing == true -> if (call.route == "mixed") "Your device is mixing the audio."
                        else "The group call is continuing."
                    active && group && !hosting -> "$host mixes the group audio."
                    active && hosting && call?.conferenceMedia == true -> "Your device is mixing the audio."
                    else -> ""
                }
                if (status.isNotEmpty()) Text(status, color = Color.White.copy(.88f), textAlign = TextAlign.Center, fontSize = 14.sp)
                if (warn) Text("Some people may disconnect if you leave.",
                    Modifier.padding(horizontal = 10.dp).semantics { liveRegion = LiveRegionMode.Polite },
                    color = Color(0xFFFFDEA1), textAlign = TextAlign.Center, fontSize = 14.sp)
                if (active && video != null && call?.conferenceMedia == true) {
                    PublisherControls(video)
                } else if (active && video != null && !hasVideo && video.remote != Source.Off && video.source != Source.Screen) {
                    val offer = video.offer
                    key(offer) {
                        Button(onClick = { video.view(offer) },
                            modifier = Modifier.padding(top = 8.dp).heightIn(min = 48.dp)
                                .semantics { liveRegion = LiveRegionMode.Polite },
                            colors = ButtonDefaults.buttonColors(containerColor = Color.White, contentColor = Color(0xFF193956))) {
                            Text(if (offer.source == Source.Screen) "View shared screen" else "View incoming video")
                        }
                    }
                }
                if (active && video != null && sending?.source == Source.Screen) TextPrioritySwitch(video)
                if (active && sending != null) VideoButtons(sending)
                Row(Modifier.fillMaxWidth().padding(vertical = 12.dp),
                    horizontalArrangement = Arrangement.SpaceEvenly) {
                    if (active) CallControl(if (client.muted) R.drawable.msg_voice_muted else R.drawable.msg_voice_unmuted,
                        if (client.muted) "Unmute" else "Mute", selected = client.muted, click = client::mute)
                    CallControl(R.drawable.msg_endcall, when {
                        incoming -> "Decline"
                        call?.leaveOnly == true -> "Leave call"
                        else -> "End call"
                    },
                        Color(0xFFC83743)) {
                        if (client.call?.key == call?.key && client.call?.phase == call?.phase) client.end()
                    }
                    if (incoming && !client.busy) {
                        CallControl(R.drawable.msg_calls, "Answer", Color(0xFF147949)) {
                            accept(DialRequest(call.key.peer, name, call.key))
                        }
                    } else if (active) {
                        CallControl(if (client.speaker) R.drawable.msg_call_earpiece else R.drawable.msg_call_speaker,
                            if (client.speaker) "Default" else "Speaker", selected = client.speaker, click = client::route)
                    }
                }
            }
        }
        if (hasVideo) {
            if (video.remoteShape == null) Text("Waiting for video…", Modifier.align(Alignment.Center),
                color = Color.White, fontSize = 16.sp)
            if (showControls) Button(onClick = video::dismissVideo,
                modifier = Modifier.align(Alignment.TopEnd).safeDrawingPadding().padding(top = 16.dp, end = 14.dp)
                    .heightIn(min = 48.dp),
                colors = ButtonDefaults.buttonColors(containerColor = Color(0xED142330), contentColor = Color.White)) {
                Text("Hide video")
            }
        }
        if (active && video?.source == Source.Camera && !video.sendingPaused) {
            // Keep Camera2's preview surface alive behind the opaque video.
            CameraPreview(video, Modifier.zIndex(if (showControls) 1f else -1f)
                .align(Alignment.TopEnd).safeDrawingPadding().padding(top = 82.dp, end = 14.dp))
        }
    }
}

@Composable
internal fun CallDuration(start: Long) {
    var seconds by remember { mutableLongStateOf(0) }
    LaunchedEffect(start) {
        while (true) {
            seconds = (SystemClock.elapsedRealtime() - start) / 1000
            delay(500)
        }
    }
    Text(String.format(Locale.ROOT, "%02d:%02d", seconds / 60, seconds % 60),
        Modifier.padding(top = 8.dp), color = Color.White, fontSize = 19.sp)
}

@Composable
internal fun CallControl(icon: Int, label: String, color: Color = Color.White.copy(.15f),
                        selected: Boolean = false, click: () -> Unit) {
    Column(Modifier.widthIn(min = 74.dp).clickable(role = Role.Button, onClick = click),
        horizontalAlignment = Alignment.CenterHorizontally) {
        Box(Modifier.size(64.dp).background(if (selected) Color.White else color, CircleShape), Alignment.Center) {
            Icon(painterResource(icon), null, Modifier.size(32.dp), tint = if (selected) Color(0xFF193956) else Color.White)
        }
        Text(label, Modifier.padding(top = 9.dp), color = Color.White, fontSize = 14.sp)
    }
}
