package org.telegram.friends

import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDirection
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.shenzhen.friends.plugin.FriendsException
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.launch
import org.json.JSONObject

// A link, place or anything else that somebody shared in a chat of a linked app. Whoever wrote it may mean harm:
// nothing in it opens without a tap, nothing is loaded from its address, and the server it leads to is always shown.

internal fun sharedCard(item: JSONObject): JSONObject? =
    item.optJSONObject("card")?.takeIf { item.string("kind") == "message" && it.string("title").isNotBlank() }

internal enum class CardTap { BROWSER, APP, ASK }

/** The address, where the server that it leads to can be shown with it. */
internal fun cardAddress(card: JSONObject): String =
    card.string("url").takeIf { it.startsWith("https://") && card.string("host").isNotBlank() }.orEmpty()

private fun opens(card: JSONObject) = card.optJSONObject("open")?.takeIf { it.string("url").isNotBlank() && it.string("label").isNotBlank() }

private fun askAction(item: JSONObject) = item.entries("actions").firstOrNull { it.string("action") == "resolve_card" && it.string("label").isNotBlank() }

/** What a tap on the card does. Null: nothing. */
internal fun cardTap(item: JSONObject, card: JSONObject): CardTap? = when {
    cardAddress(card).isNotEmpty() -> CardTap.BROWSER
    opens(card) != null -> CardTap.APP
    askAction(item) != null && card.string("state") != "asking" -> CardTap.ASK
    else -> null
}

private fun symbol(kind: String) = when (kind) {
    "link" -> R.drawable.msg_link
    "app" -> R.drawable.msg_openin
    "place" -> R.drawable.msg_location
    "contact" -> R.drawable.msg_contacts
    "record" -> R.drawable.msg_saved
    else -> R.drawable.msg_info
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
internal fun SharedCard(item: JSONObject, card: JSONObject, tap: ((CardTap) -> Unit)?, doubleTap: (() -> Unit)?, menu: () -> Unit) {
    val main = if (tap == null) null else cardTap(item, card)
    val ink = LocalContentColor.current
    val quiet = ink.copy(alpha = .78f)
    val open = opens(card)
    Column(Modifier.padding(vertical = 3.dp).width(270.dp).clip(RoundedCornerShape(10.dp)).background(ink.copy(alpha = .08f))
        .combinedClickable(onClickLabel = when (main) {
            CardTap.BROWSER -> "Open in the browser"
            CardTap.APP -> open?.string("label")
            CardTap.ASK -> askAction(item)?.string("label")
            null -> "Message options"
        }, onLongClickLabel = "Message options", onLongClick = menu, onDoubleClick = doubleTap, onClick = { if (main == null) menu() else tap?.invoke(main) })) {
        Row(Modifier.padding(10.dp), Arrangement.spacedBy(10.dp)) {
            val picture = card.optJSONObject("picture")
            Box(Modifier.size(56.dp).clip(RoundedCornerShape(8.dp)).background(ink.copy(alpha = .1f)), Alignment.Center) {
                val image = if (picture == null) null else rememberPicture(picture.string("path"), 256)
                if (image != null) Image(image, null, Modifier.fillMaxSize(), ContentScale.Crop)
                else if (picture == null) Icon(painterResource(symbol(card.string("kind"))), null, Modifier.size(28.dp), tint = quiet)
            }
            Column(Modifier.weight(1f), Arrangement.spacedBy(2.dp)) {
                Text(card.string("title"), fontSize = 16.sp, lineHeight = 20.sp, fontWeight = FontWeight.SemiBold,
                    maxLines = 3, overflow = TextOverflow.Ellipsis)
                card.string("description").takeIf { it.isNotBlank() }?.let {
                    Text(it, fontSize = 14.sp, lineHeight = 18.sp, maxLines = 3, overflow = TextOverflow.Ellipsis)
                }
                card.string("site").takeIf { it.isNotBlank() }?.let {
                    Text(it, fontSize = 13.sp, color = quiet, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
            }
        }
        // In a strip and letters of its own, which nothing in the card can look like. Its end says whose server it is, so only
        // its beginning is ever cut.
        if (cardAddress(card).isNotEmpty()) Row(Modifier.fillMaxWidth().background(ink.copy(alpha = .08f)).padding(horizontal = 10.dp, vertical = 7.dp),
            Arrangement.spacedBy(6.dp), Alignment.CenterVertically) {
            Icon(painterResource(R.drawable.msg_link), "Leads to", Modifier.size(16.dp), tint = ink)
            Text(card.string("host"), fontSize = 13.sp, fontWeight = FontWeight.Medium, fontFamily = FontFamily.Monospace,
                softWrap = false, maxLines = 1, overflow = TextOverflow.StartEllipsis, style = TextStyle(textDirection = TextDirection.Ltr))
        }
        card.string("note").takeIf { it.isNotBlank() }?.let {
            Text(it, Modifier.padding(horizontal = 10.dp, vertical = 6.dp), fontSize = 13.sp, color = quiet)
        }
        if (tap != null) {
            val second = when {
                open != null -> open.string("label") to CardTap.APP
                main == CardTap.ASK -> askAction(item)!!.string("label") to CardTap.ASK
                else -> null
            }
            if (second != null) Text(second.first, Modifier.fillMaxWidth().clickable { tap(second.second) }.padding(horizontal = 10.dp, vertical = 10.dp),
                fontWeight = FontWeight.SemiBold, fontSize = 15.sp)
        }
    }
}

// The browser and nothing else, also where another app offers to open addresses of that server.
private fun openInBrowser(context: Context, address: String) {
    context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(address)).addCategory(Intent.CATEGORY_BROWSABLE)
        .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK).apply {
            selector = Intent(Intent.ACTION_VIEW, Uri.fromParts("https", "", null)).addCategory(Intent.CATEGORY_BROWSABLE)
        })
}

