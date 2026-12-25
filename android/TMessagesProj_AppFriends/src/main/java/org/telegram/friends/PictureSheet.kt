package org.telegram.friends

import android.graphics.Bitmap
import android.graphics.Rect
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.grid.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject

private class Maker(name: String, private val scope: CoroutineScope) {
    var words by mutableStateOf(name.takeCodePoints(80))
    var made by mutableStateOf<MadePicture?>(null)
        private set
    var problem by mutableStateOf<ModelFailure?>(null)
        private set
    var stopped by mutableStateOf(false)
        private set
    private var job by mutableStateOf<Job?>(null)
    val busy get() = job != null

    fun start(key: String, model: String) {
        if (busy) return
        problem = null
        stopped = false
        job = scope.launch {
            try { made = makePicture(key, model, words.trim()) }
            catch (cancel: CancellationException) { throw cancel }
            catch (failure: ModelFailure) { problem = failure }
            catch (_: Exception) { problem = ModelFailure("The model didn’t answer. Try again or choose another one.") }
            finally { job = null }
        }
    }

    fun stop() { job?.cancel(); stopped = true }
    /** The other way is tried now. */
    fun quiet() { problem = null; stopped = false }
}

/**
 * Where a folder or a group gets another picture, for [place]. [save] gets it as the library takes pictures, or null to take it away.
 * Nothing is changed before the person chooses to use what they see.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun PictureSheet(place: PictureUse, own: Boolean, close: () -> Unit, save: suspend (JSONObject?) -> Unit, picture: @Composable (Dp) -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val maker = remember { Maker(place.name, scope) }
    val finder = remember { Finder(context.applicationContext, place, scope) }
    var making by remember { mutableStateOf(false) }
    var icon by remember { mutableStateOf<PictureIcon?>(null) }
    var color by remember { mutableStateOf(pictureColors.first()) }
    var busy by remember { mutableStateOf(false) }
    var failed by remember { mutableStateOf(false) }
    val choosePhoto = rememberPicturePicker { save(it); close() }
    fun use(prepare: suspend () -> JSONObject?) {
        if (busy) return
        busy = true
        failed = false
        scope.launch {
            try { save(prepare()); close() }
            catch (_: TimeoutCancellationException) { failed = true }
            catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { failed = true }
            finally { busy = false }
        }
    }
    // A picture that is being made, or was just paid for, isn't lost by a careless swipe.
    val held by rememberUpdatedState(making && (maker.busy || maker.made != null || finder.busy || finder.shown != null) || busy)
    val sheet = rememberModalBottomSheetState(skipPartiallyExpanded = true, confirmValueChange = { it != SheetValue.Hidden || !held })
    ModalBottomSheet(onDismissRequest = { if (!held) close() }, sheetState = sheet, containerColor = MaterialTheme.colorScheme.surface,
        properties = ModalBottomSheetProperties(shouldDismissOnBackPress = false)) {
        BackHandler { if (busy) Unit else if (maker.busy) maker.stop() else if (finder.busy) finder.stop() else if (making) making = false else close() }
        val problem: @Composable () -> Unit = {
            if (failed) Text("Couldn’t change the picture. Try again.", Modifier.padding(horizontal = 20.dp, vertical = 6.dp)
                .semantics { liveRegion = LiveRegionMode.Polite }, color = MaterialTheme.colorScheme.error)
        }
        fun use(image: Bitmap, crop: Rect) =
            use { withContext(Dispatchers.Default) { JSONObject().put("kind", "image").put("data_base64", profileJpeg(image, crop)) } }
        if (making) GenerateStep(place, maker, finder, busy, { making = false }, problem, ::use) else Column(Modifier.fillMaxWidth()) {
            Row(Modifier.fillMaxWidth().padding(horizontal = 20.dp), verticalAlignment = Alignment.CenterVertically) {
                val chosen = icon
                if (chosen == null) picture(72.dp) else IconFace(chosen, color.color, 72.dp)
                Text("Change picture", Modifier.weight(1f).padding(horizontal = 14.dp), fontSize = 20.sp, fontWeight = FontWeight.SemiBold)
                if (chosen != null) Button({ use { withContext(Dispatchers.Default) { iconPicture(context, chosen, color) } } }, enabled = !busy) { Text("Use") }
            }
            problem()
            LazyVerticalGrid(GridCells.Adaptive(52.dp), Modifier.weight(1f, fill = false).padding(top = 8.dp),
                contentPadding = PaddingValues(start = 14.dp, end = 14.dp, bottom = 20.dp)) {
                item(span = { GridItemSpan(maxLineSpan) }) {
                    Column {
                        SheetRow(R.drawable.msg_gallery, "Choose photo", !busy, choosePhoto)
                        SheetRow(R.drawable.msg_palette, "Find or generate a picture", !busy) { failed = false; making = true }
                        if (own) SheetRow(R.drawable.msg_delete, "Remove picture", !busy) { use { null } }
                        Text("Icons", Modifier.padding(start = 6.dp, top = 10.dp), color = MaterialTheme.colorScheme.primary, fontWeight = FontWeight.Medium)
                        Row(Modifier.fillMaxWidth(), Arrangement.SpaceBetween) {
                            for (choice in pictureColors) Box(Modifier.weight(1f, fill = false).size(48.dp)
                                .selectable(choice == color, !busy, Role.RadioButton) { color = choice }
                                .semantics { contentDescription = choice.name }, Alignment.Center) {
                                Box(Modifier.size(30.dp).background(choice.color, CircleShape), Alignment.Center) {
                                    if (choice == color) Icon(painterResource(R.drawable.msg_check_s), null, Modifier.size(20.dp), tint = Color.White)
                                }
                            }
                        }
                    }
                }
                items(pictureIcons, key = { it.name }) { choice ->
                    Box(Modifier.height(54.dp).selectable(choice == icon, !busy, Role.RadioButton) { icon = choice; failed = false }
                        .semantics { contentDescription = choice.name }, Alignment.Center) {
                        IconFace(choice, color.color, 46.dp, if (choice == icon) Modifier.border(2.dp, MaterialTheme.colorScheme.onSurface, CircleShape) else Modifier)
                    }
                }
            }
        }
    }
}

/** The round picture beside a name that isn't saved yet. What the person chooses is the page's to keep, and to save with the name. */
@Composable
internal fun PictureChoice(place: PictureUse, chosen: JSONObject?, own: Boolean, enabled: Boolean, choose: (JSONObject?) -> Unit, original: @Composable (Dp) -> Unit) {
    val focus = LocalFocusManager.current
    var changing by remember { mutableStateOf(false) }
    val picture: @Composable (Dp) -> Unit = { size ->
        val image = remember(chosen) {
            chosen?.string("data_base64")?.takeIf { it.isNotEmpty() }?.let { android.util.Base64.decode(it, android.util.Base64.DEFAULT) }
                ?.let { android.graphics.BitmapFactory.decodeByteArray(it, 0, it.size) }?.asImageBitmap()
        }
        if (image != null) Image(image, null, Modifier.size(size).clip(CircleShape), contentScale = ContentScale.Crop) else original(size)
    }
    PictureButton(enabled, { focus.clearFocus(); changing = true }) { picture(64.dp) }
    if (changing) PictureSheet(place, own, { changing = false }, { choose(it) }, picture)
}

