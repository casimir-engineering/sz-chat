package org.telegram.friends

import android.annotation.SuppressLint
import android.app.*
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.net.Uri
import android.os.Build
import androidx.core.app.NotificationCompat
import androidx.core.app.Person
import androidx.core.app.RemoteInput
import androidx.core.graphics.drawable.IconCompat
import app.shenzhen.friends.notify.NotificationPresenter
import app.shenzhen.friends.notify.Notifications
import app.shenzhen.friends.notify.Request
import app.shenzhen.friends.plugin.FriendsHost
import java.security.MessageDigest
import java.time.Instant
import java.util.UUID
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import org.json.JSONObject

// Telegram NotificationsController.showExtraNotifications: one MessagingStyle
// conversation, current sender, chronological messages and reply/read intents.
// Only the local Friends account resolves the opaque PendingIntent route.
internal fun noticeTag(account: String, thread: String): String {
    val bytes = MessageDigest.getInstance("SHA-256").digest("$account\u0000$thread".toByteArray())
    return android.util.Base64.encodeToString(bytes, android.util.Base64.NO_WRAP or
        android.util.Base64.URL_SAFE or android.util.Base64.NO_PADDING)
}

private const val OPEN = "org.telegram.friends.OPEN_NOTICE"
private const val REPLY = "org.telegram.friends.REPLY"
private const val READ = "org.telegram.friends.READ"
private const val DISMISS = "org.telegram.friends.DISMISS"
private const val CHILD = 5801
private const val SUMMARY = 5802
private const val GROUP = "szchat.dialogs"
private const val CHANNEL = "szchat.messages"
private const val REVISION = "szchat.revision"
internal const val NOTICE_HISTORY = "szchat.history"
private const val INPUT = "text"
private const val HIDDEN = "szchat.hidden"
/** Notification.FLAG_LIFETIME_EXTENDED_BY_DIRECT_REPLY, which the SDK does not name. */
private const val ANSWERED = 0x00010000
private val tasks = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
private fun Context.notifier() = getSystemService(NotificationManager::class.java)
private fun account() = FriendsHost.list.value?.optJSONObject("footer")?.string("friends_id").orEmpty()

internal object MessageNotifications : NotificationPresenter {
    override val ownsBackgroundListener = true
    val target = MutableStateFlow<String?>(null)
    /** The friend whose call question [target]'s chat opens with. */
    val calling = MutableStateFlow<String?>(null)
    private val focus = NoticeFocus()
    private val focusUpdates = Mutex()
    var launcherVisible = false
    private val pending = mutableMapOf<String, MutableList<Request>>()
    private val recent = NoticeReplayWindow()
    private val revisions = NoticeRevisions()
    private val processing = mutableSetOf<String>()
    private var groupUpdate: Job? = null

    fun install(context: Context) {
        Notifications.presenter = this
        val manager = context.notifier()
        val legacy = manager.getNotificationChannel("friends.messages.silent")
        if (manager.getNotificationChannel(CHANNEL) == null) {
            manager.createNotificationChannel(NotificationChannel(CHANNEL, "Messages",
                legacy?.importance ?: NotificationManager.IMPORTANCE_HIGH).apply {
                enableVibration(true)
                lockscreenVisibility = Notification.VISIBILITY_PRIVATE
            })
        }
        // Retire the generic per-event cards from earlier isolated builds.
        if (legacy != null) {
            for (id in listOf("messages", "files", "requests")) manager.deleteNotificationChannel("friends.$id.silent")
        }
        tasks.launch {
            var previous = ""
            FriendsHost.list.collect { list ->
                val current = list?.optJSONObject("footer")?.string("friends_id").orEmpty()
                if (current.isNotBlank()) {
                    if (previous.isNotBlank() && previous != current) {
                        groupUpdate?.cancel()
                        pending.clear()
                        recent.clear()
                        revisions.clear()
                        manager.activeNotifications.filter { it.id == CHILD }.forEach { manager.cancel(it.tag, it.id) }
                        IncomingNotifications.cancelMissed(context)
                        manager.cancel(SUMMARY)
                    }
                    previous = current
                }
            }
        }
    }

    fun open(intent: Intent?) {
        if (intent?.action != OPEN) return
        val tag = intent.data?.lastPathSegment ?: return
        if (tag == "inbox" || tag.matches(Regex("[A-Za-z0-9_-]{43}"))) {
            calling.value = tag.takeIf { intent.data?.host == "call" }
            target.value = tag
        }
    }

