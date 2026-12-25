package org.telegram.friends

import android.annotation.SuppressLint
import android.app.Activity
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.app.NotificationCompat
import app.shenzhen.friends.notify.Notifications
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.first
import org.json.JSONObject

/** Something only the person can do for a linked app, like signing in again. The connector writes the words. */
internal data class NeedsYou(val app: String, val name: String, val id: String, val title: String, val text: String,
                             /** The start of an address that opens the other program, or empty. */
                             val open: String,
                             /** Where there is more to see in SZ Chat, or empty. */
                             val chat: String,
                             /** A tap means something. If not, only the words count. */
                             val canTap: Boolean,
                             /** How often the connector has asked again. */
                             val reminder: Int) {
    val key get() = "$app|$id"
    val elsewhere get() = "Open ${name.ifBlank { "the app" }} on the phone you use it on."

    companion object {
        // Only the bare start of an address. Nothing after it, so nobody can make the other program do something.
        private val bare = Regex("[a-z][a-z0-9+.-]{1,30}://")
        private val never = setOf("http", "https", "file", "content", "intent", "javascript", "data", "about", "tel", "sms",
            "smsto", "mms", "mmsto", "mailto", "market", "android-app", "package", "szchat", "szchat-notice", "szfriends", "szmessenger")

        fun safe(open: String) = open.takeIf { bare.matches(it) && it.removeSuffix("://") !in never }.orEmpty()

        fun of(list: JSONObject?): List<NeedsYou> = list?.entries("needs_you").orEmpty().mapNotNull { row ->
            val app = row.string("app_id")
            val title = row.string("title").trim()
            if (app.isEmpty() || title.isEmpty() || row.optBoolean("done")) return@mapNotNull null
            val open = safe(row.string("open"))
            // An address we don't open: no button either.
            val canTap = row.optBoolean("can_tap") && (open.isNotEmpty() || row.string("open").isBlank())
            NeedsYou(app, row.string("app_name").trim(), row.string("id"), title, row.string("text").trim(),
                if (canTap) open else "",
                row.string("chat").takeIf { canTap && it.startsWith("${appTab(app)}:") }.orEmpty(), canTap, row.optInt("reminder"))
        }.distinctBy { it.app }
    }
}

private const val NOTICE = 5811
private const val NOTICES = 5812
private const val GROUP = "szchat.needs"
// The one for messages, with sound. MessageNotifications makes it.
private const val CHANNEL = "szchat.messages"
private const val APP = "app"
private const val ID = "id"
private const val OPEN = "open"
private const val ROUTE = "route"
private const val CAN_TAP = "can_tap"
/** For [MessageNotifications.target]: the chats, with the card at the top. */
internal const val NEEDS_YOU = "needs"
/** The notification follows what the list says is open: it comes, sounds again when the connector asks again, and goes when it is done. */
internal object NeedsYouNotices {
    private val tasks = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private lateinit var app: Context
    /** Requests whose app isn't on this phone. */
    var elsewhere by mutableStateOf(emptySet<String>())
        private set

    private fun manager() = app.getSystemService(NotificationManager::class.java)
    // Per app: which request, and how often it has sounded here. So a restart doesn't make it sound again.
    private val told by lazy { app.getSharedPreferences("needs_you", Context.MODE_PRIVATE) }

    fun install(context: Context) {
        app = context.applicationContext
        tasks.launch { FriendsHost.list.collect { if (it != null) follow(NeedsYou.of(it)) } }
    }

    private fun follow(open: List<NeedsYou>) {
        val apps = open.mapTo(hashSetOf()) { it.app }
        val shown = runCatching { manager().activeNotifications.filter { it.id == NOTICE } }.getOrDefault(emptyList())
        shown.filter { it.tag !in apps }.forEach { manager().cancel(it.tag, NOTICE) }
        val gone = told.all.keys - apps
        if (gone.isNotEmpty()) told.edit().apply { gone.forEach(::remove) }.apply()
        elsewhere = elsewhere.intersect(open.mapTo(hashSetOf()) { it.key })
        for (item in open) {
            val time = "${item.reminder} ${item.id}"
            val before = told.getString(item.app, null)
            if (before == null || before.substringAfter(' ') != item.id || (before.substringBefore(' ').toIntOrNull() ?: 0) < item.reminder) {
                if (Notifications.allowed(app) && post(item, sound = true)) told.edit().putString(item.app, time).apply()
            } else if (!AppLock.check()) shown.firstOrNull { it.tag == item.app }?.let { old ->
                // Other words for the same request. Dismissed, it stays away until the connector asks again.
                val was = old.notification.extras
                if (was.getCharSequence(NotificationCompat.EXTRA_TITLE)?.toString() != item.title.legible() ||
                    was.getCharSequence(NotificationCompat.EXTRA_TEXT)?.toString() != item.text) post(item, sound = false)
            }
        }
        // Goes with the last one, also when that was swiped away.
        val left = runCatching { manager().activeNotifications.mapTo(hashSetOf()) { it.id } }.getOrDefault(emptySet())
        if (NOTICES in left && NOTICE !in left) manager().cancel(NOTICES)
    }

