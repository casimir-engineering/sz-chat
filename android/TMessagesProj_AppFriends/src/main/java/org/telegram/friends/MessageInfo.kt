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
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import org.json.JSONObject

private const val NODE_PAGE = 32

internal data class MessageKey(val scope: HistoryScope, val id: String) {
    fun request(offset: Int = 0) = JSONObject().put("message_id", id).apply {
        require(offset >= 0 && offset % NODE_PAGE == 0)
        put("offset", offset)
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

internal data class RouteDetails(val route: String, val hops: Int?, val nodes: List<List<String>>,
                                 val nextOffset: Int? = null) {
    companion object {
        private fun label(route: String) = when (route) {
            "bluetooth" -> "Bluetooth"
            "lan" -> "Local network"
            "p2p_wifi" -> "Wi-Fi Direct"
            "internet" -> "Internet"
            "relay" -> "Relay"
            "mailbox" -> "Offline relay"
            "mixed" -> "Multiple routes"
            else -> "Unknown"
        }

        fun read(result: JSONObject, debug: Boolean, offset: Int = 0): RouteDetails {
            val last = label(result.string("route"))
            val prior = result.string("prior_route")
            // The creator may use the same transport on both legs. Preserve
            // both observations even when the two labels match.
            val route = if (prior.isBlank()) last else "${label(prior)} → $last"
            val hops = (result.opt("hops") as? Int)?.takeIf { it >= 0 }
            val nodes = if (!debug) emptyList() else result.entries("nodes").mapNotNull { node ->
                listOf("name", "address", "info").map { node.string(it) }.filter(String::isNotBlank)
                    .takeIf { it.isNotEmpty() }
            }
            val next = (result.opt("next_offset") as? Int)?.takeIf {
                debug && it > offset && it - offset == NODE_PAGE
            }
            return RouteDetails(route, hops, nodes, next)
        }
    }
}

@Composable
internal fun messageInfoAction(scope: HistoryScope, item: JSONObject,
    lookup: suspend (JSONObject) -> JSONObject = { FriendsHost.call("message_info", it) }): (() -> Unit)? {
    if ("mesh.relay" !in FriendsHost.helperCapabilities()) return null
    val key = messageKey(scope, item) ?: return null
    var open by remember(key) { mutableStateOf(false) }
    if (open) {
        val settings = nativeView("settings")
        val debug = settings?.optJSONObject("mesh")?.opt("debug") == true
        var offset by remember(key) { mutableIntStateOf(0) }
        var result by remember(key) { mutableStateOf<JSONObject?>(null) }
        var loaded by remember(key) { mutableIntStateOf(-1) }
        var failed by remember(key) { mutableStateOf(false) }
        var retry by remember(key) { mutableIntStateOf(0) }
        LaunchedEffect(key, offset, retry) {
            failed = false
            val requested = offset
            try {
                result = lookup(key.request(requested))
                loaded = requested
            }
            catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { failed = true }
        }
        AlertDialog(
            properties = DialogProperties(securePolicy = SecureFlagPolicy.SecureOn),
            onDismissRequest = { open = false },
            title = { Text("Message info") },
            text = {
                val details = result?.let { RouteDetails.read(it, debug, loaded) }
                Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    if (failed) {
                        Text("Message details unavailable.")
                        TextButton(onClick = { retry++ }) { Text("Retry") }
                    }
                    if (details != null) {
                        InfoRow("Route", details.route)
                        InfoRow("Hops", details.hops?.toString() ?: "Unknown")
                        if (debug && (loaded > 0 || details.nextOffset != null)) {
                            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                                val padding = PaddingValues(horizontal = 2.dp)
                                if (loaded > 0) TextButton(contentPadding = padding, enabled = offset == loaded || failed,
                                    onClick = { offset = loaded - NODE_PAGE }) { Text("Previous page") }
                                details.nextOffset?.let { next ->
                                    TextButton(contentPadding = padding, enabled = offset == loaded,
                                        onClick = { offset = next }) { Text("More nodes") }
                                }
                            }
                        }
                        NodeList(loaded, details.nodes)
                    }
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

@Composable
private fun NodeList(offset: Int, nodes: List<List<String>>) {
    key(offset) {
        Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            for (node in nodes) {
                HorizontalDivider(thickness = 0.5.dp)
                Column {
                    node.forEachIndexed { position, field ->
                        Text(field, fontWeight = if (position == 0) FontWeight.Medium else FontWeight.Normal)
                    }
                }
            }
        }
    }
}
