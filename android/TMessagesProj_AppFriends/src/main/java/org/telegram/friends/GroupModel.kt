package org.telegram.friends

import org.json.JSONArray
import org.json.JSONObject

internal const val GROUP_BYTES = 4096
internal const val GROUP_UPDATE_NOTICE = "Works again once everyone has updated SZ Chat."
// From libraries whose groups live on one device of each member.
internal const val GROUP_DEVICE_LIMIT = "People who use their account on more than one device can’t join."
internal const val GROUP_DEVICE_NOTICE = "This group works only if everyone uses one device. " +
    "If you linked another device, remove it in Settings > Devices. Otherwise, ask the other members to."
private val groupIdPattern = Regex("[0-9a-f]{32}")
internal fun validGroupId(id: String) = groupIdPattern.matches(id)
internal fun groupKey(id: String): String {
    require(validGroupId(id))
    return "group/$id"
}

internal fun validGroupTitle(input: String): Boolean {
    val name = input.trim()
    return name.codePointCount(0, name.length) in 1..80 && name.codePoints().noneMatch {
        Character.getType(it) in setOf(Character.CONTROL.toInt(), Character.FORMAT.toInt(),
            Character.LINE_SEPARATOR.toInt(), Character.PARAGRAPH_SEPARATOR.toInt(), Character.SURROGATE.toInt())
    }
}

internal fun groupMembers(list: JSONObject?) = dialogs(list, null).filter {
    callablePeer(it) && it.string("title").isNotBlank()
}

internal fun groupCreation(title: String, ids: List<String>, list: JSONObject?, token: String, direct: Boolean = false): JSONObject {
    require(validGroupTitle(title) && ids.size >= 2 && (!direct || ids.size <= 7) && ids.toSet().size == ids.size)
    val allowed = groupMembers(list).map { it.string("conversation_id") }.toSet()
    require(ids.all { it in allowed } && token.length in 16..64)
    return JSONObject().put("title", title.trim()).put("conversation_ids", JSONArray(ids)).put("client_token", token)
        .apply { if (!direct) put("distribution", "owner") }
}

internal fun groupMessage(id: String, draft: Draft): JSONObject {
    require(validGroupId(id) && !draft.empty && draft.files.isEmpty() && draft.token.length in 16..64)
    require(draft.text.toByteArray().size <= GROUP_BYTES && '\u0000' !in draft.text)
    return JSONObject().put("group_id", id).put("text", draft.text).put("client_token", draft.token)
        .putOpt("mentions", draft.chosen("conversation_id"))
}

internal fun groupUnavailable(data: JSONObject?) = groupNotice(data) != null

/** Why nothing can be sent in the group now, for its members. The library's own words come first. */
internal fun groupNotice(data: JSONObject?) = data?.string("notice")?.takeIf { it.isNotBlank() } ?: when (data?.string("unavailable_reason")) {
    "group_needs_update" -> GROUP_UPDATE_NOTICE
    "group_single_device" -> GROUP_DEVICE_NOTICE
    else -> null
}

/** The person left, was removed, or the group ended. What was written stays. */
internal fun groupOver(data: JSONObject?) = data?.string("unavailable_reason") in setOf("left", "removed", "ended")

/** Members can be mentioned: everybody sees who is in the group, and those mentioned are told. */
internal fun groupMentions(data: JSONObject?) = "groups.mention" in app.shenzhen.friends.plugin.FriendsHost.helperCapabilities() &&
    data?.takeIf { it.has("features") }?.strings("features").orEmpty().contains("mention")

internal fun distributed(data: JSONObject?) = data?.string("distribution") == "owner"

internal fun groupSummary(data: JSONObject): String {
    val total = data.optInt("member_count")
    if (groupOver(data)) return if (total == 1) "1 person" else "$total people"
    if (!distributed(data)) return peopleLabel(total) + if (data.string("state") == "active") "" else " · ${groupState(data)}"
    return if (data.optBoolean("is_creator") && !data.isNull("joined_count") && data.string("state") != "unavailable")
        "${data.optInt("joined_count")} of $total joined"
    else "$total people · ${groupState(data)}"
}

