package org.telegram.friends

import androidx.compose.runtime.*
import kotlinx.coroutines.awaitCancellation
import org.json.JSONArray
import org.json.JSONObject

// Local snapshots only. No helper activation, permissions or actual discovery.
internal class NearbyFixture : NearbySession {
    private fun incoming(id: String, name: String) = JSONObject().put("title", name)
        .put("conversation_id", id).put("subtitle", "Wants to be friends")
        .put("request_direction", "incoming").put("waiting", JSONObject().put("kind", "request"))
        .put("actions", JSONArray().put(action("accept_request")).put(action("decline_request")))
    private fun action(command: String) = JSONObject().put("action", command)
    private fun visibility(show: Boolean) = JSONObject().put("state", if (show) "visible" else "hidden")
        .put("remaining_label", "4:57").put("action", action(if (show) "stop_visibility" else "start_visibility"))
    private val found = JSONObject().put("methods", JSONArray().put("lan")).put("label", "On your network")
    private val stranger = JSONObject().put("nearby_id", "public").put("title", "Mei Liu")
        .put("subtitle", "Visible now").put("action", action("send_request")).put("found", found)
    private val alex = JSONObject().put("conversation_id", "alex").put("title", "Alex Chen")
        .put("subtitle", "On your network").put("found", found)
    var inbox by mutableStateOf(JSONObject().put("rows", JSONArray().put(incoming("alex", "Alex Chen"))))
    override var data by mutableStateOf(JSONObject().put("visibility", visibility(false))
        .put("methods", JSONArray().put(JSONObject().put("state", "working").put("label", "On your network")))
        .put("people", JSONArray().put(stranger)))
    override val failure = false
    var opened by mutableStateOf(false)
    override fun retry() = error("Unexpected retry")
    override suspend fun act(person: NearbyPerson?, command: String, target: String) {
        val fields = person?.fields(command)
        val rows = inbox.entries("rows").toMutableList()
        when (command) {
            "start_visibility", "stop_visibility" -> {
                check(nearbyAction(data, command))
                data = JSONObject(data.toString()).put("visibility", visibility(command == "start_visibility"))
            }
            "send_request" -> {
                check(fields?.string("nearby_id") == "public")
                rows.add(JSONObject().put("conversation_id", "mei").put("title", "Mei Liu")
                    .put("request_direction", "outgoing").put("subtitle", "Request sent"))
                data = JSONObject(data.toString()).put("people", JSONArray())
            }
            "accept_request" -> {
                check(fields?.string("conversation_id") == "alex")
                rows.removeAll { it.string("conversation_id") == "alex" }
                rows.add(JSONObject(alex.toString()).put("drop_label", "Send"))
                data = JSONObject(data.toString()).put("people", JSONArray().put(alex))
            }
            "cancel_request" -> {
                check(fields?.string("conversation_id") == "mei")
                rows.removeAll { it.string("conversation_id") == "mei" }
                rows.add(incoming("bo", "Bo Wang"))
            }
            "decline_request" -> {
                check(fields?.string("conversation_id") == "bo")
                rows.removeAll { it.string("conversation_id") == "bo" }
            }
            else -> error("Unexpected request")
        }
        inbox = JSONObject().put("rows", JSONArray(rows))
    }
    override suspend fun requestCard(person: NearbyPerson, update: (JSONObject) -> Unit) {
        update(JSONObject().put("comparison_code", "310 726").put("code_prompt", "Compare both screens before accepting."))
        awaitCancellation()
    }
}