@Composable
private fun IconFace(icon: PictureIcon, color: Color, size: Dp, modifier: Modifier = Modifier) {
    Box(modifier.size(size).background(color, CircleShape), Alignment.Center) {
        Icon(painterResource(icon.drawing), null, Modifier.size(size * ICON_SHARE), tint = Color.White)
    }
}

@Composable
internal fun SheetRow(icon: Int, label: String, enabled: Boolean, act: () -> Unit) {
    Row(Modifier.fillMaxWidth().clickable(enabled, role = Role.Button, onClick = act).heightIn(min = 50.dp).padding(horizontal = 6.dp),
        verticalAlignment = Alignment.CenterVertically) {
        Icon(painterResource(icon), null, Modifier.size(24.dp), tint = MaterialTheme.colorScheme.primary)
        Text(label, Modifier.padding(start = 16.dp), fontSize = 16.sp)
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun GenerateStep(place: PictureUse, maker: Maker, finder: Finder, saving: Boolean, back: () -> Unit, notSaved: @Composable () -> Unit, use: (Bitmap, Rect) -> Unit) {
    val context = LocalContext.current
    val focus = LocalFocusManager.current
    val colors = MaterialTheme.colorScheme
    val dark = LocalAppearance.current.dark
    val key = Translation.secret
    var picking by remember { mutableStateOf(false) }
    // What goes on once there is a key.
    var asking by remember { mutableStateOf<(() -> Unit)?>(null) }
    var choice by remember { mutableIntStateOf(0) }
    val list = PictureModels.list
    val model = remember(list, choice) { PictureModels.chosen(context) }
    val option = list?.firstOrNull { it.id == model }
    suspend fun load(act: suspend () -> Unit) {
        try { act() }
        catch (cancel: CancellationException) { throw cancel }
        catch (_: Exception) { /* The model's own name is enough here. The list says so itself when it can't be loaded. */ }
    }
    LaunchedEffect(Unit) { load(PictureModels::load) }
    LaunchedEffect(Unit) { load(finder::prepare) }
    fun find() {
        focus.clearFocus()
        maker.quiet()
        if (Translation.secret.isEmpty()) asking = ::find else finder.start(maker.words, Translation.secret, dark)
    }
    fun make() {
        focus.clearFocus()
        finder.quiet()
        if (Translation.secret.isEmpty()) asking = ::make else maker.start(Translation.secret, model)
    }
    val working = maker.busy || finder.busy
    val enabled = !working && !saving
    // One picture at a time: the last one that was found or made.
    val made = maker.made?.takeIf { maker.busy || !finder.busy && it.at > (finder.shown?.at ?: 0) }
    val found = finder.shown?.takeIf { made == null && !maker.busy }
    val image = remember(made, found) { (made?.image ?: found?.image)?.asImageBitmap() }
    val scroll = rememberScrollState()
    LaunchedEffect(working) { if (working) scroll.animateScrollTo(0) }
    Column(Modifier.fillMaxWidth().imePadding()) {
        Row(Modifier.fillMaxWidth().padding(horizontal = 6.dp), verticalAlignment = Alignment.CenterVertically) {
            TelegramButton(R.drawable.msg_arrow_back, "Back", enabled = enabled, onClick = back)
            Text("Find or generate a picture", Modifier.padding(start = 4.dp), fontSize = 20.sp, fontWeight = FontWeight.SemiBold)
        }
        Column(Modifier.weight(1f, fill = false).verticalScroll(scroll).padding(horizontal = 20.dp)) {
            val small = Modifier.align(Alignment.CenterHorizontally)
            if (image != null || working) Row(Modifier.fillMaxWidth().padding(vertical = 10.dp), Arrangement.spacedBy(24.dp, Alignment.CenterHorizontally), Alignment.CenterVertically) {
                Box(Modifier.size(180.dp).clip(CircleShape).background(colors.surfaceContainerHighest), Alignment.Center) {
                    if (image != null) Image(image, if (made != null) "The generated picture" else "The picture that was found",
                        Modifier.fillMaxSize(), contentScale = ContentScale.Crop, alpha = if (working) .35f else 1f)
                    if (working) CircularProgressIndicator()
                }
                // As it will look in the list.
                if (image != null) Image(image, null, Modifier.size(42.dp).clip(CircleShape), contentScale = ContentScale.Crop, alpha = if (working) .35f else 1f)
            }
            if (maker.busy) Text("This can take a minute or two.", small, color = colors.onSurfaceVariant, fontSize = 14.sp)
            else if (finder.busy) Text("Looking for a picture that fits…", small, color = colors.onSurfaceVariant, fontSize = 14.sp)
            else if (made != null && made.cost.isNotEmpty()) Text("This picture cost ${made.cost}.", small, color = colors.onSurfaceVariant, fontSize = 14.sp)
            else if (found != null) Text("From ${found.site}", small, color = colors.onSurfaceVariant, fontSize = 13.sp, textAlign = TextAlign.Center)
            for (problem in listOfNotNull(finder.problem.takeIf { !working }, maker.problem.takeIf { !working })) {
                Text(problem.reason, Modifier.padding(top = 4.dp).semantics { liveRegion = LiveRegionMode.Polite }, color = colors.error)
                if (problem.code == 401) TextButton({ asking = if (problem == finder.problem) ::find else ::make }) { Text("Enter another key") }
            }
            if (!working && finder.cost.isNotEmpty() && (found != null || finder.problem != null))
                Text("This search cost ${finder.cost}.", small, color = colors.onSurfaceVariant, fontSize = 13.sp)
            if ((maker.stopped || finder.stopped) && !working) Text("Stopped. OpenRouter may still charge for it.", Modifier.padding(top = 4.dp), color = colors.onSurfaceVariant)
            OutlinedTextField(maker.words, { maker.words = it.takeCodePoints(400) }, Modifier.fillMaxWidth().padding(top = 8.dp),
                enabled = enabled, label = { Text("Describe the picture") }, maxLines = 4)
            val eyes = Models.looking()
            val price = Models.lookPrice(eyes)?.let { if (it.startsWith("less")) ", usually for $it each time" else ", usually for about $it each time" }.orEmpty()
            val name = Models.list?.firstOrNull { it.id == eyes }?.name ?: eyes.substringAfter('/')
            Text(buildString {
                append("“Find” has $name choose a picture from the internet$price. OpenRouter and the company behind $name get your description")
                append(if (place.name.isEmpty()) ". " else " and the name of the ${place.what}. ")
                append("Bing and Openverse get only a few search words. The pictures are loaded from the websites they are on.\n\n“Generate” makes a new picture. OpenRouter and the company behind the model below get your description.\n\n")
                append("We ask OpenRouter and these companies not to keep any of it.")
            }, Modifier.padding(top = 6.dp), fontSize = 13.sp, lineHeight = 17.sp, color = colors.onSurfaceVariant)
            PictureModelRow(option, model, enabled) { picking = true }
        }
        notSaved()
        FlowRow(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 12.dp), Arrangement.spacedBy(10.dp, Alignment.End)) {
            if (working) OutlinedButton({ if (maker.busy) maker.stop() else finder.stop() }) { Text("Stop") }
            else {
                val described = maker.words.isNotBlank()
                OutlinedButton(::find, enabled = !saving && (described || place.name.isNotEmpty())) { Text(if (found != null && finder.same(maker.words)) "Another one" else "Find") }
                val again = if (made != null) "Try again" else "Generate"
                if (image == null) Button(::make, enabled = !saving && described) { Text(again) }
                else {
                    OutlinedButton(::make, enabled = !saving && described) { Text(again) }
                    Button({ if (made != null) use(made.image, made.crop) else if (found != null) use(found.image, Rect(0, 0, found.image.width, found.image.height)) }, enabled = !saving) { Text("Use") }
                }
            }
        }
    }
    if (picking) ModelPicker(model, { picking = false }, typed = false, models = PictureModels) {
        PictureModels.choose(context, it)
        choice++
        picking = false
    }
    asking?.let { go -> AskKey({ asking = null }) { go() } }
}

/** The model that makes a picture, and its price. */
@Composable
internal fun PictureModelRow(option: ModelOption?, model: String, enabled: Boolean, pick: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    Row(Modifier.fillMaxWidth().padding(top = 6.dp).clickable(enabled, "Choose a model", Role.Button, onClick = pick)
        .heightIn(min = 54.dp), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f)) {
            Text(option?.name?.asLabel() ?: model, fontSize = 16.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(option?.detail?.ifEmpty { null }?.asLabel() ?: "Model", fontSize = 13.sp, color = colors.onSurfaceVariant)
        }
        Text("Change", color = colors.primary, fontWeight = FontWeight.Medium)
    }
}
