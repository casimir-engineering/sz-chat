package org.telegram.friends

import org.json.JSONObject
import java.util.Base64

// A direct call belongs to exactly one helper, peer and call ID. Never restore
// consent from a helper snapshot, a saved activity, or a microphone grant.
internal data class CallKey(
    val id: String, val peer: String, val conference: Boolean = false, val host: Boolean = false,
) {
    fun fields() = JSONObject().put("call_id", id)
}

internal enum class Phase { Incoming, Outgoing, Active }

internal data class DirectCall(
    val key: CallKey, val name: String, val phase: Phase, val route: String, val connecting: Boolean = false,
    val participants: Int = 0, val hostName: String = "",
    val conferenceMedia: Boolean = false, val continuing: Boolean = false,
    val reconnecting: Boolean = false, val continuityReady: Boolean? = null,
    /** A call between two people whose connection is gone for the moment. The core looks for a new one. */
    val interrupted: Boolean = false,
) {
    val needsLeaveWarning get() = phase == Phase.Active && key.conference && conferenceMedia &&
        participants >= 3 && route == "mixed" && !reconnecting && continuityReady == false
    val canPublish get() = !key.conference || key.host || conferenceMedia
    val leaveOnly get() = key.conference && (!key.host || conferenceMedia)
    fun usable(consent: CallKey?) = when (phase) {
        Phase.Incoming -> consent == null
        Phase.Outgoing, Phase.Active -> consent == key
    }
}

internal fun groupCallsEnabled(capabilities: Set<String>) =
    "calls.direct" in capabilities && "calls.group" in capabilities

internal fun callableGroup(group: JSONObject?, id: String) =
    validGroupId(id) && group?.string("group_id") == id && group.string("state") == "active" &&
        group.opt("is_creator") == true && group.string("title").isNotBlank()

internal fun readCall(data: JSONObject, allowGroup: Boolean = false): DirectCall? {
    val phase = when (data.string("state")) {
        "incoming" -> Phase.Incoming
        "outgoing" -> Phase.Outgoing
        "active" -> Phase.Active
        "idle" -> return null
        else -> error("Unexpected call state")
    }
    val id = data.string("call_id")
    val peer = data.string("conversation_id")
    check(id.isNotBlank() && peer.isNotBlank())
    // The core chooses the connection. Its name is only shown: one that this app doesn't know never ends a call.
    val route = data.string("route").lowercase()
    check(data.isNull("conference") || data.opt("conference") is Boolean)
    val conference = data.optBoolean("conference")
    val host = conference && data.optBoolean("host")
    if (conference) {
        check(allowGroup && data.opt("host") is Boolean && validGroupId(peer) && data.string("group_id") == peer)
        check(if (host) phase != Phase.Incoming else phase != Phase.Outgoing)
    } else check(data.string("group_id").isEmpty())
    val full = conference && data.opt("conference_media") == true
    val continuing = conference && data.opt("continuing") == true
    val reconnecting = conference && data.opt("reconnecting") == true
    check((!continuing && !reconnecting) || (phase == Phase.Active && !host))
    return DirectCall(CallKey(id, peer, conference, host), data.string("name"), phase, route,
        phase == Phase.Outgoing && data.optBoolean("connecting"),
        if (conference) data.optInt("participants").coerceAtLeast(0) else 0,
        if (conference) data.string("host_name") else "", full, continuing, reconnecting,
        if (full) data.opt("continuity_ready") as? Boolean else null, data.opt("interrupted") == true)
}

internal fun callablePeer(row: JSONObject?) = row != null && !isLinkedRef(row.string("conversation_id")) &&
    row.string("conversation_id").isNotBlank() && row.string("conversation_id") != "you" &&
    row.string("kind") !in setOf("you", "group") && row.string("drop_label").isNotBlank() &&
    // A pending file offer does not invalidate an accepted identity.
    (row.isNull("waiting") || row.optJSONObject("waiting")?.string("kind") == "offer") &&
    !row.optBoolean("blocked")

