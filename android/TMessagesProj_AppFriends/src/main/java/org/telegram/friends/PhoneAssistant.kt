package org.telegram.friends

import android.app.KeyguardManager
import android.app.PendingIntent
import android.content.Context
import android.os.Build
import androidx.annotation.RequiresApi
import androidx.appfunctions.*
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.content.edit
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import org.json.JSONObject

/*
 * Android's own form of MCP: AppFunctions, which the assistant on the phone finds in the system's registry and calls
 * through this service. Android lets only assistants it has authorised do so.
 *
 * As with SZ Chat's own agents, an assistant starts with no access. Every function is declared off, and the person
 * turns them on in Settings, for the account they are using. Reading messages is a separate choice.
 */
internal data class AssistantAccess(val use: Boolean = false, val read: Boolean = false)

internal object PhoneAssistant {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val changes = Mutex()
    private var changed by mutableStateOf(0)
    fun access(context: Context, account: String): AssistantAccess { changed; return saved(context, account) }

    private fun prefs(context: Context) = context.getSharedPreferences("phone_assistant", Context.MODE_PRIVATE)
    private fun manager(context: Context) =
        if (Build.VERSION.SDK_INT >= 36) runCatching { AppFunctionManager.getInstance(context) }.getOrNull() else null

    /** Android may have the feature and still not list any app's functions, which Google decides per phone. */
    @android.annotation.SuppressLint("RestrictedApi") // The library marks this public method as its own.
    suspend fun available(context: Context): Boolean {
        val manager = manager(context) ?: return false
        return try { manager.isAppFunctionEnabled(id("findChats")); true }
        catch (cancel: CancellationException) { throw cancel }
        catch (_: Exception) { false }
    }

    private fun id(name: String) = "org.telegram.friends.BasePhoneAssistantService#$name"

    fun saved(context: Context, account: String): AssistantAccess = prefs(context).run {
        if (account.isBlank() || getString("account", null) != account) return AssistantAccess()
        val use = getBoolean("use", false)
        AssistantAccess(use, use && getBoolean("read", false))
    }

    /** Another account on this phone, or a reset one, has not been given to the assistant. */
    fun install(context: Context) {
        // Nothing to restore or close where nobody ever turned this on: every function is declared off.
        if (manager(context) == null || !prefs(context).contains("account")) return
        scope.launch {
            FriendsHost.list.map { it?.optJSONObject("footer")?.string("friends_id").orEmpty() }
                .distinctUntilChanged().collect { account ->
                    if (account.isBlank()) return@collect
                    val saved = saved(context, account)
                    runCatching { changes.withLock { publish(context, saved) } }
                }
        }
    }

    suspend fun set(context: Context, account: String, next: AssistantAccess) = changes.withLock {
        require(account.isNotBlank())
        val before = saved(context, account)
        // Closing takes effect here first, whatever Android's registry answers.
        fun save(value: AssistantAccess) {
            prefs(context).edit(commit = true) {
                putString("account", account)
                putBoolean("use", value.use)
                putBoolean("read", value.use && value.read)
            }
            changed++
        }
        save(next)
        try { publish(context, next) }
        catch (failure: Exception) {
            if (next.use && !before.use || next.read && !before.read) save(before)
            throw failure
        }
    }

    private suspend fun publish(context: Context, access: AssistantAccess) {
        if (Build.VERSION.SDK_INT < 36) return
        val manager = manager(context) ?: return
        val functions = listOf("findChats", "sendMessage", "openChat", "prepareVoiceCall")
            .associate { id(it) to access.use } + (id("readMessages") to (access.use && access.read))
        for ((id, enabled) in functions) {
            val state = if (enabled) AppFunctionManager.APP_FUNCTION_STATE_ENABLED else AppFunctionManager.APP_FUNCTION_STATE_DISABLED
            // Android registers the functions a moment after an install or update.
            for (attempt in 0..4) {
                try { manager.setAppFunctionEnabled(id, state); break }
                catch (cancel: CancellationException) { throw cancel }
                catch (failure: Exception) { if (attempt == 4) throw failure else delay(400L shl attempt) }
            }
        }
    }
}

/** A chat with one friend or a group. */
@AppFunctionSerializable(isDescribedByKDoc = true)
class AssistantChatInfo(
    /** Identifies the chat in the other functions. */
    val chatId: String,
    /** The name of the friend or the group. */
    val name: String,
    /** True for a group, false for one friend. */
    val isGroup: Boolean,
    /** True when the chat has messages the user has not read. */
    val hasUnreadMessages: Boolean,
)

/** A message that was handed to SZ Chat for sending. */
@AppFunctionSerializable(isDescribedByKDoc = true)
class AssistantSentMessage(
    /** The name of the friend or group it was sent to. */
    val chatName: String,
    /** How far delivery has come, for example "Delivered". The message is sent later if the friend is offline. */
    val deliveryStatus: String?,
)

