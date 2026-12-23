package org.telegram.friends

internal class NoticeReplayWindow(private val capacity: Int = 512) {
    private val keys = LinkedHashSet<Pair<String, String>>()

    fun remember(tag: String, key: String): Boolean {
        if (!keys.add(tag to key)) return false
        if (keys.size > capacity) keys.remove(keys.first())
        return true
    }

    fun clear() = keys.clear()
}

internal class NoticeFocus {
    private var owner: Any? = null
    var thread: String? = null
        private set

    fun enter(thread: String): Any = Any().also {
        owner = it
        this.thread = thread
    }

    fun leave(lease: Any): Boolean {
        if (owner !== lease) return false
        owner = null
        thread = null
        return true
    }
}

internal class NoticeRevisions(private val capacity: Int = 512) {
    private val latest = LinkedHashMap<String, String>()

    // A missing entry is normal after a restart. The caller also checks the
    // system's active card before delivering any notification action.
    fun accepts(tag: String, revision: String): Boolean = latest[tag]?.let { it == revision } ?: true

    // A typed reply belongs to the chat, not to one version of its card. Only
    // an answered, read or dismissed card refuses it.
    fun acceptsReply(tag: String): Boolean = latest[tag] != ""

    fun posted(tag: String, revision: String) {
        latest.remove(tag)
        latest[tag] = revision
        if (latest.size > capacity) latest.remove(latest.keys.first())
    }

    fun retired(tag: String) = posted(tag, "")
    fun clear() = latest.clear()
}

internal fun missedInvitation(previous: DirectCall?, next: DirectCall?, answering: Boolean): DirectCall? =
    previous?.takeIf { it.phase == Phase.Incoming && !answering &&
        (next == null || (next.phase == Phase.Incoming && next.key != it.key)) }

internal enum class NoticeCompletion { Keep, DismissCard, ReadGroup, ReadConversation }

internal fun noticeCompletion(reply: Boolean, group: Boolean, current: Boolean, pending: Boolean): NoticeCompletion = when {
    !current -> NoticeCompletion.Keep
    reply -> NoticeCompletion.DismissCard
    pending -> NoticeCompletion.Keep
    group -> NoticeCompletion.ReadGroup
    else -> NoticeCompletion.ReadConversation
}

// Like Telegram's max_id, this caps a read at the last message shown by that
// notification. Older helpers placed the same sequence in their request key.
internal fun groupNoticeHistory(thread: String, key: String, handle: String?): String? {
    if (!thread.startsWith("group:") || !validGroupId(thread.removePrefix("group:"))) return null
    val raw = when {
        handle != null -> if (handle.startsWith('h')) handle.drop(1) else return null
        key.startsWith("$thread:") -> {
            val suffix = key.removePrefix("$thread:")
            if (suffix.substringAfter(':', "").isBlank()) return null
            suffix.substringBefore(':')
        }
        else -> return null
    }
    val seq = raw.toLongOrNull()?.takeIf { it > 0 && it.toString() == raw } ?: return null
    return "h$seq"
}