internal const val SAMPLE_HZ = 48000
internal const val FRAME_MS = 20L
internal const val FRAME_BYTES = SAMPLE_HZ * 2 / 50
internal const val PLAYBACK_FRAMES = 6
private const val FRAME_CHARS = (FRAME_BYTES + 2) / 3 * 4

internal fun pollFields(call: DirectCall?, consent: CallKey?, muted: Boolean, frame: ByteArray?): JSONObject {
    val fields = call?.key?.fields() ?: JSONObject()
    if (call?.phase == Phase.Active && call.usable(consent) && !call.reconnecting && !muted && frame?.size == FRAME_BYTES) {
        fields.put("audio", Base64.getEncoder().encodeToString(frame))
    }
    return fields
}

// The last few packets are useful after a hiccup. Never let old audio queue up
// unbounded behind newer speech or play across calls.
internal fun receivedAudio(result: JSONObject, previous: CallKey?, current: DirectCall?): List<ByteArray> {
    if (current?.phase != Phase.Active || current.reconnecting || previous != current.key) return emptyList()
    val packets = result.optJSONArray("audio") ?: return emptyList()
    return (maxOf(0, packets.length() - PLAYBACK_FRAMES) until packets.length()).mapNotNull { i ->
        val packet = packets.opt(i) as? String ?: return@mapNotNull null
        if (packet.length != FRAME_CHARS) return@mapNotNull null
        runCatching { Base64.getDecoder().decode(packet) }.getOrNull()?.takeIf { it.size == FRAME_BYTES }
    }
}


// Time spent awaiting capture, sending and receiving already counts toward
// the frame interval. A late poll must never add another sleep.
internal fun pollDelay(phase: Phase?, elapsed: Long, queuedAudio: Boolean = false): Long {
    val interval = when (phase) {
        null -> 800L
        Phase.Active -> if (queuedAudio) FRAME_MS / 2 else FRAME_MS
        else -> 250L
    }
    return (interval - elapsed).coerceAtLeast(0L)
}


// The listener permits signaling only. Continuing an accepted call out of
// view needs a microphone foreground service (including screen projection).
// Pending promotion permits signaling alone during the authorized handoff.
internal fun canPollCalls(
    resumed: Boolean, listening: Boolean, microphoneService: Boolean,
    phase: Phase?, connecting: Boolean, holdingPrompt: Boolean, microphonePromotionPending: Boolean = false,
): Boolean = when {
    resumed || holdingPrompt -> true
    connecting || phase == Phase.Outgoing || phase == Phase.Active -> microphoneService || microphonePromotionPending
    else -> listening
}

// While Android owns the first microphone prompt we may keep this exact
// invitation alive. An outgoing request, idle listener or active call does not qualify.
internal fun holdingIncoming(call: DirectCall?, invite: CallKey?) =
    call?.phase == Phase.Incoming && call.key == invite


// A short pause for the microphone prompt must not discard the exact
// invitation. Leave active media and arbitrary background listeners out.
internal fun keepDuringPermission(call: DirectCall?, target: DialRequest?): Boolean =
    target != null && if (call == null) target.incoming == null else holdingIncoming(call, target.incoming)

internal fun endedBeforeAnswer(call: DirectCall?, reason: String = ""): String? = when {
    call?.reconnecting == true -> "Couldn’t reconnect to the group call."
    reason == "connection_lost" -> "The connection was lost. Try calling again."
    reason == "no_sound" -> "The sound didn’t start on the other side. Try calling again."
    call?.phase != Phase.Outgoing -> null
    reason == "needs_update" -> "${call.name.ifBlank { "This person" }} needs a newer version of SZ Chat to take this call."
    call.key.conference -> "No one joined the group call."
    call.connecting -> "Couldn’t connect. Check that both devices are online."
    else -> "Call wasn’t answered."
}
