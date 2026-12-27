package org.telegram.friends

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextAlign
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
    if (closed(translate)) return emptyList()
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
    if (Translation.single && (Translation.chosen || Translation.free) && translate != null && !closed(translate) && items.isNotEmpty() && items.size <= 40)
        TelegramButton(R.drawable.msg_translate, "Translate") { Translation.message(chat, items); done() }
}

/** The chat is translated, or shows what its app itself has translated. */
internal fun shownTranslated(translate: JSONObject?) = translate?.optBoolean("on") == true || translate?.optBoolean("given") == true

/** Its app left some messages untranslated, and the chat isn't on, so that nobody else translates them. */
internal fun someLeft(translate: JSONObject?) = translate?.optBoolean("on") != true && translate?.optBoolean("rest") == true && (Translation.chosen || Translation.free)

internal fun translateOffered(translate: JSONObject?) =
    Translation.single && (own(translate) || translate?.string("language").orEmpty().isNotEmpty()) && translate?.optBoolean("hidden") == true

/** What the button for the whole chat says. */
internal fun translateWord(translate: JSONObject?) = if (shownTranslated(translate)) "Show original messages"
    else if (closed(translate)) "Show translated messages" else "Translate this chat"

/** And does. */
internal fun switchTranslation(chat: String, translate: JSONObject?) {
    if (shownTranslated(translate)) Translation.turn(chat, false)
    // They are there already, from its app.
    else if (closed(translate)) Translation.turn(chat, true)
    else Translation.start(chat)
}

/** In the header of a chat in another language whose bar was hidden. */
@Composable
internal fun TranslateButton(chat: String, translate: JSONObject?) {
    if (translate == null || !translateOffered(translate)) return
    if (someLeft(translate)) TelegramButton(R.drawable.msg_translate, "Translate the rest") { Translation.start(chat, rest = true) }
    else TelegramButton(R.drawable.msg_translate, translateWord(translate)) { switchTranslation(chat, translate) }
}