    suspend fun focus(context: Context, thread: String) {
        val lease = focus.enter(thread)
        withdraw(context, thread)
        try {
            publishFocus(thread)
            awaitCancellation()
        } finally {
            if (focus.leave(lease)) withContext(NonCancellable) { publishFocus(null) }
        }
    }

    private suspend fun publishFocus(thread: String?) = focusUpdates.withLock<Unit> {
        if (focus.thread == thread && "notifications" in FriendsHost.helperCapabilities()) {
            runCatching { FriendsHost.call("set_focus", JSONObject().put("conversation_id", thread ?: JSONObject.NULL)) }
        }
    }

    // The core can be ready one frame before the initial list.
    private suspend fun knownAccount(): String {
        if (account().isBlank()) withTimeoutOrNull(5_000) {
            FriendsHost.list.first { !it?.optJSONObject("footer")?.string("friends_id").isNullOrBlank() }
        }
        return account()
    }

    override fun post(context: Context, request: Request): Boolean {
        // NeedsYouNotices shows these.
        if (request.kind == "needs_you") return true
        tasks.launch {
            // These come with a push. A channel doesn't.
            if (request.kind in setOf("message", "group", "request") && !request.thread.startsWith("channel:"))
                Quiet.found(context, request.time, this)
            val account = knownAccount()
            if (account.isBlank()) return@launch
            val tag = noticeTag(account, request.thread)
            if (!recent.remember(tag, request.key)) return@launch
            if (focus.thread == request.thread || (launcherVisible && request.kind in setOf("link", "request"))) return@launch
            val batch = pending.getOrPut(tag) { mutableListOf() }
            batch.add(request)
            if (batch.size > 1) return@launch
            // One sound for the complete burst already collected by Friends.
            delay(120)
            if (pending[tag] !== batch) return@launch
            pending.remove(tag)
            if (account != account() || focus.thread == request.thread || !Notifications.allowed(context)) return@launch
            runCatching { display(context, tag, batch) }.onFailure {
                if (BuildConfig.DEBUG) android.util.Log.w("SZChat.Notices", "Unable to show notification")
            }
        }
        return true
    }

    override fun withdraw(context: Context, thread: String) {
        tasks.launch {
            val account = knownAccount()
            if (account.isNotBlank()) remove(context, noticeTag(account, thread))
        }
    }

    /** Some of a chat's messages were taken back. What still stands is drawn again, without a sound. */
    override fun withdrawSome(context: Context, thread: String, keys: List<String>, left: List<Request>) {
        tasks.launch {
            val tag = noticeTag(account(), thread)
            val waiting = pending[tag]
            waiting?.removeAll { it.key in keys }
            if (waiting?.isEmpty() == true) pending.remove(tag)
            val coming = waiting.orEmpty().map { it.key }
            val shown = left.filter { it.key !in coming }
            // One that the person dismissed stays away.
            if (context.notifier().activeNotifications.none { it.id == CHILD && it.tag == tag }) return@launch
            if (shown.isEmpty()) {
                revisions.retired(tag)
                cancelCard(context, tag)
                updateGroup(context)
            } else if (Notifications.allowed(context)) runCatching { display(context, tag, shown, again = true) }.onFailure {
                if (BuildConfig.DEBUG) android.util.Log.w("SZChat.Notices", "Unable to redraw notification")
            }
        }
    }

    // Since Android 15 a card that was answered stays, whatever its app cancels, until the app has posted it once more.
    @SuppressLint("MissingPermission")
    private fun cancelCard(context: Context, tag: String, answer: String? = null): Job? {
        val manager = context.notifier()
        fun card() = manager.activeNotifications.firstOrNull { it.id == CHILD && it.tag == tag }?.notification
        val old = card()
        if (Build.VERSION.SDK_INT < 35 || old == null || old.flags and ANSWERED == 0 || !Notifications.allowed(context)) {
            manager.cancel(tag, CHILD)
            return null
        }
        val again = Notification.Builder.recoverBuilder(context, old).setOnlyAlertOnce(true)
            // While the person still looks at it, their answer stays under the message.
            .apply { if (answer != null) setRemoteInputHistory(arrayOf(answer)) }.build()
        // A message that came meanwhile has a card of its own.
        fun shown() = card()?.extras?.getString(REVISION) == old.extras.getString(REVISION)
        return tasks.launch {
            repeat(4) {
                if (!shown()) return@launch
                manager.notify(tag, CHILD, again)
                // Posting takes a moment, and Android names a card that only waits for it like one that is there.
                delay(250)
                if (!shown()) return@launch
                manager.cancel(tag, CHILD)
                delay(150)
            }
        }
    }

