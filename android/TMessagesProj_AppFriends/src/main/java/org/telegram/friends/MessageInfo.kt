package org.telegram.friends

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.window.SecureFlagPolicy
import app.shenzhen.friends.embed.SZFriends
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import org.json.JSONObject

internal const val DEBUG_PRIVACY_NOTE = "No identifying diagnostics are recorded or shared."

internal data class MessageKey(val scope: HistoryScope, val id: String) {
    // These identifiers select a row in the embedded helper only. Debug mode
    // never changes this lookup or causes any extra message query.
    fun request() = JSONObject().put("message_id", id).apply {
        if (scope.group != null) put("group_id", scope.group)
        else put("conversation_id", requireNotNull(scope.direct))
    }
}

internal fun messageKey(scope: HistoryScope, item: JSONObject): MessageKey? {
    val kind = item.string("kind")
    if (scope.global || (kind != "message" && !(kind == "transfer" && scope.direct != null))) return null
    val id = item.string(if (scope.group != null) "history_id" else "item_id")
    return if (id.isBlank()) null else MessageKey(scope, id)
}

/** Discard the helper response immediately. Only local labels and bounded
 * integers can enter Compose state, regardless of the debug preference. */
internal class RouteDetails private constructor(val title: String, val route: String, val hops: Int?) {
    companion object {
        fun read(response: JSONObject): RouteDetails {
            val (route, valid) = when (response.opt("route") as? String) {
                "bluetooth" -> "Bluetooth" to 1..7
                "lan" -> "Local network" to 1..1
                "p2p_wifi" -> "Wi-Fi Direct" to 1..1
                "internet" -> "Internet" to 1..1
                "relay" -> "Relay" to 2..3
                "mailbox" -> "Offline relay" to 2..2
                "mixed" -> "Multiple routes" to 1..7
                else -> "Unknown" to IntRange.EMPTY
            }
            // The presence of this legacy field means the count includes an
            // earlier link. Never access the field's contents or that count.
            if (response.has("prior_route") || response.opt("forwarded") == true)
                return RouteDetails("Final link", route, null)
            val hops = when (val value = response.opt("hops")) {
                is Int -> value.takeIf { it in 1..7 }
                is Long -> value.takeIf { it in 1L..7L }?.toInt()
                else -> null
            }
            return RouteDetails("Route", route, hops?.takeIf { it in valid })
        }
    }
}

@Composable
private fun showPrivacyNote(): Boolean {
    val ready by FriendsHost.ready.collectAsState()
    val inbox by FriendsHost.list.collectAsState()
    val owner = inbox?.optJSONObject("footer")?.string("friends_id").orEmpty()
    var show by remember(owner, ready) { mutableStateOf(false) }
    LaunchedEffect(owner, ready) {
        if (ready && owner.isNotBlank() && SZFriends.role() == "standalone")
            watchNativeView("settings", owner) { show = it.optJSONObject("mesh")?.opt("debug") == true }
    }
    return show
}

@Composable
internal fun messageInfoAction(scope: HistoryScope, item: JSONObject,
    lookup: suspend (JSONObject) -> JSONObject = { FriendsHost.call("message_info", it) }): (() -> Unit)? {
    if ("mesh.relay" !in FriendsHost.helperCapabilities()) return null
    val key = messageKey(scope, item) ?: return null
    var open by remember(key) { mutableStateOf(false) }
    if (open) {
        val showNote = showPrivacyNote()
        var details by remember(key) { mutableStateOf<RouteDetails?>(null) }
        var failed by remember(key) { mutableStateOf(false) }
        var retry by remember(key) { mutableIntStateOf(0) }
        LaunchedEffect(key, retry) {
            failed = false
            try {
                check(SZFriends.role() == "standalone")
                details = RouteDetails.read(lookup(key.request()))
            } catch (cancel: CancellationException) {
                throw cancel
            } catch (_: Exception) {
                failed = true
            }
        }
        AlertDialog(
            properties = DialogProperties(securePolicy = SecureFlagPolicy.SecureOn),
            onDismissRequest = { open = false },
            title = { Text("Message info") },
            text = {
                Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    if (failed) {
                        Text("Message details unavailable.")
                        TextButton(onClick = { retry++ }) { Text("Retry") }
                    }
                    details?.let { safe ->
                        InfoRow(safe.title, safe.route)
                        safe.hops?.let { InfoRow("Hops", it.toString()) }
                    }
                    if (showNote) Text(DEBUG_PRIVACY_NOTE, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            },
            confirmButton = { TextButton(onClick = { open = false }) { Text("Close") } }
        )
    }
    return { open = true }
}

@Composable
private fun InfoRow(title: String, value: String) {
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
        Text(title, Modifier.padding(end = 12.dp), color = MaterialTheme.colorScheme.onSurfaceVariant)
        Text(value, Modifier.weight(1f, fill = false), fontWeight = FontWeight.Medium)
    }
}
