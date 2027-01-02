package org.telegram.friends

import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.json.JSONObject

// What a linked chat already tells of a message while a part of it is still on its way.

/** What takes the place of a message's words until its picture is here. */
internal fun coming(item: JSONObject): JSONObject? = item.optJSONObject("coming")?.takeIf { it.string("kind") in setOf("photo", "video", "sticker") }

/** Whether its words aren't those of the person, or not all of them. */
internal fun unfinished(item: JSONObject) = coming(item) != null || item.optJSONObject("partial") != null

/** What asks once more for the part that didn't come. */
internal fun loadAgain(item: JSONObject, actions: List<JSONObject> = item.entries("actions")): JSONObject? =
    actions.firstOrNull { it.string("action") == "load_item" && canRunInline(it) }

/** An empty place as large as what will stand there. It moves quietly while that is on its way. */
@Composable
internal fun EmptyPlace(name: String, moving: Boolean, label: String, again: String, modifier: Modifier, video: Boolean = false, color: Color = LocalContentColor.current) {
    val light = if (moving) rememberInfiniteTransition(label = name).animateFloat(.05f, .11f,
        infiniteRepeatable(tween(900), RepeatMode.Reverse), label = name) else remember { mutableFloatStateOf(.07f) }
    Box(modifier.drawBehind { drawRect(color, alpha = light.value) }.semantics { contentDescription = name }, Alignment.Center) {
        Column(Modifier.padding(8.dp), Arrangement.spacedBy(4.dp), Alignment.CenterHorizontally) {
            if (video) Icon(painterResource(R.drawable.ic_play), null, Modifier.size(28.dp), color.copy(alpha = .6f))
            if (label.isNotBlank()) Text(label, fontSize = 14.sp, color = color.copy(alpha = .8f))
            if (again.isNotBlank()) AgainButton(again, color, Modifier.background(color.copy(alpha = .1f), CircleShape).padding(horizontal = 4.dp))
        }
    }
}

/** The place of a photo or video, as large as that will be. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
internal fun ComingPicture(coming: JSONObject, again: JSONObject?, doubleTap: (() -> Unit)?, load: () -> Unit, menu: () -> Unit) {
    val video = coming.string("kind") == "video"
    val shown = MessagePicture("", coming.optInt("width"), coming.optInt("height")).let { if (it.width > 0 && it.height > 0) it else MessagePicture("", 320, 320) }
    EmptyPlace(if (video) "Video" else "Photo", coming.string("state") == "waiting", coming.string("label"), again?.string("label").orEmpty(),
        Modifier.padding(top = 2.dp, bottom = 3.dp).then(pictureSize(shown)).clip(RoundedCornerShape(10.dp))
            .combinedClickable(onClickLabel = again?.string("label"), onLongClickLabel = "Message options",
                onLongClick = menu, onDoubleClick = doubleTap, onClick = if (again == null) ({}) else load), video)
}

/** Below the beginning of a long text: whether the rest still comes. */
@Composable
internal fun RestOfText(item: JSONObject) {
    val label = item.optJSONObject("partial")?.string("label").orEmpty()
    if (label.isNotBlank()) Text(label, Modifier.padding(top = 3.dp), fontSize = 13.sp, color = LocalContentColor.current.copy(alpha = .7f))
}