/** A message or file in a chat. */
@AppFunctionSerializable(isDescribedByKDoc = true)
class AssistantMessage(
    /** The name of the person who sent it. Null when the user sent it. */
    val sender: String?,
    /** The text of the message. Null for a file without text. */
    val text: String?,
    /** The earlier text this message answers, if any. */
    val quotedText: String?,
    /** The name of the file, if this is a file. */
    val fileName: String?,
    /** When it was sent, in the user's own language and time zone. */
    val sentAt: String?,
)

private class AssistantTarget(val id: String, val ref: String, val row: JSONObject, val all: Map<String, JSONObject>) {
    val name get() = row.string("title").ifBlank { "Unnamed chat" }
    val group get() = ref.startsWith("group:")
}

@RequiresApi(36)
@AppFunctionServiceEntryPoint(
    serviceName = "PhoneAssistantService",
    appFunctionXmlFileName = "phone_assistant_service",
)
abstract class BasePhoneAssistantService : AppFunctionService() {

    /**
     * Finds the user's chats in SZ Chat, most recent first.
     *
     * @param searchQuery Part of the name of a friend or group. Leave out to list the most recent chats.
     * @param onlyUnread True to return only chats with unread messages.
     * @param maxResults The most chats to return, up to 50. Returns up to 20 when left out.
     * @return The matching chats. Empty when none match.
     */
    @AppFunctionDeclaration(isDescribedByKDoc = true, isEnabled = false)
    suspend fun findChats(searchQuery: String? = null, onlyUnread: Boolean = false, maxResults: Int = 0): List<AssistantChatInfo> {
        val account = begin()
        val query = searchQuery?.trim().orEmpty()
        return chats(account).filter {
            (query.isEmpty() || it.name.contains(query, true)) && (!onlyUnread || it.row.optBoolean("unread"))
        }.take(amount(maxResults)).map { AssistantChatInfo(it.id, it.name, it.group, it.row.optBoolean("unread")) }
    }

    /**
     * Sends a text message to a friend or group in SZ Chat. The message is sent at once.
     *
     * @param chatId The ID of the chat to send to.
     * @param text The text to send, exactly as the friend should read it.
     * @return The chat it was sent to and how far delivery has come.
     */
    @AppFunctionDeclaration(isDescribedByKDoc = true, isEnabled = false)
    suspend fun sendMessage(chatId: String, text: String): AssistantSentMessage {
        val account = begin()
        if (text.isBlank()) throw AppFunctionInvalidArgumentException("The message is empty.")
        if ('\u0000' in text || text.toByteArray().size > GROUP_BYTES)
            throw AppFunctionInvalidArgumentException("The message is too long. Use at most $GROUP_BYTES bytes.")
        val chat = chat(account, chatId)
        val draft = Draft(text)
        return friends {
            val sent = if (chat.group) {
                if (!canSendGroup(groupSnapshot(chat.ref))) throw AppFunctionNotSupportedException("This group can’t receive messages now.")
                assistantCall("send_group_message", groupMessage(chat.ref.removePrefix("group:"), draft))
            } else assistantCall("send_message", draft.fields(chat.ref))
            AssistantSentMessage(chat.name, delivery(chat, sent, text))
        }
    }

    /**
     * Reads the latest messages in one chat. The messages stay unread in SZ Chat.
     *
     * @param chatId The ID of the chat to read.
     * @param maxResults The most messages to return, up to 50. Returns up to 20 when left out.
     * @return The latest messages, oldest first. Empty when the chat has none.
     */
    @AppFunctionDeclaration(isDescribedByKDoc = true, isEnabled = false)
    suspend fun readMessages(chatId: String, maxResults: Int = 0): List<AssistantMessage> {
        val account = begin(reading = true)
        val chat = chat(account, chatId)
        return friends { messages(chat) }.takeLast(amount(maxResults))
    }

    /**
     * Opens a chat in SZ Chat, where the user can read and write.
     *
     * @param chatId The ID of the chat to open.
     * @return The screen to show to the user.
     */
    @AppFunctionDeclaration(isDescribedByKDoc = true, isEnabled = false)
    suspend fun openChat(chatId: String): PendingIntent = MessageNotifications.openChat(this, chat(begin(), chatId).id)

    /**
     * Opens SZ Chat ready to call a friend. The call starts when the user confirms it on the screen. Groups are not
     * supported.
     *
     * @param chatId The ID of the chat with the friend to call.
     * @return The screen to show to the user.
     */
    @AppFunctionDeclaration(isDescribedByKDoc = true, isEnabled = false)
    suspend fun prepareVoiceCall(chatId: String): PendingIntent {
        val chat = chat(begin(), chatId)
        if (chat.group) throw AppFunctionInvalidArgumentException("This chat is a group. Only one friend can be called.")
        return MessageNotifications.openChat(this, chat.id, call = true)
    }

    private fun amount(asked: Int) = if (asked <= 0) 20 else asked.coerceAtMost(50)

