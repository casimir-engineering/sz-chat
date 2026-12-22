package org.telegram.friends

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.*
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.*
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.vector.PathParser
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import app.shenzhen.friends.plugin.FriendsTheme
import org.json.JSONObject

data class RouteMark(val method: String, val carrying: Boolean = false, val shield: Boolean = false)
data class Connection(val marks: List<RouteMark>, val label: String, val description: String, val dim: Boolean)

private val methods = setOf("lan", "p2p_wifi", "internet", "bluetooth", "relay")
private fun JSONObject?.methods(key: String): List<String> {
    val values = this?.optJSONArray(key) ?: return emptyList()
    return (0 until values.length()).map { values.optString(it) }.filter { it in methods }.distinct()
}

// Read the helper's ordered route snapshots exactly as the Friends panel does. The
// phone's own connectivity says nothing about the actual path to another device.
fun connection(route: JSONObject?, found: JSONObject? = null): Connection? {
    val kind = route?.string("kind")
    val live = kind == "local" || kind == "online"
    val moving = route.methods("moving")
    val marks = mutableListOf<RouteMark>()
    val vpn = route?.optJSONObject("vpn")
    var shield = vpn?.optBoolean("ours") == true || vpn?.optBoolean("theirs") == true
    fun add(method: String, carrying: Boolean) {
        if (method !in methods || marks.any { it.method == method }) return
        val hasVpn = shield && (method == "internet" || method == "relay")
        if (hasVpn) shield = false
        marks += RouteMark(method, carrying, hasVpn)
    }
    if (live) {
        val active = route?.entries("live_routes").orEmpty()
        if (active.isNotEmpty()) {
            for (entry in active) add(entry.string("method"), entry.string("state") == "carrying")
        } else {
            for (method in route.methods("carried")) add(method, method in moving)
        }
        if (marks.isEmpty()) {
            val method = route?.string("method")?.takeIf { it in methods } ?: if (kind == "local") "lan" else "internet"
            add(method, method in moving)
        }
    }
    val before = marks.size
    for (near in found.methods("methods")) if (near != "internet" && near != "relay") add(near, false)
    val nearby = if (marks.size > before) found?.string("label").orEmpty() else ""
    val dim = marks.isEmpty()
    if (dim) marks += when (kind) {
        "offline" -> RouteMark("offline")
        "connecting" -> RouteMark("internet")
        else -> return null
    }
    val words = if (live || dim) route?.string("label").orEmpty() else ""
    val active = if (live && moving.isNotEmpty()) route?.string("moving_label").orEmpty() else ""
    val label = listOf(active.ifBlank { words }, nearby).filter { it.isNotBlank() }.joinToString(" · ")
    val description = listOf(words, active, nearby).filter { it.isNotBlank() }.distinct().joinToString(", ")
    return Connection(marks, label, description, dim)
}

@Composable
fun RouteIndicator(connection: Connection) {
    val palette = FriendsTheme.fromMaterial().colors
    val neutral = MaterialTheme.colorScheme.onSurfaceVariant
    Row(Modifier.semantics { contentDescription = connection.description },
        horizontalArrangement = Arrangement.spacedBy(3.dp), verticalAlignment = Alignment.CenterVertically) {
        connection.marks.forEach { mark ->
            val color = when {
                connection.dim -> neutral.copy(alpha = 0.74f)
                !mark.carrying -> neutral
                mark.method == "lan" -> palette.routeLan
                mark.method == "p2p_wifi" -> palette.routeP2pWifi
                mark.method == "internet" -> palette.routeInternet
                mark.method == "bluetooth" -> palette.routeBluetooth
                else -> palette.routeRelay
            }
            Canvas(Modifier.size(16.dp)) {
                scale(size.width / 12f, size.height / 12f, pivot = Offset.Zero) {
                    val stroke = Stroke(if (mark.method in listOf("offline", "lan")) 1.2f else 1.1f,
                        cap = StrokeCap.Round, join = StrokeJoin.Round)
                    val path = paths.getValue(mark.method)
                    if (mark.shield) {
                        clipPath(knockout, ClipOp.Difference) { drawPath(path, color, style = stroke) }
                        drawPath(shield, color)
                    } else drawPath(path, color, style = stroke)
                    if (mark.method == "lan") drawCircle(color, 1.4f, Offset(6f, 6f))
                    if (mark.method == "relay") {
                        drawCircle(color, .75f, Offset(3.6f, 3.5f))
                        drawCircle(color, .75f, Offset(3.6f, 8.5f))
                    }
                }
            }
        }
    }
}

// Shenzhen Friends route glyphs, apps/3d/src/friends/glyphs.tsx, Apache-2.0.
// Same 12-unit paths as the AppKit and GTK clients, including the VPN mask.
private fun parse(data: String) = PathParser().parsePathString(data).toPath()
private val shield by lazy { parse("M9.3 6.2L11.6 7V8.9C11.6 10.3 10.6 11.3 9.3 11.9C8 11.3 7 10.3 7 8.9V7Z") }
private val knockout by lazy { parse("M9.3 5.25L12.5 6.35V8.9C12.5 10.8 11.1 12.1 9.3 12.85C7.5 12.1 6.1 10.8 6.1 8.9V6.35Z") }
private val paths by lazy { mapOf(
    "lan" to parse("M3.596 8.404A3.4 3.4 0 0 1 3.596 3.596M8.404 3.596A3.4 3.4 0 0 1 8.404 8.404" +
        "M1.899 10.101A5.8 5.8 0 0 1 1.899 1.899M10.101 1.899A5.8 5.8 0 0 1 10.101 10.101"),
    "p2p_wifi" to parse("M1.8 4.4H4A0.5 0.5 0 0 1 4.5 4.9V6.5A0.5 0.5 0 0 1 4 7H1.8A0.5 0.5 0 0 1 1.3 6.5V4.9" +
        "A0.5 0.5 0 0 1 1.8 4.4ZM8 4.4H10.2A0.5 0.5 0 0 1 10.7 4.9V6.5A0.5 0.5 0 0 1 10.2 7H8" +
        "A0.5 0.5 0 0 1 7.5 6.5V4.9A0.5 0.5 0 0 1 8 4.4ZM0.8 9.27H5M7 9.27H11.2M3.4 2.4C4.8 0.5 7.2 0.5 8.6 2.4"),
    "bluetooth" to parse("M3.5 3.75L8.4 8.25L6.1 10.5V1.5L8.4 3.75L3.5 8.25"),
    "internet" to parse("M10.6 6A4.6 4.6 0 1 1 1.4 6A4.6 4.6 0 1 1 10.6 6ZM1.4 6H10.6M6 1.4C7.1 1.4 8 3.46 8 6S7.1 10.6 6 10.6S4 8.54 4 6S4.9 1.4 6 1.4Z"),
    "relay" to parse("M2.5 1.5H9.5A1 1 0 0 1 10.5 2.5V4.5A1 1 0 0 1 9.5 5.5H2.5A1 1 0 0 1 1.5 4.5V2.5A1 1 0 0 " +
        "1 2.5 1.5ZM2.5 6.5H9.5A1 1 0 0 1 10.5 7.5V9.5A1 1 0 0 1 9.5 10.5H2.5A1 1 0 0 1 1.5 9.5V7.5A1 1 0 0 1 2.5 6.5Z"),
    "offline" to parse("M9.6 6A3.6 3.6 0 1 1 2.4 6A3.6 3.6 0 1 1 9.6 6ZM1.6 10.4L10.4 1.6"),
) }
