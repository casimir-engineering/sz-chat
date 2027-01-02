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
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.zIndex
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.currentStateAsState
import app.shenzhen.friends.embed.SZFriends
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.delay
import org.json.JSONObject
import java.util.Locale

private val activeClient get() = BackgroundCalls.client
internal val inCall get() = activeClient?.let { it.call != null || it.busy } ?: false

internal fun directCall(row: JSONObject?): HeaderCall? {
    val client = activeClient ?: return null
    if (row == null || !callablePeer(row)) return null
    return HeaderCall("Voice call") {
        client.confirm = DialRequest(row.string("conversation_id"), row.string("title"))
    }
}

@Composable
internal fun DirectCallButton(row: JSONObject?) {
    directCall(row)?.let { TelegramButton(R.drawable.msg_calls, it.word, enabled = !inCall, onClick = it.start) }
}

internal fun groupCall(id: String, feed: GroupSession?): HeaderCall? {
    val client = activeClient ?: return null
    val data = feed?.data ?: return null
    if (!client.groupsEnabled || feed.failure || !callableGroup(data, id)) return null
    return HeaderCall("Call group") {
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
            if (target.group == null) CallChoice(target.name, { client.confirm = null }) { video -> authorize(target.copy(video = video)) }
            else AlertDialog(onDismissRequest = { client.confirm = null },
                title = { Text("Call group?") },
                text = {
                    Text(run {
                        val sharing = if (client.groupMedia) "" else " Only you can share your camera or screen."
                        "${target.name}\n\nYour microphone turns on when someone joins.$sharing"
                    })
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
        if (state == Lifecycle.State.RESUMED && !AppLock.locked) {
            client.error?.let { CallErrorDialog(it) { client.error = null } }
        }
    }
}

@Composable
internal fun CallErrorDialog(reason: String, dismiss: () -> Unit) {
    AlertDialog(onDismissRequest = dismiss,
        title = { Text("Voice call") },
        text = { Text(reason) },
        confirmButton = { TextButton(onClick = dismiss) { Text("OK") } })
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
        val focused = LocalWindowInfo.current.isWindowFocused
        if (client.call != null && (locked || state == Lifecycle.State.RESUMED || client.video?.prompt == true)) {
            val canStepBack = !locked && state == Lifecycle.State.RESUMED && focused &&
                client.call?.phase == Phase.Active && client.video.canStepBack
            BackHandler(enabled = canStepBack) { client.video?.stepBack() }
            CallSurface(client, authorize, locked)
        }
    }
}

private val CallVideo?.canStepBack get() = this?.controlsHidden == true || this?.viewing == true

private fun CallVideo.stepBack() {
    val playing = gallery
    when {
        controlsHidden -> toggleControls()
        playing != null && playing.layout.featured(sources) != null ->
            playing.select(GalleryLayout(grid = true), sources)
        viewing -> dismissVideo()
    }
}

@Composable
private fun CallScreen(client: DirectCalls, accept: (DialRequest) -> Unit) {
    Dialog(onDismissRequest = { client.video?.stepBack() },
        properties = DialogProperties(dismissOnClickOutside = false,
            dismissOnBackPress = client.video.canStepBack,
            decorFitsSystemWindows = false, usePlatformDefaultWidth = false)) {
        StaysOverLock()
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
    val controls = if (video != null && ((video.ready && canSend) || video.source != Source.Off || video.prompt)) videoActions(video, group) else null
    StartCamera(client, controls)
    CallContent(client, peer, accept, video, controls)
}

@Composable
internal fun CallContent(client: CallControls, peer: JSONObject?, accept: (DialRequest) -> Unit,
                         video: CallVideo? = null, controls: VideoActions? = null, locked: Boolean = false) {
    WhiteBars()
    val call = client.call
    val group = call?.key?.conference == true
    val hosting = call?.key?.host == true
    val sending = controls?.takeIf { call?.canPublish == true }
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
    // Until it comes, and when it stops, the page is the one without video: the face, the name and how the call is going.
    val picture = hasVideo && video.remoteShape != null
    var seen by remember(call?.key) { mutableStateOf(false) }
    if (picture) SideEffect { seen = true }
    val noPicture = hasVideo && !picture && call?.reconnecting != true
    val long = lasting(noPicture, call?.key)
    val silent = lasting(active && !group && !client.heard, call?.key)
    val who = if (locked) "" else if (group) video?.sources?.selected?.name.orEmpty() else peer?.string("title").orEmpty().ifBlank { call?.name.orEmpty() }
    val from = if (who.isBlank()) "" else " from $who"
    val theirs = when {
        call?.interrupted == true -> "Reconnecting…"
        noPicture && long && silent -> "No picture or sound$from " + if (seen) "right now" else "yet"
        silent -> "No sound$from yet"
        noPicture && long -> "No picture$from " + if (seen) "right now" else "yet"
        noPicture -> "Connecting video…"
        else -> ""
    }
    val unsent = active && sending?.source == Source.Camera && video?.cameraSending == false && !video.sendingPaused && call?.reconnecting != true
    val unseen = lasting(unsent, call?.key)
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
    val showControls = video?.controlsHidden != true || hasVideo && !picture
    val action = if (showControls) "Hide call controls" else "Show call controls"
    val toggle = if (picture) Modifier.clickable(
        interactionSource = remember { androidx.compose.foundation.interaction.MutableInteractionSource() },
        indication = null, onClickLabel = action, onClick = video::toggleControls,
    ).semantics { contentDescription = action } else Modifier
    Box(Modifier.fillMaxSize().then(toggle).callBackground(active, call?.reconnecting == true)) {
        if (hasVideo) {
            RemoteVideo(video)
            if (!picture) Box(Modifier.matchParentSize().callBackground(true, call?.reconnecting == true))
            else if (showControls) VideoShade(Modifier.align(Alignment.TopCenter))
        }
        if (gallery != null) GalleryContent(client, video, gallery, sending, name, people, started, warn)
        CallPage(Modifier.matchParentSize().zIndex(if (showControls) 1f else -1f), {
        if (gallery == null && showControls) Column(Modifier.fillMaxSize().safeDrawingPadding().verticalScroll(rememberScrollState())
            .padding(horizontal = 14.dp, vertical = 16.dp),
            horizontalAlignment = Alignment.CenterHorizontally) {
            if (picture) {
                Button(onClick = video::dismissVideo, modifier = Modifier.align(Alignment.End).heightIn(min = 48.dp),
                    colors = ButtonDefaults.buttonColors(containerColor = Color(0xED142330), contentColor = Color.White)) {
                    Text("Hide video")
                }
                Text(name, Modifier.padding(top = 4.dp), color = Color.White, style = Texts.callName.onVideo(), maxLines = 1, overflow = TextOverflow.Ellipsis)
                val small = Texts.callStatus.onVideo()
                CallDuration(started, small)
                if (group) Text(people, Modifier.padding(top = 6.dp), color = Color.White, style = small)
                CallNews(theirs, small)
                Spacer(Modifier.weight(1f))
            } else {
                // A phone on its side: the buttons must stay on the screen.
                val low = LocalConfiguration.current.screenHeightDp < 480
                if (!low) Text(if (group) "SZ Chat  ·  Encrypted group call" else "SZ Chat  ·  Encrypted call", color = Color.White.copy(.88f), style = Texts.callStatus)
                Spacer(Modifier.weight(1f))
                Column(Modifier.padding(vertical = if (low) 0.dp else 18.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                    val face = (if (!group) peer?.optJSONObject("avatar") else if (locked) null else GroupPictures.of(call.key.peer)) ?: remember(name) { initialsAvatar(name) }
                    if (low) FriendsAvatar(face, 56.dp) else CallPicture(!active) { FriendsAvatar(face, 135.dp) }
                    Text(name, Modifier.padding(top = 10.dp), color = Color.White, style = Texts.callName, maxLines = 2, overflow = TextOverflow.Ellipsis,
                        textAlign = TextAlign.Center)
                    if (active) CallDuration(started) else Text(when {
                        client.busy || call?.connecting == true -> "Connecting…"
                        group && incoming -> "Incoming group call"
                        incoming -> "Incoming call"
                        else -> "Calling…"
                    }, Modifier.padding(top = 6.dp), color = Color.White, style = Texts.callStatus)
                    if (group && !locked) {
                        Text(if (incoming) "${call.hostName.ifBlank { "Someone in the group" }} started this call." else people,
                            Modifier.padding(top = 6.dp), color = Color.White, style = Texts.callStatus,
                            maxLines = 2, overflow = TextOverflow.Ellipsis, textAlign = TextAlign.Center)
                    }
                    if (theirs.isNotEmpty()) CallNews(theirs)
                    else if (!locked && call?.reconnecting != true) Text(when (call?.route) {
                        "mixed" -> "Connected"
                        "lan" -> "Local network"
                        "p2p_wifi" -> "Wi-Fi Direct"
                        "bluetooth" -> "Bluetooth"
                        "internet" -> "Internet"
                        else -> if (call?.phase == Phase.Active) "Connected" else ""
                    }, Modifier.padding(top = 6.dp), color = Color.White.copy(.86f), style = Texts.callStatus)
                }
                Spacer(Modifier.weight(2f))
            }
            Column(Modifier.callPanel().then(if (picture) Modifier.background(Color.Black.copy(.68f), androidx.compose.foundation.shape.RoundedCornerShape(26.dp))
                .padding(vertical = 8.dp) else Modifier), horizontalAlignment = Alignment.CenterHorizontally) {
                val status = when {
                    group && incoming && call.conferenceMedia -> "Answering turns on your microphone."
                    group && incoming -> "Answering turns on your microphone. Only the host can share video or a screen."
                    call?.reconnecting == true -> when (video?.source) {
                        Source.Screen -> "Sharing paused · Microphone off"
                        Source.Camera -> "Video paused · Microphone off"
                        else -> "Waiting for a connection…"
                    }
                    incoming -> "Answering turns on your microphone."
                    client.micUnavailable -> "Microphone unavailable. Tap Unmute to retry."
                    video?.sendingPaused == true && sending != null && sending.source != Source.Off ->
                        (if (sending.source == Source.Screen) "Sharing paused" else "Video paused") +
                            (if (client.muted) " · Microphone off" else if (video.waiting) " · Voice call continues" else " · Weak connection")
                    unsent && video?.cameraReducing == true -> "Adjusting camera video for Bluetooth…"
                    unsent && unseen -> "${if (group) "The others" else who.ifBlank { "They" }} can’t see you right now."
                    unsent && theirs.isEmpty() -> "Connecting video…"
                    sending?.source == Source.Screen -> if (client.muted) "Sharing screen · Microphone off" else "Sharing your screen"
                    video?.interrupted == Source.Screen -> "Screen sharing stopped · Voice call continues"
                    video?.interrupted == Source.Camera -> "Camera stopped · Voice call continues"
                    client.muted -> "Microphone off"
                    warn -> ""
                    picture -> if (video?.remote == Source.Screen) "Shared screen" else "Encrypted video"
                    showLimit && group && !hosting && call?.conferenceMedia != true -> "Only the host can share video or a screen."
                    showLimit && video?.canReceive == true -> "Can receive video only"
                    showLimit -> "Voice only · Video unavailable"
                    active && call?.continuing == true && call.route != "mixed" -> "The group call is continuing."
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
                fun end() { if (client.call?.key == call?.key && client.call?.phase == call?.phase) client.end() }
                Row(Modifier.fillMaxWidth().padding(vertical = 12.dp), if (active) Arrangement.Start else Arrangement.SpaceEvenly) {
                    if (active) {
                        val part = Modifier.weight(1f)
                        CallControl(if (client.speaker) R.drawable.msg_call_earpiece else R.drawable.msg_call_speaker,
                            if (client.speaker) "Default" else "Speaker", part, selected = client.speaker, click = client::route)
                        if (sending != null) VideoButtons(sending)
                        CallControl(if (client.muted) R.drawable.msg_voice_muted else R.drawable.msg_voice_unmuted,
                            if (client.muted) "Unmute" else "Mute", part, selected = client.muted, click = client::mute)
                        CallControl(R.drawable.msg_endcall, if (call?.leaveOnly == true) "Leave call" else "End call", part, callEnd, click = ::end)
                    } else {
                        if (incoming && !client.busy) CallControl(R.drawable.msg_calls, "Answer", color = callAccept, large = true) {
                            accept(DialRequest(call.key.peer, name, call.key))
                        }
                        CallControl(R.drawable.msg_endcall, if (incoming) "Decline" else if (call?.leaveOnly == true) "Leave call" else "End call",
                            color = callEnd, large = true, click = ::end)
                    }
                }
            }
        }
        }) {
            // Keep Camera2's preview surface alive behind the opaque video.
            if (active && video?.source == Source.Camera && !video.sendingPaused) CameraPreview(video,
                if (gallery != null) Modifier.safeDrawingPadding().padding(top = 82.dp, end = 14.dp)
                else Modifier.windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Horizontal)).padding(end = 14.dp, bottom = 28.dp))
        }
    }
}

/** What is missing from the other side, in a call that is running. */
@Composable
private fun CallNews(text: String, style: TextStyle = Texts.callStatus) {
    if (text.isNotEmpty()) Text(text, Modifier.padding(top = 6.dp).semantics { liveRegion = LiveRegionMode.Polite },
        color = Color.White, style = style, textAlign = TextAlign.Center)
}

@Composable
internal fun CallDuration(start: Long, style: TextStyle = Texts.callStatus) {
    var seconds by remember(start) { mutableLongStateOf((SystemClock.elapsedRealtime() - start) / 1000) }
    LaunchedEffect(start) {
        while (true) {
            seconds = (SystemClock.elapsedRealtime() - start) / 1000
            delay(500)
        }
    }
    Text(String.format(Locale.ROOT, "%02d:%02d", seconds / 60, seconds % 60),
        Modifier.padding(top = 6.dp), color = Color.White, style = style)
}