    /** The account this call is for, once SZ Chat runs, the phone is unlocked and the person allows it. */
    private suspend fun begin(reading: Boolean = false): String {
        if (getSystemService(KeyguardManager::class.java).isDeviceLocked)
            throw AppFunctionPermissionRequiredException("The phone is locked. Unlock it first.")
        // What it sends is still on its way when this call is over.
        withContext(Dispatchers.Main) {
            if (Quiet.rests(applicationContext)) BackgroundCalls.work(applicationContext)
        }
        val account = withTimeoutOrNull(10_000) {
            FriendsHost.startForCallService()
            FriendsHost.ready.first { it }
            FriendsHost.list.first { !it?.optJSONObject("footer")?.string("friends_id").isNullOrBlank() }
                ?.optJSONObject("footer")?.string("friends_id")
        } ?: throw AppFunctionAppUnknownException("SZ Chat could not start. Open it and try again.")
        val access = PhoneAssistant.saved(this, account)
        if (!access.use || reading && !access.read)
            throw AppFunctionDisabledException("Turned off in SZ Chat, under Settings, Phone assistant.")
        return account
    }

    private suspend fun <T> friends(block: suspend () -> T): T = try { block() }
        catch (failure: AppFunctionException) { throw failure }
        catch (_: TimeoutCancellationException) { throw AppFunctionAppUnknownException("SZ Chat did not answer in time.") }
        catch (cancel: CancellationException) { throw cancel }
        catch (_: Exception) { throw AppFunctionAppUnknownException("SZ Chat could not do this now.") }

    /** The view's present state. Subscribing changes nothing in the account, not even what is unread. */
    private suspend fun view(name: String, params: JSONObject? = null): JSONObject? {
        val fields = JSONObject().put("view", name).put("assistant", true).apply { params?.let { put("params", it) } }
        return withContext(NonCancellable) {
            val routed = FriendsHost.request(FriendsHost.HOST, "subscribe", fields)
            val subscription = routed.reply.optJSONObject("result")?.string("subscription")
            if (!subscription.isNullOrBlank()) runCatching {
                FriendsHost.call("unsubscribe", JSONObject().put("subscription", subscription), 2_000)
            }
            routed.snapshot?.optJSONObject("data")
        }
    }

    private suspend fun chats(account: String): List<AssistantTarget> {
        val able = FriendsHost.helperCapabilities()
        val groups = if ("groups" in able) view("groups") else null
        val all = chatDirectory(friends { currentOrdinaryChats() }, groups)
        return accessibleChats(all).map { (ref, row) -> AssistantTarget(noticeTag(account, ref), ref, row, all) }
    }

    private suspend fun chat(account: String, id: String) = chats(account).firstOrNull { it.id == id }
        ?: throw AppFunctionElementNotFoundException("No chat has this ID.")

    private suspend fun groupSnapshot(ref: String) =
        view("group_conversation", JSONObject().put("group_id", ref.removePrefix("group:")))

    private suspend fun items(chat: AssistantTarget): List<JSONObject> =
        if (chat.group) groupSnapshot(chat.ref)?.let(::groupBubbles).orEmpty().asReversed()
        else view("conversation_preview", JSONObject().put("conversation_id", chat.ref))?.entries("items").orEmpty()

    private suspend fun messages(chat: AssistantTarget): List<AssistantMessage> {
        var day = ""
        var clock = ""
        val asked = mutableMapOf<String, Boolean>()
        return items(chat).mapNotNull { item ->
            val kind = item.string("kind")
            if (kind == "day") { day = item.string("label"); clock = "" }
            item.string("time_label").takeIf { it.isNotBlank() }?.let { clock = it }
            if (kind != "message" && kind != "transfer") return@mapNotNull null
            val raw = item.string("text")
            val reply = splitReply(raw)
            AssistantMessage(
                sender = if (item.string("direction") == "out") null else if (chat.group && blockedIn(chat.ref, item.string("sender_id"), chat.all, asked)) MEMBER else item.string("sender").ifBlank { chat.name },
                text = (reply?.body ?: raw).ifBlank { null },
                quotedText = reply?.quote,
                fileName = item.optJSONObject("file")?.string("name")?.ifBlank { null },
                sentAt = listOf(day, clock).filter { it.isNotBlank() }.joinToString(", ").ifBlank { null },
            )
        }
    }

    /** Stays a moment, so a woken SZ Chat can reach the friend before Android may pause it again. */
    private suspend fun delivery(chat: AssistantTarget, sent: JSONObject, text: String): String? {
        val id = sent.string("item_id").ifBlank { sent.string("message_id") }
        var label: String? = null
        withTimeoutOrNull(6_000) {
            while (true) {
                val item = items(chat).lastOrNull {
                    it.string("direction") == "out" && if (id.isNotBlank() && !chat.group) it.string("item_id") == id else it.string("text") == text
                }
                val status = item?.optJSONObject("status")
                label = status?.string("label")?.ifBlank { null }
                if (status?.string("state") in setOf("delivered", "failed") || label == "Delivered") break
                delay(500)
            }
        }
        return label
    }
}