internal fun groupState(data: JSONObject) = when (data.string("state")) {
    "invited" -> "Group invitation"
    "waiting" -> when {
        !distributed(data) -> "Waiting for everyone to join"
        data.optBoolean("is_creator") -> "Waiting for the first friend to join"
        else -> "Joining…"
    }
    "declined" -> "Invitation declined"
    "active" -> "Group chat"
    else -> "Group unavailable"
}

internal fun canSendGroup(data: JSONObject?) =
    data?.string("state") == "active" && !groupUnavailable(data) && data.optBoolean("can_send")

private fun groupTime(seconds: Long) = chatTime(seconds * 1000)

// Namespaced IDs are local UI keys only. Native protocol operations always
// use group_id, never one of these synthetic conversation identifiers.
internal fun inboxWithGroups(inbox: JSONObject?, groups: JSONObject?): JSONObject? {
    if (groups == null || inbox == null) return inbox
    val rows = JSONArray()
    for (group in groups.entries("groups")) {
        val id = group.string("group_id")
        if (!validGroupId(id)) continue
        val state = group.string("state")
        // What came before the person left still waits to be read.
        val unread = if (state == "active" || groupOver(group)) group.optInt("unread_count").coerceAtLeast(0) else 0
        val preview = if (state == "active") ownWords(group.string("preview")) else ""
        rows.put(JSONObject().put("conversation_id", groupKey(id)).put("kind", "group")
            .put("group_id", id).put("group_state", state).put("title", group.string("title"))
            .put("subtitle", groupNotice(group) ?: preview.ifBlank { groupState(group) })
            .put("latest_history_id", group.string("latest_history_id"))
            .put("chat_deleted", group.optBoolean("chat_deleted")).put("can_delete", group.optJSONArray("features") != null && "delete" in group.strings("features"))
            .putOpt("avatar", group.optJSONObject("avatar"))
            .put("unread_count", unread).put("unread", state == "invited" || unread > 0)
            .put("timestamp_ms", group.optLong("updated_at") * 1000).put("time_label", groupTime(group.optLong("updated_at")))
            // Only there when the library can mute groups.
            .putOpt("mentioned", group.opt("mentioned")).apply { muteFacts.forEach { putOpt(it, group.opt(it)) } })
    }
    inbox.entries("rows").forEach { rows.put(it) }
    return JSONObject().put("rows", rows)
}

private val muteFacts = listOf("muted", "muted_until_ms", "muted_itself", "muted_itself_until_ms", "folder_muted", "always_notify")

