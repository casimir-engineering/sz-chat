package org.telegram.friends

import androidx.core.content.edit
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.graphics.ColorFilter
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.ContextCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import coil3.imageLoader
import coil3.request.ImageRequest
import coil3.size.Scale
import coil3.svg.SvgDecoder
import kotlinx.coroutines.delay
import java.util.TimeZone
import kotlin.math.roundToInt

internal enum class DisplayMode(val title: String) { SYSTEM("System"), DAY("Day"), NIGHT("Night"), SUNSET("Sunset") }

internal class Appearance(context: Context) {
    private val prefs = context.getSharedPreferences("appearance", Context.MODE_PRIVATE)
    var mode by mutableStateOf(DisplayMode.entries.firstOrNull { it.name == prefs.getString("mode", null) } ?: DisplayMode.SYSTEM)
        private set
    var selected by mutableStateOf(prefs.getString("city", null)?.let { saved -> Sky.cities.find { it.name == saved } })
        private set
    var textSize by mutableIntStateOf(prefs.getInt("size", 16).coerceIn(12, 24))
        private set
    var radius by mutableIntStateOf(prefs.getInt("radius", Sizes.bubbleCorner.value.toInt()).coerceIn(4, 22))
        private set
    var pattern by mutableStateOf(prefs.getBoolean("pattern", true))
        private set
    val own = OwnBackground(context, prefs)
    var local by mutableStateOf(Sky.cityFor(TimeZone.getDefault()))
    var systemNight by mutableStateOf(false)
    var now by mutableLongStateOf(System.currentTimeMillis())
    val city get() = selected ?: local
    val sky by derivedStateOf {
        val moment = Sky.moment(now, city.lat, city.lon)
        Sky.colors(moment.t, moment.evening)
    }
    val dark get() = when (mode) {
        DisplayMode.SYSTEM -> systemNight
        DisplayMode.DAY -> false
        DisplayMode.NIGHT -> true
        DisplayMode.SUNSET -> sky.dark
    }
    fun switch(choice: DisplayMode) {
        now = System.currentTimeMillis()
        mode = choice
        prefs.edit { putString("mode", choice.name) }
    }
    fun choose(city: City?) {
        selected = city
        prefs.edit { putString("city", city?.name) }
    }
    fun resize(value: Int) {
        textSize = value.coerceIn(12, 24)
        prefs.edit { putInt("size", textSize) }
    }
    fun corners(value: Int) {
        radius = value.coerceIn(4, 22)
        prefs.edit { putInt("radius", radius) }
    }
    fun wallpaper(value: Boolean) {
        pattern = value
        prefs.edit { putBoolean("pattern", value) }
    }
}

internal val LocalAppearance = staticCompositionLocalOf<Appearance> { error("Missing SZ Chat theme") }

@Composable
internal fun rememberAppearance(): Appearance {
    val context = LocalContext.current.applicationContext
    val style = remember { Appearance(context) }
    style.systemNight = isSystemInDarkTheme()
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    var generation by remember { mutableIntStateOf(0) }
    DisposableEffect(context) {
        val receiver = object : BroadcastReceiver() {
            override fun onReceive(context: Context?, intent: Intent?) { generation++ }
        }
        ContextCompat.registerReceiver(context, receiver, IntentFilter().apply {
            addAction(Intent.ACTION_TIME_CHANGED)
            addAction(Intent.ACTION_TIMEZONE_CHANGED)
            addAction(Intent.ACTION_DATE_CHANGED)
        }, ContextCompat.RECEIVER_NOT_EXPORTED)
        onDispose { context.unregisterReceiver(receiver) }
    }
    LaunchedEffect(style.mode, style.selected, lifecycle, generation) {
        lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) {
            style.local = Sky.cityFor(TimeZone.getDefault())
            style.now = System.currentTimeMillis()
            while (style.mode == DisplayMode.SUNSET) {
                val next = Sky.nextChange(style.now, style.city.lat, style.city.lon)
                delay((next - System.currentTimeMillis()).coerceAtLeast(500))
                style.now = System.currentTimeMillis()
            }
        }
    }
    return style
}

