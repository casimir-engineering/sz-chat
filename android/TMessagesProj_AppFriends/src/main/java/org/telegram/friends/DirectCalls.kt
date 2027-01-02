package org.telegram.friends

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.os.SystemClock
import androidx.compose.runtime.*
import app.shenzhen.friends.embed.SZFriends
import app.shenzhen.friends.plugin.FriendsException
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.*
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import org.json.JSONObject

internal data class DialRequest(
    val peer: String, val name: String, val incoming: CallKey? = null, val group: GroupSession? = null,
    val video: Boolean = false,
) {
    fun startFields() = JSONObject().put(if (group != null) "group_id" else "conversation_id", peer)
    fun matches(key: CallKey): Boolean = peer == key.peer && when {
        incoming != null -> key == incoming
        group != null -> key.conference && key.host
        else -> !key.conference
    }
}

internal interface CallControls {
    val call: DirectCall?
    val muted: Boolean
    val micUnavailable: Boolean get() = false
    val speaker: Boolean
    val busy: Boolean
    val startedAt: Long? get() = null
    /** Sound of the other side has arrived in this call. */
    val heard: Boolean get() = true
    fun end(reason: String? = null)
    fun mute()
    fun route()
}

// Main-thread state for a single signed-in identity. The helper enforces a
// direct authenticated transport. A call on another device grants no access
// to this microphone. One poll at a time, including while changing state.
internal class DirectCalls(
    private val context: Context,
    val account: String,
    private val scope: CoroutineScope,
) : CallControls {
    override var call by mutableStateOf<DirectCall?>(null)
        private set
    var confirm by mutableStateOf<DialRequest?>(null)
    private var permissionRequest by mutableStateOf<DialRequest?>(null)
    var permission: DialRequest?
        get() = permissionRequest
        set(value) {
            permissionRequest = value
            if (value?.incoming != null) BackgroundCalls.refresh()
        }
    var error by mutableStateOf<String?>(null)
    override var muted by mutableStateOf(false)
        private set
    override var micUnavailable by mutableStateOf(false)
        private set
    override var speaker by mutableStateOf(false)
        private set
    override var busy by mutableStateOf(false)
        private set
    override var startedAt by mutableStateOf<Long?>(null)
        private set
    override var heard by mutableStateOf(false)
        private set
    /** A video call was started, and its camera has yet to be. */
    var camera by mutableStateOf(false)
    private var consent: CallKey? = null
    private var audio: CallAudio? = null
    private var audioJob: Job? = null
    private var audioFocusDeferred = false
    private val gate = Mutex()
    private val wake = Channel<Unit>(Channel.CONFLATED)
    private var revision = 0
    private var closed = false
    private var ringingSince = 0L
    // The library says when a call appears, so nothing has to be asked until then.
    private var announced = false
    private var listening = false
    private var microphoneService = false
    private var microphoneGeneration: Int? = null
    private var microphoneDeadline: Long? = null
    private var microphoneTimeout: Job? = null
    private val microphonePromotionPending get() = microphoneDeadline?.let { SystemClock.elapsedRealtime() < it } == true

    val requestedMicrophone: Int?
        get() = microphoneGeneration?.takeIf { it == revision && (microphoneService || microphonePromotionPending) }

    init { scope.launch { FriendsHost.callChanges.collect { wake.trySend(Unit) } } }
    private var resumed = false
    var video by mutableStateOf<CallVideo?>(null)
        private set
    private val microphoneAllowed get() = resumed || microphoneService || video?.sharing == true
    private val captureMuted get() = muted || !microphoneAllowed || call?.reconnecting == true
    private val polling get() = !closed && canPollCalls(
        resumed, listening, microphoneService || video?.sharing == true, call?.phase, busy || consent != null,
        video?.prompt == true || holdingIncoming(call, permission?.incoming), microphonePromotionPending,
    )

    fun belongsTo(id: String) = !closed && id == account

    val groupsEnabled = groupCallsEnabled(FriendsHost.helperCapabilities())
    val groupMedia = groupsEnabled && "calls.group.media" in FriendsHost.helperCapabilities()

    private fun current() = FriendsHost.ready.value && SZFriends.role() == "standalone" &&
        FriendsHost.list.value?.optJSONObject("footer")?.string("friends_id") == account

    private suspend fun request(intent: String, fields: JSONObject): JSONObject {
        check(current())
        return withContext(Dispatchers.Default) {
            check(current())
            FriendsHost.call(intent, fields, timeoutMs = 3000)
        }
    }

    /** [unanswered]: it stopped ringing here, and the person didn't decline it. */
    private fun hangUp(key: CallKey, unanswered: Boolean = false) {
        // Queue the decline before the next idle poll. Otherwise the helper
        // can return the same invitation and ring again while ending it.
        FriendsHost.scope.launch(Dispatchers.Main.immediate) {
            gate.withLock { runCatching { request("call_end", key.fields().apply { if (unanswered) put("unanswered", true) }) } }
        }
    }

    private fun reset() {
        revision++
        clearMicrophoneRequest()
        call?.let { CallHistory.ended(it, startedAt) }
        camera = false
        heard = false
        startedAt = null
        video?.close()
        video = null
        clearAudio()
        audioFocusDeferred = false
        muted = false
        micUnavailable = false
        speaker = false
        call = null
        confirm = null
        permission = null
        consent = null
        busy = false
    }

    private fun clearAudio() {
        audio?.stop()
        audioJob?.cancel()
        audioJob = null
        audio = null
    }

    /** Without a [reason] it is the person who hangs up. */
    override fun end(reason: String?) {
        if (reason == null) call?.let { CallHistory.declined(it.key.id) }
        stop(reason, declined = reason == null)
    }

    private fun stop(reason: String? = null, declined: Boolean = false) {
        val last = call
        reset()
        if (last != null) hangUp(last.key, unanswered = last.phase == Phase.Incoming && !declined)
        reportEnd(last, reason)
        BackgroundCalls.refresh()
    }

    private fun reportEnd(last: DirectCall?, reason: String?) {
        error = if (reason != null && last?.phase == Phase.Active &&
            BackgroundCalls.presentCallFailure(this, last.key, reason)) null else reason
    }

    fun shutdown() {
        closed = true
        stop()
        wake.trySend(Unit)
    }

    fun setForeground(value: Boolean) {
        resumed = value
        if (!value) {
            // Never leave a camera publisher or private video decoder running
            // behind another app. Projection has its own visible service.
            video?.let {
                if (it.source == Source.Camera) it.stop()
                if (it.viewing) it.hide()
            }
        }
        updateAvailability()
    }

    fun cancelPermission(target: DialRequest) {
        if (permission !== target) return
        permission = null
        updateAvailability()
        BackgroundCalls.refresh()
    }

    fun setListening(value: Boolean) {
        listening = value
        updateAvailability()
    }

    // The visible action can keep signaling while the service starts. It grants no offscreen capture.
    fun requestMicrophoneService(generation: Int): Boolean {
        if (revision != generation || !resumed || !busy) return false
        if (requestedMicrophone == generation) return true
        microphoneGeneration = generation
        microphoneDeadline = SystemClock.elapsedRealtime() + MICROPHONE_HANDOFF_MS
        microphoneTimeout = scope.launch {
            delay(MICROPHONE_HANDOFF_MS)
            if (microphonePromotionFailed(generation)) BackgroundCalls.refresh()
        }
        return true
    }

    fun microphonePromotionFailed(generation: Int): Boolean {
        if (microphoneGeneration != generation || revision != generation) return false
        clearMicrophoneRequest()
        updateAvailability()
        return true
    }

    fun setMicrophoneService(generation: Int?) {
        if (generation == null) {
            if (microphoneService) clearMicrophoneRequest()
        } else {
            if (generation != requestedMicrophone) return
            if (!microphoneGranted()) {
                microphonePromotionFailed(generation)
                return
            }
            microphoneService = true
            clearMicrophoneDeadline()
        }
        updateAvailability()
    }

    private fun clearMicrophoneRequest() {
        microphoneGeneration = null
        microphoneService = false
        clearMicrophoneDeadline()
    }

    private fun clearMicrophoneDeadline() {
        microphoneDeadline = null
        microphoneTimeout?.cancel()
        microphoneTimeout = null
    }

    private fun updateAvailability() {
        if (!polling && !keepDuringPermission(call, permission) && (call != null || busy)) stop()
        audio?.let { if (it.muted != captureMuted) it.mute(captureMuted) }
        wake.trySend(Unit)
    }

    override fun mute() {
        val engine = audio ?: return
        micUnavailable = false
        muted = !muted
        engine.mute(captureMuted)
    }

    /** False while the sound isn’t there yet. */
    fun loud(): Boolean {
        if (!speaker && audio?.route(true) == true) speaker = true
        return speaker
    }

    override fun route() {
        if (audio?.route(!speaker) == true) speaker = !speaker
        else error = "That audio output isn’t available."
    }

    private fun install(next: DirectCall?, reason: String = "") {
        val before = call
        val missed = missedInvitation(before, next, answering = busy || permission != null)
            ?.takeIf { current() }
        if (next == null) {
            if (call != null || busy) reset()
            if (before?.phase == Phase.Incoming && reason in setOf("answered_elsewhere", "declined_elsewhere"))
                CallHistory.elsewhere(before.key.id, taken = reason == "answered_elsewhere")
            else missed?.let(BackgroundCalls::missed)
            endedBeforeAnswer(before, reason)?.let { reportEnd(before, it) }
            return
        }
        // A caller can cancel while Android is asking for permission and a
        // different invitation can arrive before the next poll. Forget the
        // previous answer, including consent, before presenting the new one.
        if (before != null && before.key != next.key && next.phase == Phase.Incoming) {
            reset()
            missed?.let(BackgroundCalls::missed)
        }
        if (!current() || !polling || !next.usable(consent) || call?.key?.let { it != next.key } == true ||
            (audio != null && next.phase != Phase.Active)) {
            hangUp(next.key, unanswered = next.phase == Phase.Incoming)
            reset()
            return
        }
        if (call == null) { confirm = null; permission = null; error = null }
        if (call?.key != next.key) ringingSince = SystemClock.elapsedRealtime()
        call = next
        CallHistory.began(next)
        // Talking to them, or calling them back, answers a call missed before.
        if (next.phase != Phase.Incoming && before?.phase != next.phase) IncomingNotifications.cancelMissed(context, next)
        if (next.phase != Phase.Active) return
        if (startedAt == null) {
            startedAt = SystemClock.elapsedRealtime()
            CallHistory.answered(next.key.id)
        }
        if (video == null || video?.conferenceMedia != next.conferenceMedia) {
            video?.close()
            video = CallVideo(context, { error = it }, ::updateAvailability,
                allowSend = next.canPublish, conferenceMedia = next.conferenceMedia)
        }
        if (before != null && (before.reconnecting != next.reconnecting || before.continuing != next.continuing)) {
            if (next.reconnecting || !before.continuing) video?.suspendMedia()
            audio?.dropPending()
            audio?.mute(captureMuted)
        }
        if (audio == null && microphoneAllowed && !(audioFocusDeferred && microphonePromotionPending)) {
            if (!microphoneGranted()) { end("Microphone permission is required for calls."); return }
            val stream = CallAudio(context) { video?.let { it.viewing || it.source != Source.Off } == true }
            if (captureMuted) stream.mute(true)
            if (next.interrupted) stream.waiting(true)
            val startedWhilePromotionPending = microphonePromotionPending
            audio = stream
            fun fail(reason: String) {
                scope.launch { if (audio === stream) end(reason) }
            }
            audioJob = scope.launch {
                try {
                    stream.run({ fail("Another app took over the sound. Call ended.") }) {
                        withContext(Dispatchers.Main.immediate) {
                            if (audio === stream) {
                                stream.mute(true)
                                muted = true
                                micUnavailable = true
                            }
                        }
                    }
                }
                catch (cancel: CancellationException) { throw cancel }
                catch (_: CallAudioFocusUnavailable) {
                    // Focus is acquired on IO. Android may already have hidden the activity when this request runs.
                    if (audio === stream && startedWhilePromotionPending && !audioFocusDeferred) {
                        audioFocusDeferred = true
                        clearAudio()
                    } else {
                        fail("The microphone or audio output is unavailable.")
                    }
                }
                catch (_: Exception) { fail("The microphone or audio output is unavailable.") }
            }
        }
        if (before?.interrupted != next.interrupted) audio?.waiting(next.interrupted)
    }

    private fun allowed(request: DialRequest): Boolean {
        if (request.incoming != null) return call?.phase == Phase.Incoming && request.incoming == call?.key &&
            request.incoming.peer == request.peer
        if (request.group != null) {
            val current = request.group.data
            return call == null && groupsEnabled && !request.group.failure && callableGroup(current, request.peer) &&
                current?.string("title") == request.name
        }
        val row = FriendsHost.list.value?.entries("rows")?.firstOrNull { it.string("conversation_id") == request.peer }
        return call == null && callablePeer(row) && row?.string("title") == request.name
    }

    private fun microphoneGranted() =
        context.checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED

    fun connect(target: DialRequest) {
        if (closed || !resumed || busy || permission != null || !microphoneGranted()) return
        if (!current() || !allowed(target)) {
            confirm = null
            if (call == null) error = "This call is no longer available."
            return
        }
        confirm = null
        busy = true
        camera = target.video
        val ticket = ++revision
        // The action and the permission grant both belong to a visible
        // activity. Promote before waiting for the helper or opening audio.
        BackgroundCalls.startMicrophone(context, this, ticket)
        scope.launch {
            gate.withLock {
                if (revision != ticket || (!microphoneAllowed && !microphonePromotionPending) ||
                    !microphoneGranted() || !allowed(target)) {
                    if (ticket == revision) {
                        clearMicrophoneRequest()
                        busy = false
                        if (resumed) error = "This call is no longer available."
                    }
                    return@withLock
                }
                try {
                    val result = if (target.incoming == null) {
                        request("call_start", target.startFields())
                    } else request("call_accept", target.incoming.fields())
                    val next = readCall(result, groupsEnabled)
                    if (revision != ticket || !polling) {
                        next?.let { hangUp(it.key) }
                        return@withLock
                    }
                    if (next?.phase == Phase.Incoming && target.incoming != next.key) {
                        clearMicrophoneRequest()
                        busy = false
                        install(next)
                        return@withLock
                    }
                    if (next == null || !target.matches(next.key) || next.phase == Phase.Incoming) {
                        next?.let { hangUp(it.key) }
                        end("This call is no longer available.")
                        return@withLock
                    }
                    consent = next.key
                    busy = false
                    install(next)
                } catch (failure: Exception) {
                    currentCoroutineContext().ensureActive()
                    if (revision == ticket) end(when ((failure as? FriendsException)?.code) {
                        "not_allowed" -> "This call isn’t possible right now. Please try again."
                        "busy" -> "There’s already a call in progress."
                        else -> "Couldn’t connect the call. Check your connection and try again."
                    })
                }
            }
            BackgroundCalls.refresh()
            wake.trySend(Unit)
        }
    }

    // A single process-owned poller follows the account across activities.
    // Without a listening service, idle polling sleeps when the UI hides.
    suspend fun poll() {
        while (!closed && currentCoroutineContext().isActive) {
            if (!polling) {
                wake.receive()
                continue
            }
            if (!current()) {
                if (call != null || busy) stop()
                FriendsHost.ready.first { it }
                delay(250)
                continue
            }
            val ticket = revision
            val started = SystemClock.elapsedRealtime()
            val previous = call
            val stream = audio
            val frame = if (stream != null && !captureMuted) stream.microphone() else null
            var dispatchedAt = 0L
            announced = false
            gate.withLock {
                if (ticket != revision || busy || !polling) return@withLock
                try {
                    val fields = pollFields(previous, consent, captureMuted, stream?.microphoneBytes(frame))
                    if (previous?.phase == Phase.Active && previous.usable(consent)) video?.append(fields)
                    if (fields.has("audio")) stream?.submittedFrame()
                    dispatchedAt = SystemClock.elapsedRealtime()
                    val response = request("call_poll", fields.put("events", true))
                    if (ticket != revision || !polling) return@withLock
                    val next = readCall(response, groupsEnabled)
                    install(next, response.string("reason"))
                    announced = next == null && response.optBoolean("events")
                    if (audio != null) {
                        if (previous?.reconnecting != true) {
                            receivedAudio(response, previous?.key, next).forEach { heard = true; audio?.enqueue(it) }
                        }
                        if (next?.phase == Phase.Active && next.key == previous?.key) {
                            video?.receive(response)
                            if (listOf(fields, response).any { it.string("video_kind") !in setOf("", "off") }) CallHistory.pictures(next.key.id)
                        }
                    }
                } catch (_: Exception) {
                    currentCoroutineContext().ensureActive()
                    // The helper keeps an invitation through a slow answer, so a busy or waking phone goes on ringing.
                    val ringing = call?.phase == Phase.Incoming && SystemClock.elapsedRealtime() - ringingSince < 30_000
                    if (ticket == revision && call != null && !ringing) {
                        val missed = missedInvitation(call, null, answering = busy || permission != null)
                        if (missed == null) end("Connection lost. Call ended.") else {
                            reset()
                            BackgroundCalls.missed(missed)
                            hangUp(missed.key, unanswered = true)
                        }
                    }
                }
            }
            if (previous != call) BackgroundCalls.refresh()
            val now = SystemClock.elapsedRealtime()
            val queuedAudio = stream === audio && stream?.microphoneQueued() == true
            val phase = call?.phase
            // Recover a short capture backlog without sending polls back to
            // back after waiting for a frame. The helper rejects PCM sent
            // less than 7 ms apart.
            val wait = maxOf(pollDelay(phase, now - started, queuedAudio),
                if (phase == Phase.Active && dispatchedAt != 0L) pollDelay(phase, now - dispatchedAt, true) else 0L)
            when {
                call != null -> delay(wait)
                announced -> wake.receive()
                else -> withTimeoutOrNull(wait) { wake.receive() }
            }
        }
    }
}

private const val MICROPHONE_HANDOFF_MS = 1_500L
