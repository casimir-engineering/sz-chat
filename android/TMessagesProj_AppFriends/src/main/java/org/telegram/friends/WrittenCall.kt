package org.telegram.friends

import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.json.JSONObject

/** A call that a linked app tells of in the words of a message. */
internal class WrittenCall(val video: Boolean, val length: String)

private val written = Regex("""(语音通话|视频通话)\s*Duration:\s*(?:(\d{1,2}):)?(\d{1,2}):(\d{2})""")

/** Null for anything that isn't written exactly like that. */
internal fun writtenCall(item: JSONObject): WrittenCall? {
    if (item.string("kind") != "message") return null
    val (kind, hours, minutes, seconds) = written.matchEntire(item.string("text").trim())?.destructured ?: return null
    val whole = (hours.toIntOrNull() ?: 0) * 3600 + minutes.toInt() * 60 + seconds.toInt()
    val h = whole / 3600
    val min = whole / 60 % 60
    // As the calls between friends say it.
    return WrittenCall(kind == "视频通话", when {
        whole < 60 -> "$whole s"
        h == 0 -> "$min min"
        min == 0 -> "$h h"
        else -> "$h h $min min"
    })
}

/** What stands in its bubble, as in that of a call between friends. */
@Composable
internal fun WrittenCallLine(call: WrittenCall, outgoing: Boolean) = Row(Modifier.padding(vertical = 2.dp), Arrangement.spacedBy(10.dp), Alignment.CenterVertically) {
    val ink = if (outgoing) Tones.checkOut.now else Tones.quoteIn.now
    Icon(painterResource(if (outgoing) R.drawable.chat_calls_outgoing else R.drawable.chat_calls_incoming), null, Modifier.size(18.dp), ink)
    Text("${if (call.video) "Video call" else "Voice call"}, ${call.length}".asLabel(), Modifier.weight(1f, fill = false), fontSize = LocalAppearance.current.textSize.sp)
    Icon(painterResource(if (call.video) R.drawable.msg_videocall else R.drawable.msg_calls), null, Modifier.size(22.dp), ink)
}