internal fun groupBubbles(snapshot: JSONObject): List<JSONObject> {
    if (snapshot.string("state") !in setOf("active", "unavailable")) return emptyList()
    val target = snapshot.string("highlight_item_id")
    // Days between the messages, as the library puts them into private chats.
    var day: java.time.LocalDate? = null
    return snapshot.entries("messages").flatMap { row ->
        val outgoing = row.optBoolean("outgoing")
        val id = row.string("message_id")
        val sender = row.string("sender_conversation_id")
        val event = row.string("kind") == "event"
        if (id.isBlank() || sender.isBlank() && !event) return@flatMap emptyList()
        val sentAt = row.optLong("sent_at") * 1000
        val next = chatDay(sentAt)?.takeIf { it != day }?.let {
            day = it
            JSONObject().put("kind", "day").put("item_id", "d_$it").put("label", dayLabel(it))
        }
        val status = if (outgoing) when (row.string("state")) {
            "accepted_by_owner" -> "Sent"
            "delivered" -> "Delivered"
            "failed" -> "Failed"
            "queued" -> "Queued"
            else -> ""
        } else ""
        // The wire ID is unique only for its sender. New helpers provide a
        // local, sender-bound handle for precise search jumps in either mode.
        val historyId = row.string("history_id")
        listOfNotNull(next, JSONObject().put("kind", if (event) "event" else "message").put("item_id", historyId.ifBlank { "$sender/$id" })
            .put("history_id", historyId)
            .put("highlighted", target.isNotBlank() && historyId == target)
            .put("direction", if (outgoing) "out" else "in").put("text", row.string("text"))
            .put("sender", if (outgoing) "" else row.string("sender")).put("sender_id", if (outgoing) "" else sender)
            .put("status", JSONObject().put("label", status).put("state", if (outgoing) row.string("state") else "")
                // The creator passes it on, so it is no longer only here.
                .put("sent", outgoing && row.string("state") == "accepted_by_owner"))
            .put("time_label", clockLabel(sentAt)).put("sent_ms", row.optLong("sent_at") * 1000)
            .put("edited", row.optBoolean("edited")).putOpt("reactions", row.optJSONArray("reactions"))
            .putOpt("translation", row.optJSONObject("translation")).putOpt("places", row.optJSONArray("places"))
            .apply {
                if (event) put("label", row.string("label"))
                // They name the message by its local handle.
                else if (historyId.isNotBlank()) putOpt("actions", row.optJSONArray("actions"))
                putOpt("quote", row.optJSONObject("quote"))
                if (row.string("kind") == "transfer") groupFile(row, this)
            })
    }.distinctBy { it.string("item_id") }.asReversed()
}

// A freshly invited member can arrive before their contact avatar. Avoid a
// blank circle, including when a name starts with a supplementary character.
internal fun initialsAvatar(name: String): JSONObject {
    val words = name.legible().trim().split(Regex("""\s+""")).filter { it.isNotBlank() }
    val initials = when (words.size) {
        0 -> "?"
        1 -> words.first().substring(0, words.first().offsetByCodePoints(0, 1))
        else -> listOf(words.first(), words.last()).joinToString("") { it.substring(0, it.offsetByCodePoints(0, 1)) }
    }
    val colors = listOf("#29689D", "#96613B", "#4F6097", "#1E786A", "#90477C", "#764F9D")
    return JSONObject().put("initials", initials).put("color", colors[Math.floorMod(name.hashCode(), colors.size)])
}


internal fun groupExplanation(data: JSONObject): String {
    if (!distributed(data)) return "Everyone must be friends and accept. Then the creator can go offline."
    val creator = data.string("creator_name").ifBlank { "the creator" }
    val who = if (data.optBoolean("is_creator")) "Messages arrive only while you’re online."
        else "Messages arrive only while $creator is online."
    return "$who New members don’t see earlier messages."
}

internal fun groupPageOffset(page: JSONObject, offset: Int): Int {
    require(offset >= 0 && page.optInt("member_offset", -1) == offset)
    val received = page.getJSONArray("members").length()
    require(received <= 500 && (received > 0 || !page.optBoolean("has_more_members")))
    return Math.addExact(offset, received)
}

internal fun firstGroupMembers(data: JSONObject): List<JSONObject> {
    val rows = data.entries("members")
    return if (distributed(data) && !data.optBoolean("is_creator") && !groupMentions(data))
        rows.filter { it.optBoolean("creator") || it.optBoolean("self") }
    else rows
}

// Only acknowledge the newest history row rendered. A later arrival in the
// helper between layout and dispatch must remain unread.
internal fun groupReadTarget(data: JSONObject?, newest: JSONObject?): String? {
    if (data == null || data.string("state") != "active" && !groupOver(data) || data.optInt("unread_count") <= 0 ||
        data.optBoolean("has_later")) return null
    val id = newest?.string("history_id")?.takeIf { it.isNotBlank() } ?: return null
    if (data.string("latest_history_id") != id) return null
    return id.takeIf { data.entries("messages").lastOrNull { !aboutPeople(it) }?.string("history_id") == it }
}
