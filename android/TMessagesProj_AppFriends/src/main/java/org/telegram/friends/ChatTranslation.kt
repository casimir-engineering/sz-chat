package org.telegram.friends

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import org.json.JSONObject

private fun shortName(language: String) = if (language.startsWith("zh")) "Chinese" else languageName(language)
private fun toLanguage() = Translation.state?.string("to").orEmpty().ifEmpty { "en" }

/** Whether a chat can be turned on: not while translation is off. */
internal fun canTranslateChats() = !Translation.single || Translation.state?.optBoolean("on") == true

/** For the menu of one message. */
internal fun translateChoices(chat: String, item: JSONObject, translate: JSONObject?): List<MenuChoice> {
    if (!Translation.single) return tooLongToTranslate(item, translate)
    if (translate == null || !(Translation.chosen || Translation.free) || !hasWords(item) || item.optJSONObject("translation")?.string("state") in setOf("ready", "waiting")) return emptyList()
    val words = copyText(item)
    return if (words.codePointCount(0, words.length) > 8000) listOf(MenuChoice("Too long to translate", R.drawable.msg_translate, null))
        else listOf(MenuChoice("Translate", R.drawable.msg_translate) { Translation.message(chat, listOf(item.string("item_id"))) })
}

private fun hasWords(item: JSONObject) = !unfinished(item) && copyText(item).any(Char::isLetter)

/** Beside Copy and Forward, for the messages that were picked. */
@Composable
internal fun TranslateChosen(chat: String, chosen: List<JSONObject>, translate: JSONObject?, done: () -> Unit) {
    val items = chosen.filter(::hasWords).map { it.string("item_id") }
    if (Translation.single && (Translation.chosen || Translation.free) && translate != null && items.isNotEmpty() && items.size <= 40)
        TelegramButton(R.drawable.msg_translate, "Translate") { Translation.message(chat, items); done() }
}

internal fun translateOffered(translate: JSONObject?) =
    Translation.single && translate?.string("language").orEmpty().isNotEmpty() && translate?.optBoolean("hidden") == true

/** In the header of a chat in another language whose bar was hidden. */
@Composable
internal fun TranslateButton(chat: String, translate: JSONObject?) {
    if (translate == null || !translateOffered(translate)) return
    var how by remember(chat) { mutableStateOf(false) }
    val on = translate.optBoolean("on")
    TelegramButton(R.drawable.msg_translate, if (on) "Show original messages" else "Translate this chat") {
        if (on) Translation.turn(chat, false) else how = true
    }
    if (how) TranslateHow(chat) { how = false }
}

/** The slim bar at the top of a chat in another language. */
@Composable
internal fun TranslateBar(chat: String, translate: JSONObject?) {
    val language = translate?.string("language").orEmpty()
    if (!Translation.single || translate == null || language.isEmpty() || translate.optBoolean("hidden") || Translation.state == null) return
    val on = translate.optBoolean("on")
    val colors = MaterialTheme.colorScheme
    var how by remember(chat) { mutableStateOf(false) }
    var menu by remember(chat) { mutableStateOf(false) }
    var other by remember(chat) { mutableStateOf(false) }
    Row(Modifier.fillMaxWidth().padding(start = Sizes.capsuleGap, end = Sizes.capsuleGap, bottom = 4.dp).floating(RoundedCornerShape(20.dp), Tones.topPanel.now)
        .heightIn(min = 40.dp).padding(start = 14.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
        Row(Modifier.weight(1f).clickable(role = Role.Button) { if (on) Translation.turn(chat, false) else how = true }.heightIn(min = 40.dp),
            Arrangement.spacedBy(10.dp), Alignment.CenterVertically) {
            Icon(painterResource(R.drawable.msg_translate), null, Modifier.size(20.dp), tint = colors.primary)
            Text(if (on) "Show original messages" else "Translate to ${languageName(toLanguage())}", color = colors.primary, fontSize = 15.sp,
                maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        Box {
            IconButton({ menu = true }, Modifier.size(40.dp)) {
                Icon(painterResource(R.drawable.ic_ab_other), "Translation options", Modifier.size(22.dp), tint = colors.onSurfaceVariant)
            }
            DropdownMenu(menu, { menu = false }) {
                DropdownMenuItem({ Text("Translate to another language") }, { menu = false; other = true })
                DropdownMenuItem({ Text("Never translate ${shortName(language)}") }, { menu = false; Translation.never(language) })
                DropdownMenuItem({ Text("Hide this bar in this chat") }, { menu = false; Translation.hide(chat) })
            }
        }
    }
    if (how) TranslateHow(chat) { how = false }
    if (other) Languages("Translate to", Translation.state?.strings("languages").orEmpty(), setOf(toLanguage()), many = false, { other = false }) { chosen ->
        other = false
        chosen.firstOrNull()?.let(Translation::to)
    }
}

/** Every message, or only those still to come. */
@Composable
internal fun TranslateHow(chat: String, close: () -> Unit) {
    var next by remember { mutableStateOf(false) }
    AlertDialog(onDismissRequest = close, title = { Text("Translate to ${languageName(toLanguage())}") }, text = {
        Column {
            for (choice in listOf(false, true)) Row(Modifier.fillMaxWidth().selectable(next == choice, role = Role.RadioButton) { next = choice }
                .heightIn(min = 48.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
                RadioButton(next == choice, onClick = null)
                Text(if (choice) "From the next message on" else "All messages", fontSize = 16.sp)
            }
            Text(if (Translation.state?.string("engine") == "relay") "Messages others write here will be sent to our server, which translates them and doesn’t keep them."
                else "Messages others write here will go to OpenRouter and the company behind the model.",
                Modifier.padding(top = 8.dp), fontSize = 14.sp, lineHeight = 19.sp)
        }
    }, dismissButton = { TextButton(close) { Text("Cancel") } },
        confirmButton = { TextButton({ close(); Translation.turn(chat, true, next) }) { Text("Translate") } })
}

/** Loads what was chosen in Settings, and tells the person what a tap on “Translate” found. Once for the whole app. */
@Composable
internal fun TranslationNotices() {
    val context = LocalContext.current
    val ready by FriendsHost.ready.collectAsState()
    LaunchedEffect(ready, Translation.state == null) {
        if (ready && Translation.single && Translation.state == null) try { Translation.load() }
        catch (cancel: CancellationException) { throw cancel }
        catch (_: Exception) { /* Settings load it again. */ }
    }
    if (Translation.asks != null) SendToUs({ Translation.answer(false) }, { Translation.answer(true) })
    LaunchedEffect(Translation.notice) {
        Translation.notice?.let { android.widget.Toast.makeText(context, it, android.widget.Toast.LENGTH_SHORT).show(); Translation.told() }
    }
}
