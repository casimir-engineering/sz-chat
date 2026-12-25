package org.telegram.friends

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
}

/**
 * Where a folder or a group gets another picture. [save] gets it as the library takes pictures, or null to take it away.
 * Nothing is changed before the person chooses to use what they see.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun PictureSheet(name: String, own: Boolean, close: () -> Unit, save: suspend (JSONObject?) -> Unit, picture: @Composable (Dp) -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val maker = remember { Maker(name, scope) }
    val finder = remember { Finder(context.applicationContext, scope) }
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
    val held by rememberUpdatedState(making && (maker.busy || maker.made != null || finder.paying || finder.cleaned != null) || busy)
    val sheet = rememberModalBottomSheetState(skipPartiallyExpanded = true, confirmValueChange = { it != SheetValue.Hidden || !held })
    ModalBottomSheet(onDismissRequest = { if (!held) close() }, sheetState = sheet, containerColor = MaterialTheme.colorScheme.surface,
        properties = ModalBottomSheetProperties(shouldDismissOnBackPress = false)) {
        BackHandler { if (busy) Unit else if (maker.busy) maker.stop() else if (finder.paying) finder.stop() else if (finder.picked != null) finder.back() else if (making) making = false else close() }
        val problem: @Composable () -> Unit = {
            if (failed) Text("Couldn’t change the picture. Try again.", Modifier.padding(horizontal = 20.dp, vertical = 6.dp)
                .semantics { liveRegion = LiveRegionMode.Polite }, color = MaterialTheme.colorScheme.error)
        }
        fun use(image: android.graphics.Bitmap, crop: android.graphics.Rect) =
            use { withContext(Dispatchers.Default) { JSONObject().put("kind", "image").put("data_base64", profileJpeg(image, crop)) } }
        finder.whole?.let { image -> PhotoCrop(image, false, { finder.whole = null }, finder::crop) }
        if (finder.picked != null) PickedStep(finder, busy, problem, ::use)
        else if (making) GenerateStep(maker, finder, busy, { making = false }, problem) { use(it.image, it.crop) } else Column(Modifier.fillMaxWidth()) {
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
internal fun PictureChoice(name: String, chosen: JSONObject?, own: Boolean, enabled: Boolean, choose: (JSONObject?) -> Unit, original: @Composable (Dp) -> Unit) {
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
    if (changing) PictureSheet(name.trim(), own, { changing = false }, { choose(it) }, picture)
}

@Composable
private fun IconFace(icon: PictureIcon, color: Color, size: Dp, modifier: Modifier = Modifier) {
    Box(modifier.size(size).background(color, CircleShape), Alignment.Center) {
        Icon(painterResource(icon.drawing), null, Modifier.size(size * ICON_SHARE), tint = Color.White)
    }
}

@Composable
private fun SheetRow(icon: Int, label: String, enabled: Boolean, act: () -> Unit) {
    Row(Modifier.fillMaxWidth().clickable(enabled, role = Role.Button, onClick = act).heightIn(min = 50.dp).padding(horizontal = 6.dp),
        verticalAlignment = Alignment.CenterVertically) {
        Icon(painterResource(icon), null, Modifier.size(24.dp), tint = MaterialTheme.colorScheme.primary)
        Text(label, Modifier.padding(start = 16.dp), fontSize = 16.sp)
    }
}

@Composable
private fun GenerateStep(maker: Maker, finder: Finder, saving: Boolean, back: () -> Unit, notSaved: @Composable () -> Unit, use: (MadePicture) -> Unit) {
    val context = LocalContext.current
    val focus = LocalFocusManager.current
    val colors = MaterialTheme.colorScheme
    val key = Translation.secret
    var picking by remember { mutableStateOf(false) }
    var asking by remember { mutableStateOf(false) }
    var choice by remember { mutableIntStateOf(0) }
    val list = PictureModels.list
    val model = remember(list, choice) { PictureModels.chosen(context) }
    val option = list?.firstOrNull { it.id == model }
    LaunchedEffect(Unit) {
        try { PictureModels.load() }
        catch (cancel: CancellationException) { throw cancel }
        catch (_: Exception) { /* The model's own name is enough here. The list says so itself when it can't be loaded. */ }
    }
    fun make() {
        focus.clearFocus()
        if (key.isEmpty()) asking = true else maker.start(key, model)
    }
    val place = rememberScrollState()
    LaunchedEffect(maker.busy) { if (maker.busy) place.animateScrollTo(0) }
    Column(Modifier.fillMaxWidth().imePadding()) {
        Row(Modifier.fillMaxWidth().padding(horizontal = 6.dp), verticalAlignment = Alignment.CenterVertically) {
            TelegramButton(R.drawable.msg_arrow_back, "Back", enabled = !maker.busy && !saving, onClick = back)
            Text("Find or generate a picture", Modifier.padding(start = 4.dp), fontSize = 20.sp, fontWeight = FontWeight.SemiBold)
        }
        Column(Modifier.weight(1f, fill = false).verticalScroll(place).padding(horizontal = 20.dp)) {
            val made = maker.made
            if (made != null || maker.busy) Box(Modifier.align(Alignment.CenterHorizontally).padding(vertical = 10.dp).size(180.dp).clip(CircleShape)
                .background(colors.surfaceContainerHighest), Alignment.Center) {
                if (made != null) Image(remember(made) { made.image.asImageBitmap() }, "The generated picture",
                    Modifier.fillMaxSize(), contentScale = ContentScale.Crop, alpha = if (maker.busy) .35f else 1f)
                if (maker.busy) CircularProgressIndicator()
            }
            if (maker.busy) Text("This can take a minute or two.", Modifier.align(Alignment.CenterHorizontally), color = colors.onSurfaceVariant, fontSize = 14.sp)
            else if (made != null && made.cost.isNotEmpty()) Text("This picture cost ${made.cost}.", Modifier.align(Alignment.CenterHorizontally),
                color = colors.onSurfaceVariant, fontSize = 14.sp)
            OutlinedTextField(maker.words, { maker.words = it.takeCodePoints(400) }, Modifier.fillMaxWidth().padding(top = 8.dp),
                enabled = !maker.busy && !saving, label = { Text("Describe the picture") }, maxLines = 4)
            Text((if (key.isEmpty()) "“Find” sends these words to Bing and Openverse." else "“Find” sends these words to Bing, Openverse and OpenRouter.") +
                " “Generate” sends them to OpenRouter and the company behind the model. We ask those two not to keep them.",
                Modifier.padding(top = 6.dp), fontSize = 13.sp, lineHeight = 17.sp, color = colors.onSurfaceVariant)
            PictureModelRow(option, model, !maker.busy && !saving) { picking = true }
            maker.problem?.let { problem ->
                Text(problem.reason, Modifier.padding(top = 4.dp).semantics { liveRegion = LiveRegionMode.Polite }, color = colors.error)
                if (problem.code == 401) TextButton({ asking = true }) { Text("Enter another key") }
            }
            if (maker.stopped && !maker.busy) Text("Stopped. OpenRouter may still charge for it.", Modifier.padding(top = 4.dp), color = colors.onSurfaceVariant)
            // Below what belongs to "Generate", whose price and problems must not be out of sight.
            FoundPictures(finder, !maker.busy && !saving)
        }
        notSaved()
        Row(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 12.dp), Arrangement.spacedBy(10.dp, Alignment.End), Alignment.CenterVertically) {
            val ready = maker.words.isNotBlank() && !saving
            val made = maker.made
            if (!maker.busy) OutlinedButton({ focus.clearFocus(); finder.search(maker.words, key) }, enabled = ready && !finder.busy) { Text("Find") }
            when {
                maker.busy -> OutlinedButton(maker::stop) { Text("Stop") }
                made == null -> Button(::make, enabled = ready) { Text("Generate") }
                else -> {
                    OutlinedButton(::make, enabled = ready) { Text("Try again") }
                    Button({ use(made) }, enabled = !saving) { Text("Use") }
                }
            }
        }
    }
    if (picking) ModelPicker(model, { picking = false }, typed = false, models = PictureModels) {
        PictureModels.choose(context, it)
        choice++
        picking = false
    }
    if (asking) AskKey({ asking = false }) { maker.start(Translation.secret, model) }
}

/** The model that makes or cleans up a picture, and its price. */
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
