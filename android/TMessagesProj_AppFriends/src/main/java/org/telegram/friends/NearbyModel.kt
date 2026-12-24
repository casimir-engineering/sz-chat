package org.telegram.friends

import org.json.JSONObject

internal enum class NearbyState { Incoming, Pending, Invite, Chat, Updating }

internal data class NearbyPerson(
    val id: String,
    val name: String,
    val subtitle: String,
    val state: NearbyState,
    val avatar: JSONObject?,
    val found: JSONObject?,
    val offers: Set<String>,
    val unconfirmed: Boolean = false,
    // Someone who asks through a linked app.
    val app: JSONObject? = null,
) {
    val key get() = (if (state == NearbyState.Invite) "public/" else "conversation/") + id
    val request get() = state == NearbyState.Incoming || state == NearbyState.Pending
    fun fields(action: String): JSONObject {
        require(action in offers)
        return when (action) {
            "send_request" -> {
                require(state == NearbyState.Invite)
                JSONObject().put("nearby_id", id)
            }
            "accept_request", "decline_request" -> {
                require(state == NearbyState.Incoming)
                JSONObject().put("conversation_id", id)
            }
            "cancel_request" -> {
                require(state == NearbyState.Pending)
                JSONObject().put("conversation_id", id)
            }
            else -> throw IllegalArgumentException()
        }
    }
}

private fun JSONObject.safeOffer() = isNull("arm") && isNull("confirm") && !optBoolean("disabled")

internal fun incomingRequest(row: JSONObject) = !row.optBoolean("blocked") &&
    row.optJSONObject("waiting")?.string("kind") == "request" &&
    row.string("request_direction") in setOf("", "incoming") &&
    // An app takes a moment to answer. Its request stays in place meanwhile.
    (isAppRequest(row.string("conversation_id")) ||
        row.entries("actions").any { it.string("action") in setOf("accept_request", "decline_request") && it.safeOffer() })

internal fun isAppRequest(id: String) = id.startsWith("request:")

// A public discovery handle expires. It must never be looked up by display name,
// or used as a conversation ID. Requests outlive discovery on the list stream.
internal fun nearbyPeople(inbox: JSONObject?, nearby: JSONObject?, answered: Set<String> = emptySet()): List<NearbyPerson> {
    val contacts = dialogs(inbox, null).associateBy { it.string("conversation_id") }
    val discovered = nearby?.entries("people").orEmpty()
    val linked = discovered.filter { it.string("conversation_id").isNotBlank() }.associateBy { it.string("conversation_id") }
    val result = mutableListOf<NearbyPerson>()
    for ((id, row) in contacts) {
        if (id == "you" || isLinkedRef(id) || row.string("kind") in setOf("you", "group") || row.optBoolean("blocked")) continue
        val nearbyRow = linked[id]
        val incoming = incomingRequest(row)
        val pending = row.string("request_direction") == "outgoing" && row.isNull("waiting") && row.string("drop_label").isBlank()
        val accepted = row.string("drop_label").isNotBlank() && row.optJSONObject("waiting")?.string("kind") != "key_change"
        val state = when {
            incoming -> NearbyState.Incoming
            pending -> NearbyState.Pending
            nearbyRow == null && id !in answered -> continue
            accepted -> NearbyState.Chat
            nearbyRow != null -> NearbyState.Updating
            else -> continue
        }
        val offers = when (state) {
            NearbyState.Incoming -> row.entries("actions").filter { it.safeOffer() }
                .map { it.string("action") }.intersect(setOf("accept_request", "decline_request"))
            NearbyState.Pending -> setOf("cancel_request")
            else -> emptySet()
        }
        val subtitle = when (state) {
            NearbyState.Incoming, NearbyState.Pending -> row.string("subtitle")
            NearbyState.Chat -> nearbyRow?.string("subtitle") ?: "Friend"
            else -> nearbyRow?.string("status_label").orEmpty()
        }
        result += NearbyPerson(id, row.string("title"), subtitle, state, row.optJSONObject("avatar"),
            nearbyRow?.optJSONObject("found"), offers, row.optBoolean("unconfirmed_answer"),
            row.optJSONObject("app").takeIf { isAppRequest(id) })
    }
    for (person in discovered) {
        val handle = person.string("nearby_id")
        val action = person.optJSONObject("action") ?: continue
        if (handle.isBlank() || person.string("conversation_id").isNotBlank() || person.optBoolean("blocked") ||
            action.string("action") != "send_request" || !action.safeOffer()) continue
        result += NearbyPerson(handle, person.string("title"), person.string("subtitle"), NearbyState.Invite,
            person.optJSONObject("avatar"), person.optJSONObject("found"), setOf("send_request"))
    }
    return result.distinctBy { it.key }.sortedBy { it.state.ordinal }
}

internal fun nearbyAction(snapshot: JSONObject?, command: String, settings: String = ""): Boolean {
    val key = when (command) {
        "start_visibility" -> "visibility".takeIf { snapshot?.optJSONObject("visibility")?.string("state") == "hidden" }
        "stop_visibility" -> "visibility".takeIf { snapshot?.optJSONObject("visibility")?.string("state") == "visible" }
        "activate", "open_settings" -> ""
        else -> null
    } ?: return false
    if (command == "open_settings" && settings !in setOf("wifi", "bluetooth", "bluetooth_privacy", "local_network_privacy")) return false
    return (if (key.isEmpty()) listOf("alert", "note") else listOf(key)).any {
        val action = snapshot?.optJSONObject(it)?.optJSONObject("action")
        action != null && action.string("action") == command && action.safeOffer() && action.string("settings_target") == settings
    }
}