    @SuppressLint("MissingPermission")
    private fun post(item: NeedsYou, sound: Boolean): Boolean = runCatching {
        val tap = PendingIntent.getActivity(app, 0, Intent(app, NeedsYouActivity::class.java)
            .setData(Uri.fromParts("szchat-needs", item.app, null)).putExtra(APP, item.app).putExtra(ID, item.id)
            .putExtra(OPEN, item.open).putExtra(ROUTE, route(item)).putExtra(CAN_TAP, item.canTap),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        manager().notify(NOTICES, hidden(app).setGroupSummary(true).setSilent(true)
            .setContentIntent(MessageNotifications.openChat(app, NEEDS_YOU)).build())
        if (AppLock.check()) manager().notify(item.app, NOTICE, hidden(app).setCategory(NotificationCompat.CATEGORY_REMINDER)
            .setContentIntent(tap).setSilent(!sound).setOnlyAlertOnce(!sound).build())
        else manager().notify(item.app, NOTICE, base(app).setContentTitle(item.title.legible()).setContentText(item.text)
            .setStyle(NotificationCompat.BigTextStyle().bigText(item.text)).setCategory(NotificationCompat.CATEGORY_REMINDER)
            .setContentIntent(tap).setSilent(!sound).setOnlyAlertOnce(!sound)
            .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
            .setPublicVersion(hidden(app).build()).build())
    }.isSuccess

    private fun base(context: Context) = NotificationCompat.Builder(context, CHANNEL).setSmallIcon(R.drawable.chat_notification)
        .setColor(0xff11acfa.toInt()).setLocalOnly(true)
        // From Android 16 on, the second notification outside a group is made silent, and that could be this one or a message.
        .setGroup(GROUP).setGroupAlertBehavior(NotificationCompat.GROUP_ALERT_CHILDREN)
    private fun hidden(context: Context) = base(context).setContentTitle("SZ Chat").setContentText("One of your apps needs you")

    /** The app has just locked: the cards that are there lose their words. They come back with the next change after it is open. */
    @SuppressLint("MissingPermission")
    fun hide(context: Context) {
        val manager = context.getSystemService(NotificationManager::class.java)
        if (!Notifications.allowed(context)) return
        for (shown in manager.activeNotifications) if (shown.id == NOTICE) manager.notify(shown.tag, NOTICE, hidden(context)
            .setCategory(NotificationCompat.CATEGORY_REMINDER).setContentIntent(shown.notification.contentIntent)
            .setSilent(true).setOnlyAlertOnce(true).build())
    }

    /** A tap on the card or on the line in a chat. */
    fun tap(from: Context, item: NeedsYou) {
        if (!item.canTap) return
        answer(item.app, item.id)
        if (item.open.isNotEmpty()) launch(from, item.open, item.key)
        else if (item.chat.isNotEmpty()) MessageNotifications.target.value = route(item)
    }

    /** A tap on the notification. The app may have started for it, and knows nothing yet. */
    fun tap(from: Activity, intent: Intent) {
        val appId = intent.getStringExtra(APP) ?: return
        val id = intent.getStringExtra(ID).orEmpty()
        FriendsHost.startForCallService()
        BackgroundCalls.wake(app)
        val list = FriendsHost.list.value
        val item = NeedsYou.of(list).firstOrNull { it.app == appId }
        // Done a moment ago: then there is nothing to open any more.
        val over = list != null && item == null
        if (!over && (item?.canTap ?: intent.getBooleanExtra(CAN_TAP, false))) answer(appId, item?.id ?: id)
        val open = if (over) "" else item?.open ?: NeedsYou.safe(intent.getStringExtra(OPEN).orEmpty())
        if (open.isNotEmpty() && launch(from, open, item?.key ?: "$appId|$id")) return
        MessageNotifications.target.value = when {
            over || open.isNotEmpty() -> NEEDS_YOU
            item != null -> route(item)
            else -> intent.getStringExtra(ROUTE) ?: NEEDS_YOU
        }
        from.startActivity(Intent(from, MainActivity::class.java)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP))
    }