    private fun remove(context: Context, tag: String) {
        pending.remove(tag)
        revisions.retired(tag)
        cancelCard(context, tag)
        IncomingNotifications.cancelMissed(context, tag)
        updateGroup(context)
    }

    fun callTag(call: DirectCall) = noticeTag(account(), if (call.key.conference) "group:" + call.key.peer else call.key.peer)

    fun openChat(context: Context, tag: String, call: Boolean = false): PendingIntent {
        val intent = Intent(context, MainActivity::class.java).setAction(OPEN)
            .setData(Uri.parse("szchat-notice://${if (call) "call" else "open"}/$tag"))
            .addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP)
        return PendingIntent.getActivity(context, 0, intent, PendingIntent.FLAG_IMMUTABLE)
    }

    private fun action(context: Context, name: String, tag: String, revision: String): PendingIntent {
        // Android keeps an open reply field, and the text in it, only while the
        // reply intent stays the same. Its revision is an extra for that reason.
        val reply = name == REPLY
        val intent = Intent(context, MessageActionReceiver::class.java).setAction(name)
            .setData(Uri.parse("szchat-notice://respond/$tag/${if (reply) "reply" else revision}"))
        if (reply) intent.putExtra(REVISION, revision)
        val flags = if (!reply) PendingIntent.FLAG_IMMUTABLE
            else PendingIntent.FLAG_UPDATE_CURRENT or (if (Build.VERSION.SDK_INT >= 31) PendingIntent.FLAG_MUTABLE else 0)
        return PendingIntent.getBroadcast(context, 0, intent, flags)
    }

    private fun avatar(context: Context, name: String, picture: String): Bitmap {
        val size = (48 * context.resources.displayMetrics.density).toInt().coerceIn(48, 192)
        if (picture.isNotEmpty()) roundPicture(picture, size)?.let { return it }
        val avatar = initialsAvatar(name)
        return Bitmap.createBitmap(size, size, Bitmap.Config.ARGB_8888).also { image ->
            val paint = Paint(Paint.ANTI_ALIAS_FLAG)
            val canvas = Canvas(image)
            val half = size / 2f
            paint.color = Color.parseColor(avatar.string("color"))
            canvas.drawCircle(half, half, half, paint)
            paint.textSize = size * 0.39f
            paint.textAlign = Paint.Align.CENTER
            paint.color = Color.WHITE
            canvas.drawText(avatar.string("initials"), half, half - (paint.ascent() + paint.descent()) / 2, paint)
        }
    }

    private fun base(context: Context) = NotificationCompat.Builder(context, CHANNEL)
        .setSmallIcon(R.drawable.chat_notification).setColor(0xff11acfa.toInt())
        .setCategory(NotificationCompat.CATEGORY_MESSAGE)
        .setLocalOnly(true).setAutoCancel(true).setAllowSystemGeneratedContextualActions(false)
        .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
        .setPublicVersion(NotificationCompat.Builder(context, CHANNEL)
            .setSmallIcon(R.drawable.chat_notification).setContentTitle("SZ Chat")
            .setContentText("New message").setLocalOnly(true).build())

    /** While the app is locked a card says only that something came. */
    private fun hidden(context: Context, tag: String, revision: String, count: Int, words: Boolean, grouped: Boolean, silent: Boolean) = base(context)
        .setContentTitle("SZ Chat").setContentText(if (!words) "Open SZ Chat to see what’s new" else if (count > 1) "$count new messages" else "New message")
        .setContentIntent(openChat(context, tag)).setDeleteIntent(action(context, DISMISS, tag, revision)).setNumber(count).setSilent(silent)
        .apply {
            if (grouped) setGroup(GROUP).setGroupAlertBehavior(NotificationCompat.GROUP_ALERT_CHILDREN)
            extras.putString(REVISION, revision)
            extras.putBoolean(HIDDEN, true)
        }.build()

    /** The app has just locked: the cards that are there lose their names and words. */
    @SuppressLint("MissingPermission")
    fun hideAll(context: Context) {
        val manager = context.notifier()
        if (!Notifications.allowed(context)) return
        for (shown in manager.activeNotifications) {
            val old = shown.notification
            if (shown.id == IncomingNotifications.MISSED_ID) manager.notify(shown.tag, shown.id,
                Notification.Builder.recoverBuilder(context, old).setContentText(null).setOnlyAlertOnce(true).build())
            if (shown.id != CHILD || old.extras.getBoolean(HIDDEN)) continue
            manager.notify(shown.tag, CHILD, hidden(context, shown.tag, old.extras.getString(REVISION).orEmpty(), old.number,
                old.category == Notification.CATEGORY_MESSAGE && old.actions != null, old.group == GROUP, silent = true))
        }
    }

    @SuppressLint("MissingPermission")
    private fun display(context: Context, tag: String, batch: List<Request>, again: Boolean = false) {
        val manager = context.notifier()
        val children = manager.activeNotifications.filter { it.id == CHILD }
        val card = children.firstOrNull { it.tag == tag }?.notification
        val old = card.takeUnless { again }
        val latest = batch.last()
        val revision = UUID.randomUUID().toString()
        // A group of a linked app, or a channel, is an ordinary conversation to the library.
        val linked = if (!isLinkedRef(latest.thread)) null else FriendsHost.list.value?.entries("rows")
            ?.firstOrNull { it.string("conversation_id") == latest.thread && it.optBoolean("group") }
        val linkedGroup = linked != null
        val group = latest.kind == "group" || linkedGroup
        val messages = latest.kind in setOf("message", "file", "group")
        val own = if (latest.kind == "group") GroupPictures.of(latest.thread.removePrefix("group:")) else linked?.optJSONObject("avatar")
        val icon = avatar(context, latest.title, own?.takeIf { it.string("kind") == "image" }?.string("path").orEmpty())
        val count = (old?.number ?: 0) + batch.size
        val builder = base(context).setContentTitle(latest.title).setContentText(previewWords(latest.body))
            .setLargeIcon(icon).setWhen(card?.`when`?.takeIf { again } ?: System.currentTimeMillis()).setShowWhen(true)
            .setContentIntent(openChat(context, tag)).setDeleteIntent(action(context, DISMISS, tag, revision))
            .setNumber(count).setSilent(again || latest.silent)
        if (children.any { it.tag != tag }) {
            builder.setGroup(GROUP).setGroupAlertBehavior(NotificationCompat.GROUP_ALERT_CHILDREN)
        }
        builder.extras.putString(REVISION, revision)
        if (group) {
            val through = batch.asSequence().filter { it.kind == "group" }
                .mapNotNull { groupNoticeHistory(it.thread, it.key, it.historyId) }
                .maxByOrNull { it.drop(1).toLong() }
            if (through != null) builder.extras.putString(NOTICE_HISTORY, through)
        }
        if (messages) {
            val style = NotificationCompat.MessagingStyle(Person.Builder().setName("You").build())
                .setGroupConversation(group)
            if (group) style.setConversationTitle(latest.title)
            old?.let { NotificationCompat.MessagingStyle.extractMessagingStyleFromNotification(it) }
                ?.messages?.takeLast((10 - batch.size).coerceAtLeast(0))?.forEach { style.addMessage(it) }
            for (item in batch.takeLast(10)) {
                val sender = if (group) item.body.substringBefore(": ", latest.title) else item.title
                val text = if (group) item.body.substringAfter(": ") else item.body
                val person = Person.Builder().setName(sender.ifBlank { latest.title }).apply {
                    if (!group) setIcon(IconCompat.createWithBitmap(icon))
                }.build()
                val timestamp = runCatching { Instant.parse(item.time).toEpochMilli() }.getOrDefault(System.currentTimeMillis())
                style.addMessage(previewWords(if (group) ownWords(text) else splitReply(text)?.body ?: text), timestamp, person)
            }
            builder.setStyle(style)
            if (latest.reply != null || latest.kind == "group") {
                val input = RemoteInput.Builder(INPUT).setLabel("Reply").build()
                builder.addAction(NotificationCompat.Action.Builder(R.drawable.msg_reply_small, "Reply",
                    action(context, REPLY, tag, revision)).addRemoteInput(input)
                    .setSemanticAction(NotificationCompat.Action.SEMANTIC_ACTION_REPLY)
                    .setAllowGeneratedReplies(false).setAuthenticationRequired(true).setShowsUserInterface(false).build())
            }
            builder.addAction(NotificationCompat.Action.Builder(R.drawable.msg_markread, "Mark as read",
                action(context, READ, tag, revision)).setSemanticAction(NotificationCompat.Action.SEMANTIC_ACTION_MARK_AS_READ)
                .setAuthenticationRequired(true).setShowsUserInterface(false).build())
        }
        manager.notify(tag, CHILD, if (AppLock.check()) hidden(context, tag, revision, count, messages, children.any { it.tag != tag }, again || latest.silent) else builder.build())
        revisions.posted(tag, revision)
        updateGroup(context)
    }

    @SuppressLint("MissingPermission")
    private fun updateGroup(context: Context) {
        groupUpdate?.cancel()
        groupUpdate = tasks.launch {
            // NotificationManager applies posts and removals asynchronously.
            delay(100)
            val manager = context.notifier()
            val active = manager.activeNotifications
            val children = active.filter { it.id == CHILD }
            if (children.size < 2) {
                val survivor = children.singleOrNull()
                if (survivor?.notification?.group == GROUP) {
                    if (!Notifications.allowed(context)) return@launch
                    manager.notify(survivor.tag, CHILD, Notification.Builder.recoverBuilder(context, survivor.notification)
                        .setGroup(null).setOnlyAlertOnce(true).build())
                    // Android can remove every remaining child when its summary is canceled.
                    // Wait until the survivor is no longer a child. A new post cancels this job.
                    val safe = withTimeoutOrNull(1_500) {
                        var current = manager.activeNotifications.filter { it.id == CHILD }
                        while (current.singleOrNull()?.notification?.group == GROUP) {
                            delay(25)
                            current = manager.activeNotifications.filter { it.id == CHILD }
                        }
                        current.size <= 1
                    }
                    if (safe != true) return@launch
                }
                if (active.any { it.id == SUMMARY }) manager.cancel(SUMMARY)
                return@launch
            }
            if (!Notifications.allowed(context)) return@launch
            for (child in children) {
                if (child.notification.group != GROUP) manager.notify(child.tag, CHILD,
                    Notification.Builder.recoverBuilder(context, child.notification)
                        .setGroup(GROUP).setGroupAlertBehavior(Notification.GROUP_ALERT_CHILDREN)
                        .setOnlyAlertOnce(true).build())
            }
            val text = "${children.sumOf { it.notification.number }} messages from ${children.size} chats"
            if (active.firstOrNull { it.id == SUMMARY }?.notification?.extras
                    ?.getCharSequence(Notification.EXTRA_TEXT)?.toString() == text) return@launch
            manager.notify(SUMMARY, base(context).setContentTitle("SZ Chat").setContentText(text)
                .setContentIntent(openChat(context, "inbox")).setGroup(GROUP).setGroupSummary(true)
                .setGroupAlertBehavior(NotificationCompat.GROUP_ALERT_CHILDREN).setSilent(true)
                .setOnlyAlertOnce(true).build())
        }
    }

    private suspend fun conversation(tag: String, owner: String): String? {
        FriendsHost.list.value?.entries("rows")?.map { it.string("conversation_id") }
            ?.firstOrNull { it.isNotBlank() && noticeTag(owner, it) == tag }?.let { return it }
        val route = FriendsHost.request(FriendsHost.HOST, "subscribe", JSONObject().put("view", "groups"))
        val sub = route.reply.optJSONObject("result")?.string("subscription") ?: return null
        try {
            return route.snapshot?.optJSONObject("data")?.entries("groups")?.map { "group:" + it.string("group_id") }
                ?.firstOrNull { noticeTag(owner, it) == tag }
        } finally {
            withContext(NonCancellable) { FriendsHost.call("unsubscribe", JSONObject().put("subscription", sub)) }
        }
    }

    private suspend fun markRead(conversation: String) {
        val sub = FriendsHost.call("open_conversation", JSONObject().put("conversation_id", conversation)).string("subscription")
        if (sub.isNotBlank()) FriendsHost.call("unsubscribe", JSONObject().put("subscription", sub))
    }

    suspend fun handle(context: Context, intent: Intent) {
        val parts = intent.data?.pathSegments ?: return
        if (parts.size != 2) return
        val tag = parts[0]
        val reply = intent.action == REPLY
        val revision = if (reply) intent.getStringExtra(REVISION) ?: parts[1] else parts[1]
        if (revision.isEmpty() || !(if (reply) revisions.acceptsReply(tag) else revisions.accepts(tag, revision))) return
        if (intent.action == DISMISS) {
            revisions.retired(tag)
            updateGroup(context)
            return
        }
        if (intent.action !in setOf(REPLY, READ) || !processing.add(revision)) return
        val manager = context.notifier()
        fun card() = manager.activeNotifications.firstOrNull { it.id == CHILD && it.tag == tag }?.notification
        fun current() = if (revisions.accepts(tag, revision)) {
            card()?.takeIf { it.extras.getString(REVISION) == revision }
        } else null
        // A newer message may replace the card while the reply is typed or on its way.
        fun valid() = if (reply) revisions.acceptsReply(tag) && card() != null else current() != null
        try {
            if (!valid()) return
            if (reply && Quiet.rests(context)) BackgroundCalls.work(context)
            FriendsHost.startForCallService()
            FriendsHost.ready.first { it }
            FriendsHost.list.first { !it?.optJSONObject("footer")?.string("friends_id").isNullOrBlank() }
            val owner = account()
            val id = conversation(tag, owner) ?: error("Chat unavailable")
            if (owner != account() || !valid()) return
            val group = id.startsWith("group:")
            // Read the immutable displayed revision, never a newer group-list
            // snapshot or user-supplied extras from a mutable reply intent.
            val through = current()?.extras?.getString(NOTICE_HISTORY)?.let { groupNoticeHistory(id, "", it) }
            var answer: String? = null
            if (reply) {
                val text = RemoteInput.getResultsFromIntent(intent)?.getCharSequence(INPUT)?.toString()
                require(!text.isNullOrBlank())
                answer = text
                val draft = Draft(text, token = revision)
                if (group) FriendsHost.call("send_group_message", groupMessage(id.removePrefix("group:"), draft))
                else draft.send(id)
            }
            if (group && through != null && owner == account() && current() != null &&
                "mesh.relay" in FriendsHost.helperCapabilities()) {
                try { markGroupRead(id.removePrefix("group:"), through) }
                catch (cancel: CancellationException) { throw cancel }
                catch (failure: Exception) {
                    // Never invite a second send when only the read receipt failed.
                    if (!reply) throw failure
                }
            }
            when (noticeCompletion(reply, group, owner == account() && current() != null, tag in pending)) {
                NoticeCompletion.Keep -> Unit
                NoticeCompletion.DismissCard -> {
                    // Preserve a later batch or a separate missed-call alert.
                    revisions.retired(tag)
                    cancelCard(context, tag, answer)?.join()
                    updateGroup(context)
                    // Whoever answers has read what the card showed; groups were read up to it above.
                    // A message that came meanwhile stays unread. The answer is out, so a failure isn't shown.
                    val newer = tag in pending || card()?.let { it.extras.getString(REVISION) != revision } == true
                    if (!group && !newer && owner == account()) runCatching { markRead(id) }
                }
                NoticeCompletion.ReadGroup -> {
                    if (owner == account() && current() != null && tag !in pending) remove(context, tag)
                }
                NoticeCompletion.ReadConversation -> {
                    markRead(id)
                    if (owner == account() && current() != null && tag !in pending) remove(context, tag)
                }
            }
        } catch (_: Exception) {
            val shown = if (!reply) current() else card()?.takeIf {
                revisions.accepts(tag, it.extras.getString(REVISION).orEmpty())
            }
            shown?.let {
                if (Notifications.allowed(context)) manager.notify(tag, CHILD,
                    Notification.Builder.recoverBuilder(context, it).setOnlyAlertOnce(true)
                        .setSubText(if (reply) "Couldn’t send. Open chat." else "Couldn’t mark as read. Try again.").build())
            }
        } finally { processing.remove(revision) }
    }
}

class MessageActionReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val finished = goAsync()
        tasks.launch {
            try { withTimeoutOrNull(8_000) { MessageNotifications.handle(context.applicationContext, intent) } }
            finally { finished.finish() }
        }
    }
}