@Composable
internal fun animatedPalette(target: ColorScheme): ColorScheme {
    @Composable fun tone(color: Color) = animateColorAsState(color, tween(230), label = "Chat theme").value
    return target.copy(
        surface = tone(target.surface), surfaceVariant = tone(target.surfaceVariant),
        surfaceContainer = tone(target.surfaceContainer), surfaceContainerHigh = tone(target.surfaceContainerHigh),
        surfaceContainerHighest = tone(target.surfaceContainerHighest), onSurface = tone(target.onSurface),
        onSurfaceVariant = tone(target.onSurfaceVariant), primaryContainer = tone(target.primaryContainer),
        onPrimaryContainer = tone(target.onPrimaryContainer), background = tone(target.background),
        outlineVariant = tone(target.outlineVariant)
    )
}

/** The sky may get as light or as dark as a bubble. It then goes towards [clear] until the bubbles stand out from it as in Telegram. */
private fun Color.apartFrom(bubble: Color, clear: Color): Color {
    fun plain(color: Color) = maxOf(color.luminance(), bubble.luminance()) + .05f >= 1.19f * (minOf(color.luminance(), bubble.luminance()) + .05f)
    return (0..20).map { lerp(this, clear, it / 20f) }.firstOrNull(::plain) ?: clear
}

@Composable
internal fun chatBackdrop(): Brush {
    val style = LocalAppearance.current
    style.own.tone?.let { return it.brush(style.dark) }
    val sky = if (style.mode == DisplayMode.SUNSET) style.sky else null
    val bubble = Tones.bubbleIn.now
    val clear = if (style.dark) Color.Black else Tones.chatPage.day
    val top by animateColorAsState(sky?.let { Color(it.top).apartFrom(bubble, clear) } ?: Tones.chatPage.now, tween(300), label = "Sky")
    val bottom by animateColorAsState(sky?.let { Color(it.horizon).apartFrom(bubble, clear) } ?: Tones.chatPageEnd.now, tween(300), label = "Horizon")
    return Brush.verticalGradient(0f to top, 0.2f to top, 1f to bottom)
}

@Composable
internal fun bubbleShape(outgoing: Boolean): RoundedCornerShape {
    val radius = LocalAppearance.current.radius.dp
    val tail = (radius / 4f).coerceAtLeast(2.dp)
    return RoundedCornerShape(radius, radius, if (outgoing) tail else radius, if (outgoing) radius else tail)
}

private fun patternRequest(context: Context) = ImageRequest.Builder(context).data(R.raw.default_pattern).decoderFactory(SvgDecoder.Factory())

/** Draws the pattern once ahead, in the size of the window, so that the first chat opens with it. Reads the person's photo, too. */
@Composable
internal fun PatternAhead() {
    val context = LocalContext.current
    val window = LocalWindowInfo.current.containerSize
    val on = LocalAppearance.current.pattern
    val own = LocalAppearance.current.own
    remember(own) { own.apply { ahead() } }
    LaunchedEffect(own.key) { own.refresh() }
    LaunchedEffect(window, on) {
        if (on && window.width > 0 && window.height > 0)
            context.imageLoader.execute(patternRequest(context).size(window.width, window.height).scale(Scale.FILL).build())
    }
}

@Composable
internal fun BoxScope.ChatPattern() {
    val context = LocalContext.current
    val alpha by androidx.compose.animation.core.animateFloatAsState(
        if (!LocalAppearance.current.pattern || LocalAppearance.current.own.isPhoto) 0f else if (LocalAppearance.current.dark) .045f else .085f, tween(180), label = "Pattern")
    if (alpha > 0f) AsyncImage(model = remember(context) { patternRequest(context).build() }, contentDescription = null, modifier = Modifier.matchParentSize(), alpha = alpha,
        colorFilter = ColorFilter.tint(MaterialTheme.colorScheme.onSurface), contentScale = ContentScale.Crop)
}

