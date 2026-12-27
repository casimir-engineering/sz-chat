package org.telegram.friends

import android.content.Context
import android.net.Uri
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import app.shenzhen.friends.plugin.FriendsException
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import org.json.JSONArray
import org.json.JSONObject
import java.util.UUID

/** [path] is empty while the picture is still on another of the person's devices. */
internal class OwnSticker(val id: String, val path: String, val moving: Boolean)

/** The person's stickers, in their order. The library keeps them, the same on all their devices. */
internal object MyStickers {
    /** Null until they were read. */
    var all by mutableStateOf<List<OwnSticker>?>(null)
        private set
    /** The IDs of those sent last, newest first. */
    var recent by mutableStateOf<List<String>>(emptyList())
        private set
    private var owner = ""
    // An earlier answer must not replace a later one.
    private val turn = Mutex()

    val on get() = FriendsHost.agreed("stickers")
    /** Whether any picture can become one, not only a sticker in a chat. */
    val fromFiles get() = "stickers.file" in FriendsHost.helperCapabilities()

    suspend fun read(account: String) {
        if (owner != account) { all = null; recent = emptyList(); owner = account }
        ask("stickers")
    }

    /** Every one of these calls is answered with all of them. */
    suspend fun ask(kind: String, fields: JSONObject = JSONObject()) = turn.withLock {
        val answer = FriendsHost.call(kind, fields)
        all = answer.entries("stickers").map { OwnSticker(it.string("id"), it.string("path"), it.optBoolean("moving")) }.distinctBy { it.id }
        recent = answer.strings("recent").distinct()
    }

    // The last word has to arrive too, when the panel is gone already.
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private var shown = emptyList<String>()
    // The same ones have to be said again after the connection was gone.
    private var times = 0
    private var telling = false

    /** Says which are on the screen: on mobile data only their pictures come from the person's other devices. */
    fun show(ids: List<String>) {
        shown = ids.take(60)
        times++
        if (telling) return
        telling = true
        scope.launch {
            try {
                do {
                    val now = times
                    // Without it they only come later.
                    try { FriendsHost.call("stickers_shown", JSONObject().put("sticker_ids", JSONArray(shown))) } catch (_: Exception) { }
                } while (now != times)
            } finally { telling = false }
        }
    }
}

// The library says why nothing more fits. Everything else is said here.
private fun reason(error: Exception, otherwise: String) = (error as? FriendsException)?.takeIf { it.code == "limit" }?.message ?: otherwise

/** What is done with the person's stickers from a chat, or from the panel below it. */
@Stable
internal class StickerActions(private val scope: CoroutineScope, private val maker: StickerMaker, private val failed: (String?) -> Unit) {
    private class Said(val text: String, val undo: (suspend () -> Unit)?)
    private var said by mutableStateOf<Said?>(null)

    private fun act(failure: String, block: suspend () -> Unit) {
        scope.launch {
            failed(null)
            try { block() }
            // No answer in time counts as a failure, though it is a kind of cancellation too.
            catch (_: TimeoutCancellationException) { failed(failure) }
            catch (cancel: CancellationException) { throw cancel }
            catch (error: Exception) { failed(reason(error, failure)) }
        }
    }

    /** For the menu of a message. */
    fun choices(item: JSONObject): List<MenuChoice> {
        val id = item.string("sticker_id")
        making(item)?.let { return listOf(MenuChoice("Add to stickers", R.drawable.menu_sticker_add, it)) }
        if (!MyStickers.on || id.isEmpty() || !item.has("my_sticker")) return emptyList()
        return listOf(if (item.optBoolean("my_sticker")) MenuChoice("Remove from stickers", R.drawable.msg_unfave) { remove(id) }
            else MenuChoice("Add to stickers", R.drawable.menu_sticker_add) {
                act("Couldn’t add the sticker. Try again.") {
                    MyStickers.ask("sticker_add", JSONObject().put("sticker_id", id))
                    said = Said("Added to your stickers", null)
                }
            })
    }

