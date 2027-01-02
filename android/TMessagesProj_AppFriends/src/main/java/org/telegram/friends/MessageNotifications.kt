package org.telegram.friends

import android.annotation.SuppressLint
import android.app.*
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.SystemClock
import androidx.core.app.NotificationCompat
import androidx.core.app.Person
import androidx.core.app.RemoteInput
import androidx.core.content.LocusIdCompat
import androidx.core.content.pm.ShortcutInfoCompat
import androidx.core.content.pm.ShortcutManagerCompat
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
/** What a card leads to that is about the contacts in a linked app and not about a chat. */
internal fun contactsOf(app: String) = "contacts:$app"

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
internal const val MESSAGES = "szchat.messages"
private const val CHANNEL = MESSAGES
private const val REVISION = "szchat.revision"
internal const val NOTICE_HISTORY = "szchat.history"
private const val INPUT = "text"
private const val HIDDEN = "szchat.hidden"
/** On a [HIDDEN] card: it stands for messages. */
private const val WORDS = "szchat.words"
/** For a card that stands alone. Its messages came before, so it makes no sound. */
private const val ALONE = "szchat.alone"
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
    /** What each card shows, to draw it again when a picture arrives after the message. */
    private class Shown(val requests: List<Request>, val faces: NoticeFaces)
    private val shown = mutableMapOf<String, Shown>()
    private val awaited = mutableMapOf<String, Job>()
    private var app: Context? = null
    /** When each card last came with a banner of its own. */
    private val rang = mutableMapOf<String, Long>()
    /** Cards from before the app was started anew. The library no longer knows them, so it can't take them back. */
    private val earlier = mutableSetOf<String>()

    /**
     * Whether its banner may still be on the screen. After that, posting a card anew must be silent: Android would show
     * one whose banner nobody saw, as the phone was asleep, as if it had just come.
     */
    private fun rings(tag: String) = rang[tag]?.let { SystemClock.elapsedRealtime() - it < 8_000 } == true

    /** Takes back the [earlier] cards of chats that were read meanwhile, here or on another device. */
    private fun readMeanwhile(account: String, rows: List<Pair<String, Int>>) {
        val context = app ?: return
        if (earlier.isEmpty() || account.isBlank()) return
        for ((thread, unread) in rows) if (unread == 0) {
            val tag = noticeTag(account, thread)
            if (earlier.remove(tag) && tag !in pending) removeMessages(context, tag)
        }
    }

    fun groupsChanged(groups: List<JSONObject>) {
        tasks.launch { readMeanwhile(account(), groups.map { "group:" + it.string("group_id") to it.optInt("unread_count") }) }
    }

    fun install(context: Context) {
        Notifications.presenter = this
        app = context.applicationContext
        val manager = context.notifier()
        manager.activeNotifications.filter { it.id == CHILD && it.notification.extras.run { containsKey(Notification.EXTRA_MESSAGES) || getBoolean(WORDS) } }
            .mapNotNullTo(earlier) { it.tag }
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
                        shown.clear()
                        earlier.clear()
                        manager.activeNotifications.filter { it.id == CHILD }.forEach { manager.cancel(it.tag, it.id) }
                        IncomingNotifications.cancelMissed(context)
                        manager.cancel(SUMMARY)
                        withContext(Dispatchers.IO) { NoticePhotos.keepOnly(context, emptySet()) }
                    }
                    previous = current
                    readMeanwhile(current, list?.entries("rows").orEmpty().filter { it.string("conversation_id").isNotBlank() }
                        .map { it.string("conversation_id") to if (it.optBoolean("unread")) maxOf(1, it.optInt("unread_count")) else it.optInt("unread_count") })
                }
                picturesChanged()
            }
        }
    }

    /** Called with every new list, so it only compares unless a card's picture is another one now. */
    fun picturesChanged() {
        tasks.launch {
            val context = app ?: return@launch
            for ((tag, card) in shown.toMap()) if (NoticePictures.mark(card.requests.last().thread) != card.faces.mark) redraw(context, tag, card)
        }
    }

    private suspend fun redraw(context: Context, tag: String, card: Shown) {
        val faces = card.faces + faces(context, tag, card.requests, 5_000, card.faces)
        // Meanwhile a message may have come, or the person dismissed or answered the card.
        val there = context.notifier().activeNotifications.firstOrNull { it.id == CHILD && it.tag == tag }?.notification
        if (shown[tag] !== card || tag in pending) return
        if (there == null) shown.remove(tag)
        else if (there.flags and ANSWERED == 0 && there.extras.containsKey(Notification.EXTRA_MESSAGES) && Notifications.allowed(context))
            runCatching { display(context, tag, card.requests, faces, again = true, count = there.number, follow = false) }
    }

    private fun writers(batch: List<Request>) = batch.takeLast(10).mapNotNull { noticeWriter(it, isGroup(it)) }.toSet()

    private suspend fun faces(context: Context, tag: String, batch: List<Request>, wait: Long, known: NoticeFaces? = null): NoticeFaces {
        val locked = AppLock.check()
        val new = batch.takeLast(10).filter { known?.photo(it) == null }
        return NoticePictures.of(context, batch.last(), writers(batch), wait) { if (locked) emptyMap() else NoticePhotos.of(context, tag, new) }
    }

    // A group of a linked app, or a channel, is an ordinary conversation to the library.
    private fun linkedGroup(thread: String) = isLinkedRef(thread) && FriendsHost.list.value?.entries("rows")
        ?.any { it.string("conversation_id") == thread && it.optBoolean("group") } == true

    /** The linked app in which somebody accepted a request while there is no chat with them yet. */
    private fun acceptedIn(item: Request) = item.thread.takeIf { item.key.startsWith("request_accepted:") && isAppRequest(it) }
        ?.removePrefix("request:")?.substringBefore(':')

    private fun missedCall(item: Request) = item.key.startsWith("missed_call:")

    private fun isGroup(item: Request) = item.kind == "group" || linkedGroup(item.thread)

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
        if (request.kind == OlderMessagesHere.KIND && OlderMessagesHere.told(request)) return true
        tasks.launch {
            // These come with a push. A channel doesn't.
            if (request.kind in setOf("message", "group", "request") && !request.thread.startsWith("channel:"))
                Quiet.found(context, request.time, this)
            val account = knownAccount()
            if (account.isBlank()) return@launch
            val tag = noticeTag(account, acceptedIn(request)?.let(::contactsOf) ?: request.thread)
            if (!recent.remember(tag, request.key)) return@launch
            if (focus.thread == request.thread || (launcherVisible && request.kind in setOf("link", "request"))) return@launch
            if (missedCall(request)) {
                // It never rang here. If it did, this phone has told of it already.
                CallHistory.open(context, account)
                val line = request.key.substringAfter(':')
                if (CallHistory.knows(line)) return@launch
                if (Notifications.allowed(context)) IncomingNotifications.missed(context, tag, request.body, request.title)
                CallHistory.away(request.thread, request.title, line, request.body.substringBefore(' ').toIntOrNull() ?: 1)
                return@launch
            }
            val batch = pending.getOrPut(tag) { mutableListOf() }
            batch.add(request)
            if (batch.size > 1) return@launch
            // One sound for the complete burst already collected by Friends.
            delay(120)
            // All of them may be taken back or read by now, and again after the pictures.
            if (pending[tag] !== batch) return@launch
            // A picture never holds up a message for long.
            val faces = faces(context, tag, batch, 700)
            if (pending[tag] !== batch) return@launch
            pending.remove(tag)
            if (account != account() || focus.thread == request.thread || !Notifications.allowed(context)) return@launch
            runCatching { display(context, tag, batch, faces) }.onFailure {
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
            val standing = left.filter { it.key !in coming && !missedCall(it) }
            // One that the person dismissed stays away.
            if (context.notifier().activeNotifications.none { it.id == CHILD && it.tag == tag }) return@launch
            if (standing.isEmpty()) {
                revisions.retired(tag)
                cancelCard(context, tag)
                updateGroup(context)
            // With the pictures it has: waiting for others here could draw over a message that comes meanwhile.
            } else if (Notifications.allowed(context)) runCatching {
                display(context, tag, standing, NoticeFaces(NoticePictures.size(context)), again = true)
            }.onFailure {
                if (BuildConfig.DEBUG) android.util.Log.w("SZChat.Notices", "Unable to redraw notification")
            }
        }
    }

    // Since Android 15 a card that was answered stays, whatever its app cancels, until the app has posted it once more.
    @SuppressLint("MissingPermission")
    private fun cancelCard(context: Context, tag: String, answer: String? = null): Job? {
        shown.remove(tag)
        earlier.remove(tag)
        rang.remove(tag)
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
        removeMessages(context, tag)
        IncomingNotifications.cancelMissed(context, tag)
    }

    private fun removeMessages(context: Context, tag: String) {
        revisions.retired(tag)
        cancelCard(context, tag)
        updateGroup(context)
    }

    fun callTag(call: DirectCall) = noticeTag(account(), if (call.key.conference) "group:" + call.key.peer else call.key.peer)

    private fun openIntent(context: Context, tag: String, call: Boolean = false) = Intent(context, MainActivity::class.java).setAction(OPEN)
        .setData(Uri.parse("szchat-notice://${if (call) "call" else "open"}/$tag"))
        .addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP)

    fun openChat(context: Context, tag: String, call: Boolean = false): PendingIntent =
        PendingIntent.getActivity(context, 0, openIntent(context, tag, call), PendingIntent.FLAG_IMMUTABLE)

    // Telegram NotificationsController.createNotificationShortcut: the system, and phones that draw notifications in
    // their own way, take a conversation's picture from its shortcut first.
    private fun shortcut(context: Context, tag: String, name: String, icon: IconCompat, person: Person?) =
        ShortcutInfoCompat.Builder(context, tag).setShortLabel(name.legible()).setLongLabel(name.legible()).setIcon(icon)
            .setIntent(openIntent(context, tag)).setLongLived(true).setLocusId(LocusIdCompat(tag))
            .apply { person?.let(::setPerson) }.build()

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
            extras.putBoolean(WORDS, words)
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
            val card = hidden(context, shown.tag, old.extras.getString(REVISION).orEmpty(), old.number,
                old.category == Notification.CATEGORY_MESSAGE && old.actions != null, old.group == GROUP, silent = true)
            // "Mark as read" may have been tapped just before, and needs to know up to where.
            old.extras.getString(NOTICE_HISTORY)?.let { card.extras.putString(NOTICE_HISTORY, it) }
            manager.notify(shown.tag, CHILD, card)
        }
        tasks.launch(Dispatchers.IO) { NoticePhotos.keepOnly(context, emptySet()) }
    }

    @SuppressLint("MissingPermission")
    private fun display(context: Context, tag: String, batch: List<Request>, found: NoticeFaces, again: Boolean = false, count: Int? = null, follow: Boolean = true) {
        val manager = context.notifier()
        val children = manager.activeNotifications.filter { it.id == CHILD }
        val card = children.firstOrNull { it.tag == tag }?.notification
        val old = card.takeUnless { again }
        val latest = batch.last()
        val revision = UUID.randomUUID().toString()
        earlier.remove(tag)
        if (!again && !latest.silent) rang[tag] = SystemClock.elapsedRealtime()
        val quiet = latest.silent || again && (follow || !rings(tag))
        val group = isGroup(latest)
        val messages = latest.kind in setOf("message", "file", "group")
        val number = count ?: ((old?.number ?: 0) + batch.size)
        val before = shown.remove(tag)
        val faces = before?.faces?.plus(found) ?: found
        val picture = faces.chat(latest.title)
        val icon = IconCompat.createWithBitmap(picture)
        // After a restart the older messages on the card are no longer known here, and it stays as it is.
        if (again || old == null || before != null) shown[tag] = Shown(
            (before?.requests.takeIf { old != null }.orEmpty() + batch).takeLast(10), faces)
        val builder = base(context).setContentTitle(latest.title.legible()).setContentText(previewWords(latest.body))
            .setLargeIcon(picture.takeIf { latest.kind != OlderMessagesHere.KIND }).setWhen(card?.`when`?.takeIf { again } ?: System.currentTimeMillis()).setShowWhen(true)
            .setContentIntent(openChat(context, tag)).setDeleteIntent(action(context, DISMISS, tag, revision))
            // Only the pictures are new after a redraw. A silent card would take away the banner that may still be on the screen.
            .setNumber(number).setSilent(quiet).setOnlyAlertOnce(!follow)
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
        var conversation: ShortcutInfoCompat? = null
        val locked = AppLock.check()
        if (messages) {
            val style = NotificationCompat.MessagingStyle(Person.Builder().setName("You").build())
                .setGroupConversation(group)
            if (group) style.setConversationTitle(latest.title.legible())
            old?.let { NotificationCompat.MessagingStyle.extractMessagingStyleFromNotification(it) }
                ?.messages?.takeLast((10 - batch.size).coerceAtLeast(0))?.forEach {
                    val person = it.person
                    // The picture may have come after that message.
                    if (group || person == null) style.addMessage(it)
                    else style.addMessage(NotificationCompat.MessagingStyle.Message(it.text, it.timestamp, person.toBuilder().setIcon(icon).build())
                        .setData(it.dataMimeType, it.dataUri))
                }
            for (item in batch.takeLast(10)) {
                val writer = noticeWriter(item, group)
                val sender = writer?.name ?: if (group) latest.title else item.title
                val text = if (group) item.body.substringAfter(": ") else item.body
                // Two people with the same name are not one: the key keeps their messages apart.
                val person = Person.Builder().setName(sender.ifBlank { latest.title }.legible()).setKey(writer?.id)
                    .setIcon(writer?.let(faces::of)?.let(IconCompat::createWithBitmap) ?: icon).build()
                val timestamp = runCatching { Instant.parse(item.time).toEpochMilli() }.getOrDefault(System.currentTimeMillis())
                // The system keeps the picture of a message it takes for the same one, and goes by its time.
                val photo = faces.photo(item)
                val drawnAnew = (if (writer != null && faces.initialsOnly(setOf(writer)).isEmpty()) 1 else 0) + if (photo != null) 2 else 0
                val words = previewWords(if (group) ownWords(text) else splitReply(text)?.body ?: text)
                if (photo != null) style.addMessage(NotificationCompat.MessagingStyle.Message(if (photo.words) "Photo" else words, timestamp + drawnAnew, person)
                    .setData(photo.type, photo.uri))
                if (photo == null || photo.words) style.addMessage(words, timestamp + drawnAnew, person)
            }
            builder.setStyle(style)
            if (!locked) conversation = shortcut(context, tag, latest.title.ifBlank { "SZ Chat" }, icon, style.messages.lastOrNull()?.person.takeUnless { group })
                .takeIf { runCatching { ShortcutManagerCompat.pushDynamicShortcut(context, it) }.getOrDefault(false) }
            conversation?.let(builder::setShortcutInfo)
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
        manager.notify(tag, CHILD, if (locked) hidden(context, tag, revision, number, messages, children.any { it.tag != tag }, again || latest.silent) else builder.build())
        // The system keeps it for as long as the card is there. It isn't meant for the app's own menu on the home screen.
        if (conversation != null) runCatching { ShortcutManagerCompat.removeDynamicShortcuts(context, listOf(tag)) }
        revisions.posted(tag, revision)
        updateGroup(context)
        val now = shown[tag]
        if (follow && now != null && !faces.covers(writers(now.requests), now.requests)) tasks.launch {
            // The system lists a card a moment after it was posted.
            delay(250)
            redraw(context, tag, now)
        }
        if (follow) {
            awaited.remove(tag)?.cancel()
            if (now != null && isAppRef(now.requests.last().thread) && faces.initialsOnly(writers(now.requests)).isNotEmpty())
                awaited[tag] = tasks.launch { awaitPictures(context, tag) }
        }
    }

    // The picture of somebody in a linked group may be fetched only once they write, and until then it looks as if they had
    // none. Most people who still have initials after this really have none.
    private suspend fun awaitPictures(context: Context, tag: String) {
        for (pause in longArrayOf(2_000, 5_000, 15_000)) {
            delay(pause)
            val card = shown[tag] ?: return
            val missing = card.faces.initialsOnly(writers(card.requests))
            if (missing.isEmpty()) return
            if (NoticePictures.arrived(card.requests.last().thread, missing)) shown[tag]?.let { redraw(context, tag, it) }
        }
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
            // The system lists a card a moment after it was posted, and [shown] knows it at once.
            val open = children.filterNot { it.notification.extras.getBoolean(HIDDEN) }.mapNotNull { it.tag }
            val kept = open.toSet() + pending.keys + if (AppLock.locked) emptySet() else shown.keys
            withContext(Dispatchers.IO) { NoticePhotos.keepOnly(context, kept) }
            if (children.size < 2) {
                val hasSummary = active.any { it.id == SUMMARY }
                val survivor = children.singleOrNull()
                if (survivor?.notification?.group == GROUP) {
                    if (!Notifications.allowed(context)) return@launch
                    manager.notify(survivor.tag, CHILD, Notification.Builder.recoverBuilder(context, survivor.notification)
                        .apply { if (rings(survivor.tag)) setGroup(null) else setGroup(ALONE).setGroupAlertBehavior(Notification.GROUP_ALERT_SUMMARY) }
                        .setOnlyAlertOnce(true).build())
                    // Only wait for the regroup when the captured state has a summary to cancel.
                    if (!hasSummary) return@launch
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
                if (hasSummary) manager.cancel(SUMMARY)
                return@launch
            }
            if (!Notifications.allowed(context)) return@launch
            for (child in children) {
                if (child.notification.group != GROUP) manager.notify(child.tag, CHILD,
                    Notification.Builder.recoverBuilder(context, child.notification)
                        .setGroup(GROUP).setGroupAlertBehavior(if (rings(child.tag)) Notification.GROUP_ALERT_CHILDREN else Notification.GROUP_ALERT_SUMMARY)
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
            shown.remove(tag)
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