@Composable
internal fun BubbleSample(body: String, outgoing: Boolean) {
    val size = LocalAppearance.current.textSize
    val colors = MaterialTheme.colorScheme
    val ink = if (outgoing) colors.onPrimaryContainer else colors.onSurface
    Row(Modifier.fillMaxWidth(), horizontalArrangement = if (outgoing) Arrangement.End else Arrangement.Start) {
        Row(Modifier.widthIn(max = 310.dp)
            .background(if (outgoing) colors.primaryContainer else colors.surfaceVariant, bubbleShape(outgoing))
            .padding(horizontal = 12.dp, vertical = 8.dp), verticalAlignment = Alignment.Bottom) {
            Text(body, Modifier.weight(1f, fill = false), color = ink, fontSize = size.sp, lineHeight = (size + 5).sp)
            Text(if (outgoing) "17:43" else "17:42", Modifier.padding(start = 8.dp),
                color = ink.copy(alpha = 0.7f), fontSize = 12.sp, lineHeight = 16.sp)
        }
    }
}

@Composable
private fun ModeChoice(choice: DisplayMode, style: Appearance, modifier: Modifier) {
    val active = choice == style.mode
    val blue = MaterialTheme.colorScheme.primary
    val day = Tones.chatPage.day
    val night = Tones.chatPage.night
    val dusk = Sky.colors(0.50f, true)
    val bg = when (choice) {
        DisplayMode.DAY -> Brush.verticalGradient(listOf(day, Tones.chatPageEnd.day))
        DisplayMode.NIGHT -> Brush.verticalGradient(listOf(night, Tones.chatPageEnd.night))
        DisplayMode.SUNSET -> Brush.verticalGradient(listOf(Color(dusk.top), Color(dusk.horizon)))
        DisplayMode.SYSTEM -> Brush.linearGradient(0.49f to day, 0.51f to night)
    }
    val border by animateColorAsState(if (active) blue else Color.Transparent, label = "Selection")
    Column(modifier.findable(choice.title).selectable(active, role = Role.RadioButton) { style.switch(choice) }.padding(3.dp),
        horizontalAlignment = Alignment.CenterHorizontally) {
        Box(Modifier.fillMaxWidth().height(96.dp).border(2.dp, border, RoundedCornerShape(15.dp))
            .padding(4.dp).clip(RoundedCornerShape(11.dp)).background(bg).padding(7.dp)) {
            Box(Modifier.align(Alignment.TopStart).padding(top = 7.dp).fillMaxWidth(.72f).height(17.dp)
                .background(if (choice == DisplayMode.NIGHT) Tones.bubbleIn.night else Tones.bubbleIn.day, RoundedCornerShape(7.dp)))
            Box(Modifier.align(Alignment.CenterEnd).fillMaxWidth(.72f).height(17.dp)
                .background(if (choice == DisplayMode.NIGHT) Tones.bubbleOut.night else Tones.bubbleOut.day, RoundedCornerShape(7.dp)))
            if (active) Icon(painterResource(R.drawable.input_done), null,
                Modifier.align(Alignment.BottomCenter).size(20.dp).background(blue, CircleShape).padding(3.dp), tint = Color.White)
        }
        Text(choice.title, fontSize = 14.sp, color = if (active) blue else MaterialTheme.colorScheme.onSurface,
            fontWeight = if (active) FontWeight.SemiBold else FontWeight.Normal)
    }
}

