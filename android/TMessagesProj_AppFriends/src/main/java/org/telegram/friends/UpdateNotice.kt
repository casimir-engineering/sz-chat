package org.telegram.friends

import android.content.Intent
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.shenzhen.friends.plugin.FriendsHost
import org.json.JSONObject

internal fun updateBanner(list: JSONObject?) =
    list?.optJSONObject("banner")?.takeIf { it.string("kind") in setOf("update_required", "friend_update_required") && it.string("text").isNotBlank() }

/**
 * Without a newer version, messages no longer come and go: above the chats and above the writing field, for as long as
 * that is so. A chat with a friend says it for that friend ([from]), also when it is the friend who has to update.
 */
@Composable
internal fun UpdateNotice(from: JSONObject? = FriendsHost.list.collectAsState().value) {
    val banner = updateBanner(from) ?: return
    val context = LocalContext.current
    val colors = MaterialTheme.colorScheme
    Row(Modifier.fillMaxWidth().background(colors.surface).padding(start = 16.dp, end = 8.dp, top = 6.dp, bottom = 6.dp),
        verticalAlignment = Alignment.CenterVertically) {
        Text(banner.string("text"), Modifier.weight(1f), color = colors.onSurface, fontSize = 15.sp, lineHeight = 20.sp)
        if (banner.string("kind") == "update_required") TextButton(onClick = {
            val state = Updates.state.value
            if (BuildConfig.UPDATE_ENABLED && !state.ready) Updates.manual(state.release != null)
            context.startActivity(Intent(context, UpdateActivity::class.java))
        }) { Text("Update") }
    }
}