/** Another program, asked for by a card. [name] is what the phone calls it, null where the phone didn't say. */
private class OtherApp(val intent: Intent, val name: String?, val label: String, val failed: String, val remembered: String)

private val neverOpened = setOf("http", "https", "file", "content", "intent", "javascript", "data", "about", "szchat", "szfriends")

// Only what the phone itself finds for the address. The card never says which program.
private fun otherApp(context: Context, chat: String, open: JSONObject): OtherApp? {
    val address = Uri.parse(open.string("url"))
    val scheme = address.scheme?.lowercase().orEmpty()
    if (scheme.isEmpty() || scheme in neverOpened) return null
    val intent = Intent(Intent.ACTION_VIEW, address).addCategory(Intent.CATEGORY_BROWSABLE).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
    val programs = context.packageManager.queryIntentActivities(intent, PackageManager.MATCH_DEFAULT_ONLY)
        .map { it.activityInfo }.distinctBy { it.packageName }
    if (programs.any { it.packageName == context.packageName }) return null
    val only = programs.singleOrNull()
    // So that the program that opens is the one that was named.
    if (only != null) intent.setPackage(only.packageName)
    val source = chat.removePrefix("app:").substringBefore(':')
    return OtherApp(intent, only?.applicationInfo?.loadLabel(context.packageManager)?.toString()?.trim()?.ifEmpty { null },
        open.string("label"), open.string("failed").ifBlank { "Nothing on this phone can open this." }, "$source|${only?.packageName ?: scheme}")
}

private data class LinkFailure(val itemId: String, val message: String)

/** What the cards of one chat do when they are tapped, with the question before another program opens. */
@Composable
internal fun rememberCardTaps(chat: String, owner: String, rows: List<JSONObject>,
                              linkReady: () -> Unit, report: (String?) -> Unit): Pair<(JSONObject, CardTap) -> Unit, String?> {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val allowed = remember { context.getSharedPreferences("cards", Context.MODE_PRIVATE) }
    var asking by remember(chat) { mutableStateOf<OtherApp?>(null) }
    var linkFailure by remember(chat, owner) { mutableStateOf<LinkFailure?>(null) }
    val lastTap = remember(chat, owner) { arrayOfNulls<Any>(1) }
    val latestRows by rememberUpdatedState(rows)
    val failure = linkFailure
    val hasAddress = remember(rows, failure?.itemId) {
        failure?.let { failed ->
            rows.firstOrNull { it.string("item_id") == failed.itemId }?.let(::sharedCard)?.let(::cardAddress)?.isNotEmpty()
        } == true
    }
    if (hasAddress) SideEffect { if (linkFailure == failure) linkFailure = null }
    fun start(app: OtherApp) {
        try { context.startActivity(app.intent) }
        catch (_: ActivityNotFoundException) { report(app.failed) }
        catch (_: SecurityException) { report(app.failed) }
    }
    asking?.let { app ->
        AlertDialog(onDismissRequest = { asking = null },
            title = { Text(if (app.name != null) "Open ${app.name}?" else app.label + "?") },
            dismissButton = { TextButton({ asking = null }) { Text("Cancel") } },
            confirmButton = { TextButton({
                asking = null
                allowed.edit().putBoolean(app.remembered, true).apply()
                start(app)
            }) { Text("Open") } })
    }
    val tapped: (JSONObject, CardTap) -> Unit = { item, tap ->
        report(null)
        lastTap[0] = null
        linkFailure = null
        val card = sharedCard(item)
        val open = card?.let(::opens)
        when {
            card == null -> Unit
            tap == CardTap.BROWSER -> try { openInBrowser(context, cardAddress(card)) }
                catch (_: ActivityNotFoundException) { report("No browser on this phone can open this link.") }
            tap == CardTap.APP && open != null -> {
                val app = otherApp(context, chat, open)
                if (app == null) report(open.string("failed").ifBlank { "Nothing on this phone can open this." })
                else if (allowed.getBoolean(app.remembered, false)) start(app)
                else asking = app
            }
            // The answer comes as a change of the message. The person taps again then.
            tap == CardTap.ASK -> {
                val itemId = item.string("item_id")
                val current = latestRows.firstOrNull { it.string("item_id") == itemId }?.let(::sharedCard)
                if (current != null && cardAddress(current).isNotEmpty()) {
                    linkReady()
                } else {
                    val request = Any()
                    lastTap[0] = request
                    fun failed(message: String) {
                        if (lastTap[0] === request) linkFailure = LinkFailure(itemId, message)
                    }
                    scope.launch {
                        try { FriendsHost.call("resolve_card", JSONObject().put("conversation_id", chat).put("item_id", itemId)) }
                        catch (_: TimeoutCancellationException) { failed("Couldn’t get the link. Try again.") }
                        catch (cancel: CancellationException) { throw cancel }
                        catch (e: Exception) {
                            failed(when ((e as? FriendsException)?.code) {
                                "stale" -> "The message changed. Check the card again."
                                "unavailable" -> "There is no link for this."
                                else -> "Couldn’t get the link. Try again."
                            })
                        }
                    }
                }
            }
        }
    }
    return tapped to failure?.message?.takeUnless { hasAddress }
}