    private fun route(item: NeedsYou): String {
        val account = FriendsHost.list.value?.optJSONObject("footer")?.string("friends_id").orEmpty()
        return if (item.chat.isEmpty() || account.isEmpty()) NEEDS_YOU else noticeTag(account, item.chat)
    }

    /** The connector gets ready for the person while the other program opens. Once for each tap and never again by itself:
     *  it acts on every one. */
    private fun answer(appId: String, id: String) {
        // Reaches it although another program is in front a moment later.
        val lock = PushWake.awake(app, 25_000)
        tasks.launch {
            try {
                withTimeoutOrNull(20_000) {
                    FriendsHost.ready.first { it }
                    FriendsHost.call("needs_you_tap", JSONObject().put("app_id", appId).put("event_id", id), 15_000)
                }
            } catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { /* The other program opens anyway. */ }
            finally { if (lock.isHeld) lock.release() }
        }
    }

    private fun launch(from: Context, open: String, key: String): Boolean {
        val found = try {
            from.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(open)).addCategory(Intent.CATEGORY_BROWSABLE)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
            true
        } catch (_: ActivityNotFoundException) { false }
        catch (_: SecurityException) { false }
        elsewhere = if (found) elsewhere - key else elsewhere + key
        return found
    }
}

/** Has no screen of its own. Android lets only a screen open another program from a notification. */
class NeedsYouActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        if (savedInstanceState == null) NeedsYouNotices.tap(this, intent)
        finish()
    }
}

/** At the top of the chats, and of the tab of that app. */
@Composable
internal fun NeedsYouCard(item: NeedsYou, app: PluginApp?) {
    val context = LocalContext.current
    val elsewhere = item.key in NeedsYouNotices.elsewhere
    Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 8.dp).clip(RoundedCornerShape(14.dp))
        .background(MaterialTheme.colorScheme.primary.copy(alpha = .12f))
        .then(if (item.canTap) Modifier.clickable(role = Role.Button) { NeedsYouNotices.tap(context, item) } else Modifier)
        .padding(12.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
        AppIcon(app?.source.orEmpty(), item.name.ifBlank { app?.name.orEmpty() }, 40.dp, icon = app?.icon.orEmpty())
        Column(Modifier.weight(1f)) {
            Text(item.title.legible(), fontSize = 16.sp, fontWeight = FontWeight.SemiBold)
            val text = if (elsewhere) item.elsewhere else item.text
            if (text.isNotEmpty()) Text(text, Modifier.padding(top = 2.dp), fontSize = 14.sp,
                color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        if (item.canTap) Icon(painterResource(R.drawable.msg_arrow_back), null, Modifier.size(22.dp).rotate(180f), tint = nearbyInk())
    }
}

/** Above the writing field in the chats of that app. */
@Composable
internal fun NeedsYouLine(chat: String) {
    if (!isAppRef(chat)) return
    val list by FriendsHost.list.collectAsState()
    val item = remember(list, chat) { NeedsYou.of(list).firstOrNull { chat.startsWith("${appTab(it.app)}:") && chat != it.chat } } ?: return
    val context = LocalContext.current
    Row(Modifier.fillMaxWidth().background(MaterialTheme.colorScheme.primary.copy(alpha = .12f))
        .then(if (item.canTap) Modifier.clickable(role = Role.Button) { NeedsYouNotices.tap(context, item) } else Modifier)
        .heightIn(min = 44.dp).padding(horizontal = 14.dp), Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
        Text(if (item.key in NeedsYouNotices.elsewhere) item.elsewhere else item.title.legible(), Modifier.weight(1f), fontSize = 15.sp,
            fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis, color = nearbyInk())
        if (item.canTap) Icon(painterResource(R.drawable.msg_arrow_back), null, Modifier.size(18.dp).rotate(180f), tint = nearbyInk())
    }
}