    /** For any other picture of a message. Null: it can't be one, or is one of the person's already. [viewed]: on the whole screen. */
    fun making(item: JSONObject, viewed: Context? = null): (() -> Unit)? {
        if (item.string("sticker_id").isNotEmpty() || !canBeSticker(item)) return null
        return {
            failed(null)
            if (viewed == null) maker.make(item, { said = Said(it, null) }, { failed(it) })
            else maker.make(item, { sayShortly(viewed, it) }, { sayShortly(viewed, it) })
        }
    }

    fun make(uris: List<Uri>) { failed(null); maker.make(uris, { said = Said(it, null) }, { failed(it) }) }

    fun remove(id: String) = act("Couldn’t remove the sticker. Try again.") {
        // Another device may have moved it since.
        MyStickers.ask("stickers")
        val place = MyStickers.all.orEmpty().indexOfFirst { it.id == id }
        MyStickers.ask("sticker_remove", JSONObject().put("sticker_id", id))
        said = Said("Removed from your stickers", if (place < 0) null else ({
            MyStickers.ask("sticker_add", JSONObject().put("sticker_id", id).put("index", place))
        }))
    }

    /** [done] whether it worked or not. */
    fun place(id: String, index: Int, done: () -> Unit) = act("Couldn’t move the sticker. Try again.") {
        try { MyStickers.ask("sticker_place", JSONObject().put("sticker_id", id).put("index", index)) } finally { done() }
    }

    /** Says for a moment what was done. */
    @Composable
    fun Note(modifier: Modifier) {
        val now = said ?: return
        LaunchedEffect(now) {
            delay(if (now.undo == null) 2200 else 5000)
            if (said === now) said = null
        }
        Snackbar(modifier, action = now.undo?.let { undo ->
            { TextButton({ said = null; act("Couldn’t undo. Try again.") { undo() } }) { Text("Undo", color = MaterialTheme.colorScheme.inversePrimary) } }
        }) { Text(now.text) }
    }
}

@Composable
internal fun rememberStickerActions(key: String, failed: (String?) -> Unit): StickerActions {
    val scope = rememberCoroutineScope()
    val tell by rememberUpdatedState(failed)
    val maker = rememberStickerMaker()
    return remember(key) { StickerActions(scope, maker) { tell(it) } }
}

/** Sends a sticker into the chat by itself: what is being written stays as it is. Null where the chat takes none; while not [enabled] nothing goes. */
@Composable
internal fun stickerSender(id: String, group: Boolean, features: Set<String>?, enabled: Boolean, report: (String?) -> Unit, sent: () -> Unit): ((OwnSticker) -> Unit)? {
    val scope = rememberCoroutineScope()
    val told by rememberUpdatedState(sent)
    // Those that may have gone although no answer came. The same token again never sends twice.
    val unsure = remember(id) { mutableMapOf<String, String>() }
    val ready by rememberUpdatedState(enabled)
    // The panel stays while the connection is gone for a moment.
    var offered by remember(id) { mutableStateOf(false) }
    if (MyStickers.on) SideEffect { offered = true }
    if (!offered && !MyStickers.on || isChannelRef(id) || features != null && "photo" !in features && "sticker" !in features) return null
    return send@{ sticker ->
        if (!ready) return@send
        val token = unsure.remove(sticker.id) ?: UUID.randomUUID().toString()
        scope.launch {
            report(null)
            try {
                FriendsHost.call("send_sticker", JSONObject().put("conversation_id", if (group) "group:$id" else id)
                    .put("sticker_id", sticker.id).put("client_token", token))
                told()
            } catch (_: TimeoutCancellationException) {
                unsure[sticker.id] = token
                report("Couldn’t send the sticker. Try again.")
            } catch (cancel: CancellationException) { throw cancel }
            catch (error: Exception) {
                if (error !is FriendsException) unsure[sticker.id] = token
                // The same as for a photo there.
                report(if (group && (error as? FriendsException)?.code == "group_needs_update") GROUP_UPDATE_NOTICE
                    else reason(error, "Couldn’t send the sticker. Try again."))
            }
        }
    }
}
