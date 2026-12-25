package org.telegram.friends

import app.shenzhen.friends.plugin.FriendsHost
import org.json.JSONObject
import java.io.File

private val sendable = setOf("photo", "file", "voice")

/** What besides text can be sent in a group now. Empty where the library, or somebody in the group, can't do it yet. */
internal fun groupSendable(group: JSONObject?): Set<String> =
    if (group?.optJSONArray("features") == null || "groups.files" !in FriendsHost.helperCapabilities()) emptySet()
    else group.strings("features").toSet().intersect(sendable)

/** Whether these can all be sent there. */
internal fun groupTakes(group: JSONObject, files: List<File>): Boolean = files.isEmpty() || groupSendable(group).let { can ->
    files.all { if (isPicture(it)) "photo" in can else if (isVoiceFile(it.name)) "voice" in can else "file" in can }
}

internal suspend fun sendToGroup(id: String, draft: Draft) {
    if (draft.files.isEmpty()) {
        FriendsHost.call("send_group_message", groupMessage(id, draft))
        return
    }
    require(validGroupId(id) && draft.text.toByteArray().size <= GROUP_BYTES && '\u0000' !in draft.text)
    draft.send("group:$id")
}

/** The parts of a file, photo or voice message in a group, named as in the other chats, so that it looks and works the same. */
internal fun groupFile(row: JSONObject, message: JSONObject): JSONObject = message.apply {
    val state = row.string("transfer_state")
    put("kind", "transfer")
    put("state", if (state == "sent") "delivered" else state)
    put("status_label", row.string("transfer_label"))
    for (name in listOf("transfer_id", "media", "caption", "duration_ms", "file", "thumbnail", "progress", "meta_label", "album",
        "sticker", "width", "height", "my_sticker", "sticker_id"))
        if (!row.isNull(name)) put(name, row.get(name))
    if (optJSONObject("quote") == null) splitCaption(string("caption"))?.let {
        put("quote", JSONObject().put("text", it.quote)).put("caption", it.body)
    }
    // A photo or voice message that waits is fetched with a tap on it.
    if (state == "waiting_for_you" && row.string("media") in setOf("photo", "video", "voice"))
        row.entries("actions").firstOrNull { it.string("action") == "accept_offer" }
            ?.let { put("get", JSONObject().put("label", it.string("label"))) }
}

/** The newest message in the lowest row of a group, also where that row is an album. */
internal fun newestIn(row: JSONObject?, latest: String): JSONObject? =
    row?.let(::messagesIn)?.let { inside -> inside.firstOrNull { it.string("history_id") == latest } ?: inside.lastOrNull() }