@Composable
internal fun AppearanceScreen(back: () -> Unit, background: () -> Unit, cities: () -> Unit) {
    val style = LocalAppearance.current
    val colors = MaterialTheme.colorScheme
    Column(Modifier.fillMaxSize().background(colors.surface)) {
        Header("Appearance", back = back)
        Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState())) {
            Box(Modifier.fillMaxWidth().chatBackground()) {
                ChatPattern()
                Column(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 28.dp)) {
                    BubbleSample("Meet by the water at six?", false)
                    Spacer(Modifier.height(7.dp))
                    BubbleSample("I’ll bring the camera.", true)
                }
            }
            HorizontalDivider(thickness = 0.5.dp)
            Text("Color theme", Modifier.findable("Color theme").padding(start = 20.dp, top = 18.dp, bottom = 9.dp),
                fontWeight = FontWeight.SemiBold, color = colors.primary)
            Row(Modifier.fillMaxWidth().padding(horizontal = 10.dp)) {
                DisplayMode.entries.forEach { ModeChoice(it, style, Modifier.weight(1f)) }
            }
            androidx.compose.animation.AnimatedVisibility(style.mode == DisplayMode.SUNSET) {
                Column {
                    Row(Modifier.findable("Follow the sun in").fillMaxWidth().clickable(onClick = cities).padding(horizontal = 20.dp, vertical = 16.dp)) {
                        Text("Follow the sun in", Modifier.weight(1f), fontSize = 16.sp)
                        // Says where the person is.
                        Text(style.city.name, color = colors.primary, fontSize = 16.sp, shown = false)
                    }
                    Text("Chat colors follow sunrise and sunset. Uses the city’s local sky without location access.",
                        Modifier.fillMaxWidth().background(colors.surfaceContainerHighest).padding(horizontal = 20.dp, vertical = 12.dp),
                        fontSize = 14.sp, color = colors.onSurfaceVariant)
                }
            }
            Row(Modifier.findable("Message text size").fillMaxWidth().padding(horizontal = 20.dp, vertical = 14.dp)) {
                Text("Message text size", Modifier.weight(1f), fontWeight = FontWeight.SemiBold, color = colors.primary)
                Text(style.textSize.toString().asLabel(), color = colors.primary)
            }
            Slider(value = style.textSize.toFloat(), onValueChange = { style.resize(it.roundToInt()) },
                valueRange = 12f..24f, steps = 11, modifier = Modifier.padding(horizontal = 20.dp))
            Row(Modifier.findable("Message corners").fillMaxWidth().padding(horizontal = 20.dp, vertical = 14.dp)) {
                Text("Message corners", Modifier.weight(1f), fontWeight = FontWeight.SemiBold, color = colors.primary)
                Text(style.radius.toString().asLabel(), color = colors.primary)
            }
            Slider(value = style.radius.toFloat(), onValueChange = { style.corners(it.roundToInt()) },
                valueRange = 4f..22f, steps = 17, modifier = Modifier.padding(horizontal = 20.dp))
            HorizontalDivider(thickness = 0.5.dp, modifier = Modifier.padding(top = 12.dp, start = 20.dp))
            Row(Modifier.fillMaxWidth().clickable(role = Role.Button, onClick = background)
                .padding(horizontal = 20.dp, vertical = 16.dp), verticalAlignment = Alignment.CenterVertically) {
                Text("Chat background", Modifier.weight(1f), fontSize = 16.sp)
                Text(style.own.title, color = colors.primary, fontSize = 16.sp)
            }
        }
    }
}

@Composable
internal fun CityScreen(back: () -> Unit) {
    val style = LocalAppearance.current
    var query by remember { mutableStateOf("") }
    val matches = remember(query) {
        Sky.cities.filter { found(query, it.name, it.nameZh, it.zoneId) }
    }
    Column(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.surface)) {
        Header("Sunset city", back = back)
        ListSearch(query, Sky.cities.size, Modifier.padding(12.dp), "Search cities") { query = it }
        LazyColumn {
            item { CityRow("Phone time zone · ${style.local.name}", style.selected == null) { style.choose(null); back() } }
            if (matches.isEmpty()) item { NothingFound(Modifier.padding(horizontal = 18.dp)) }
            items(matches) { city ->
                CityRow(city.name, style.selected == city) { style.choose(city); back() }
            }
        }
    }
}

@Composable
private fun CityRow(title: String, selected: Boolean, onClick: () -> Unit) {
    Row(Modifier.fillMaxWidth().selectable(selected, role = Role.RadioButton, onClick = onClick)
        .heightIn(min = 54.dp).padding(horizontal = 18.dp), verticalAlignment = Alignment.CenterVertically) {
        Text(title, Modifier.weight(1f), fontSize = 16.sp, shown = false)
        if (selected) Icon(painterResource(R.drawable.input_done), "Selected", tint = MaterialTheme.colorScheme.primary)
    }
}

@Composable
internal fun ThemeToggle() {
    val style = LocalAppearance.current
    androidx.compose.animation.Crossfade(style.dark, animationSpec = tween(180), label = "Day and night") { dark ->
        TelegramButton(if (dark) R.drawable.msg_brightness_high else R.drawable.msg_brightness_low,
            if (dark) "Switch to Day" else "Switch to Night") {
            style.switch(if (dark) DisplayMode.DAY else DisplayMode.NIGHT)
        }
    }
}