/** The slim bar at the top of a chat in another language. */
@Composable
internal fun TranslateBar(chat: String, translate: JSONObject?) {
    if (closed(translate)) return OwnTranslationBar(chat, translate)
    val language = translate?.string("language").orEmpty()
    if (!Translation.single || translate == null || language.isEmpty() || translate.optBoolean("hidden") || Translation.state == null) return
    val on = shownTranslated(translate)
    // Without a key and without our server there is nobody to ask.
    if (!on && !Translation.chosen && !Translation.free) return
    val colors = MaterialTheme.colorScheme
    var app by remember(chat) { mutableStateOf<PluginApp?>(null) }
    LaunchedEffect(chat) {
        try { app = Translation.appOf(chat) }
        catch (cancel: CancellationException) { throw cancel }
        catch (_: Exception) { /* The menu is shorter. */ }
    }
    var menu by remember(chat) { mutableStateOf(false) }
    var other by remember(chat) { mutableStateOf(false) }
    Row(Modifier.fillMaxWidth().padding(start = Sizes.capsuleGap, end = Sizes.capsuleGap, bottom = 4.dp).floating(RoundedCornerShape(20.dp), Tones.topPanel.now)
        .heightIn(min = 40.dp).padding(start = 14.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
        val left = someLeft(translate)
        Row(Modifier.weight(1f).clickable(role = Role.Button) {
            if (left) Translation.start(chat, rest = true) else if (on) Translation.turn(chat, false) else Translation.start(chat)
        }.heightIn(min = 40.dp), Arrangement.spacedBy(10.dp), Alignment.CenterVertically) {
            Icon(painterResource(R.drawable.msg_translate), null, Modifier.size(20.dp), tint = colors.primary)
            Text(if (left) "Translate the rest" else if (on) "Show original messages" else "Translate to ${languageName(toLanguage())}", color = colors.primary,
                fontSize = 15.sp, maxLines = if (left) 2 else 1, overflow = TextOverflow.Ellipsis)
        }
        if (left) Box(Modifier.clickable(role = Role.Button, onClickLabel = "Show original messages") { Translation.turn(chat, false) }
            .heightIn(min = 40.dp).padding(horizontal = 10.dp), Alignment.Center) {
            Text("Show original", color = colors.primary, fontSize = 15.sp, maxLines = 1)
        }
        Box {
            IconButton({ menu = true }, Modifier.size(40.dp)) {
                Icon(painterResource(R.drawable.ic_ab_other), "Translation options", Modifier.size(22.dp), tint = colors.onSurfaceVariant)
            }
            DropdownMenu(menu, { menu = false }) {
                app?.let {
                    if (Translation.all(it.id)) DropdownMenuItem({ Text("Stop translating all ${it.name} chats") }, { menu = false; Translation.app(it.id, false) })
                    else DropdownMenuItem({ Text("Translate all ${it.name} chats") }, { menu = false; Translation.start(chat, every = true) })
                }
                if (!on) DropdownMenuItem({ Text("Translate from the next message on") }, { menu = false; Translation.next(chat) })
                DropdownMenuItem({ Text("Translate to another language") }, { menu = false; other = true })
                DropdownMenuItem({ Text("Don’t translate ${shortName(language)}") }, { menu = false; Translation.never(language) })
                DropdownMenuItem({ Text("Hide this bar in this chat") }, { menu = false; Translation.hide(chat) })
            }
        }
    }
    if (other) Languages("Translate to", Translation.state?.strings("languages").orEmpty(), setOf(toLanguage()), many = false, { other = false }) { chosen ->
        other = false
        chosen.firstOrNull()?.let(Translation::to)
    }
}

/** The same where only its app translates: what it did is shown, or not. */
@Composable
private fun OwnTranslationBar(chat: String, translate: JSONObject?) {
    // What was asked for before goes with the rest.
    LaunchedEffect(chat) { Translation.leave(chat) }
    if (!Translation.single || !own(translate) || translate?.optBoolean("hidden") == true) return
    val colors = MaterialTheme.colorScheme
    Row(Modifier.fillMaxWidth().padding(start = Sizes.capsuleGap, end = Sizes.capsuleGap, bottom = 4.dp).floating(RoundedCornerShape(20.dp), Tones.topPanel.now)
        .heightIn(min = 40.dp).padding(start = 14.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
        Row(Modifier.weight(1f).clickable(role = Role.Button) { switchTranslation(chat, translate) }.heightIn(min = 40.dp),
            Arrangement.spacedBy(10.dp), Alignment.CenterVertically) {
            Icon(painterResource(R.drawable.msg_translate), null, Modifier.size(20.dp), tint = colors.primary)
            Text(translateWord(translate), color = colors.primary, fontSize = 15.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        if (translate?.optBoolean("hides") == true) IconButton({ Translation.hide(chat) }, Modifier.size(40.dp)) {
            Icon(painterResource(R.drawable.miniplayer_close), "Hide this bar in this chat", Modifier.size(22.dp), tint = colors.onSurfaceVariant)
        }
    }
}

/** Once for each linked app: all its chats, or only this one. A tap on the answer translates. */
@Composable
private fun AllOrThis(ask: Translation.Question) {
    var engine by remember(ask) { mutableStateOf(ask.engine) }
    AlertDialog(onDismissRequest = Translation::dismiss, title = { Text("Translate to ${languageName(toLanguage())}") }, text = {
        Column(Modifier.verticalScroll(rememberScrollState())) {
            if (!ask.told) {
                if (ask.ways.size > 1) for (way in ask.ways) Row(Modifier.fillMaxWidth().selectable(engine == way, role = Role.RadioButton) { engine = way }
                    .padding(vertical = 6.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
                    RadioButton(engine == way, onClick = null)
                    Column(Modifier.weight(1f)) {
                        Text(if (way == "relay") "Free" else "OpenRouter, with your key", fontSize = 16.sp)
                        Text(whoGets(way), fontSize = 13.sp, lineHeight = 18.sp, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                } else Text(whoGets(engine), fontSize = 14.sp, lineHeight = 19.sp)
                Spacer(Modifier.height(12.dp))
                if (engine != ask.engine) {
                    Text("Your other translated chats change to it too.", fontSize = 14.sp, lineHeight = 19.sp)
                    Spacer(Modifier.height(12.dp))
                }
            }
            Text("New messages arrive translated, older ones when you scroll to them.", fontSize = 14.sp, lineHeight = 19.sp)
            Spacer(Modifier.height(16.dp))
            Button({ Translation.settle(engine, true) }, Modifier.fillMaxWidth()) { Text("All ${ask.app.name} chats", textAlign = TextAlign.Center) }
            OutlinedButton({ Translation.settle(engine, false) }, Modifier.fillMaxWidth().padding(top = 4.dp)) { Text("Only this chat") }
        }
    }, confirmButton = { TextButton(Translation::dismiss) { Text("Cancel") } })
}

private fun whoGets(engine: String) = if (engine == "relay") "What others write goes to our server, which translates it and doesn’t keep it."
    else "What others write goes to OpenRouter and the company behind the model. Your key pays for it."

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
    Translation.question?.let { AllOrThis(it) }
    if (Translation.asks != null) SendToUs({ Translation.answer(false) }, { Translation.answer(true) })
    LaunchedEffect(Translation.notice) {
        Translation.notice?.let { android.widget.Toast.makeText(context, it, if (it.length > 40) android.widget.Toast.LENGTH_LONG else android.widget.Toast.LENGTH_SHORT).show(); Translation.told() }
    }
}
