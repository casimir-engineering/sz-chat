package org.telegram.friends

import androidx.activity.compose.LocalActivity
import androidx.compose.animation.core.*
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shadow
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.layout.*
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.DialogWindowProvider
import androidx.core.view.WindowCompat
import kotlinx.coroutines.delay
import kotlin.math.hypot

// The page of a call, as Telegram's VoIPFragment has it: its color says how the call is going.

/** Four colors that run into each other, one from every corner (VoIpGradientLayout, the dark ones: white text stands on them). */
internal enum class CallColors(vararg corners: Long) {
    CALLING(0xFF2D60D6, 0xFF2C6ADF, 0xFF009595, 0xFF0291C9),
    CALLING_TOO(0xFFA736D0, 0xFF6A2BDD, 0xFF0F95C9, 0xFF287AE1),
    CONNECTED(0xFF008B8E, 0xFF01934C, 0xFF6F9A26, 0xFF319D27),
    WEAK(0xFFE23F29, 0xFFE6306F, 0xFFC77616, 0xFFD75A16);

    val corners = corners.map { Color(it) }
}

private fun DrawScope.paint(colors: CallColors, alpha: Float) {
    if (alpha <= 0f) return
    val (first, second, third, fourth) = colors.corners
    drawRect(second, alpha = alpha)
    val reach = hypot(size.width, size.height) * .62f
    for ((color, x, y) in listOf(Triple(first, .85f, .08f), Triple(third, .15f, .92f), Triple(fourth, .9f, .75f)))
        Offset(size.width * x, size.height * y).let { drawRect(Brush.radialGradient(listOf(color, color.copy(alpha = 0f)), it, reach), alpha = alpha) }
}

/** The background of a call: blue and violet until somebody answers, then green, red while the connection is lost. */
@Composable
internal fun Modifier.callBackground(active: Boolean, weak: Boolean): Modifier {
    val connected by animateFloatAsState(if (active) 1f else 0f, tween(400))
    val lost by animateFloatAsState(if (weak) 1f else 0f, tween(500))
    // Only moves while waiting: a call can last for hours, often with the screen on.
    val violet = if (active) null else rememberInfiniteTransition().animateFloat(1f, 0f, infiniteRepeatable(tween(6000, easing = LinearEasing), RepeatMode.Reverse))
    return drawBehind {
        paint(CallColors.CALLING, 1f)
        paint(CallColors.CALLING_TOO, violet?.value ?: 0f)
        paint(CallColors.CONNECTED, connected)
        paint(CallColors.WEAK, lost)
        // What stands at the bottom is small.
        drawRect(Brush.verticalGradient(listOf(Color.Transparent, Color.Black.copy(alpha = .3f)), size.height * .5f, size.height))
    }
}

/** Dark at the top of a video, for what stands on it (VoIPFragment, topShadow). On its side the screen has little room for it. */
@Composable
internal fun VideoShade(modifier: Modifier) = Box(modifier.fillMaxWidth().height(minOf(250, LocalConfiguration.current.screenHeightDp / 2).dp)
    .background(Brush.verticalGradient(0f to Color.Black.copy(alpha = .35f), .6f to Color.Black.copy(alpha = .15f), 1f to Color.Transparent)))

/** For words right on a video: a soft edge keeps them readable on a white picture too. */
@Composable
internal fun TextStyle.onVideo(): TextStyle {
    val blur = with(LocalDensity.current) { 2.dp.toPx() }
    return copy(shadow = Shadow(Color.Black, blurRadius = blur))
}

/** The page of a call is dark by day too: clock and signs of the phone stand on it in white. */
@Composable
internal fun WhiteBars() {
    val view = LocalView.current
    val window = (view.parent as? DialogWindowProvider)?.window ?: LocalActivity.current?.window ?: return
    // The theme sets them for the window of an activity, again with every change.
    LaunchedEffect(window, LocalAppearance.current.dark) {
        WindowCompat.getInsetsController(window, view).run {
            isAppearanceLightStatusBars = false
            isAppearanceLightNavigationBars = false
        }
    }
}

private val PanelTop = HorizontalAlignmentLine(::minOf)

/** Marks the buttons of a call: [CallPage] puts the own picture above them. */
internal fun Modifier.callPanel() = layout { panel, limits ->
    val placed = panel.measure(limits)
    layout(placed.width, placed.height, mapOf(PanelTop to 0)) { placed.place(0, 0) }
}

/** What stands on a call, and the [own] picture over it: right above the buttons (VoIPFloatingLayout), at the top where there are none. */
@Composable
internal fun CallPage(modifier: Modifier, page: @Composable () -> Unit, own: @Composable () -> Unit) =
    Layout(listOf(page, own), modifier) { (pages, pictures), limits ->
        val under = pages.map { it.measure(limits) }
        val over = pictures.map { it.measure(limits.copy(minWidth = 0, minHeight = 0)) }
        val top = under.firstNotNullOfOrNull { on -> on[PanelTop].takeIf { it != AlignmentLine.Unspecified } }
        layout(limits.maxWidth, limits.maxHeight) {
            under.forEach { it.placeRelative(0, 0) }
            over.forEach { it.placeRelative(limits.maxWidth - it.width, if (top == null) 0 else top - it.height) }
        }
    }

/** True once [on] has lasted for [ms]. */
@Composable
internal fun lasting(on: Boolean, call: Any?, ms: Long = 6000): Boolean {
    var long by remember(on, call) { mutableStateOf(false) }
    LaunchedEffect(on, call) {
        if (on) {
            delay(ms)
            long = true
        }
    }
    return long
}

/** The picture of the other one, with rings around it that breathe until the call begins (ImageWithWavesView). */
@Composable
internal fun CallPicture(waiting: Boolean, picture: @Composable () -> Unit) {
    val breath = if (!waiting) null else rememberInfiniteTransition().animateFloat(0f, 1f, infiniteRepeatable(tween(1500), RepeatMode.Reverse))
    Box(Modifier.size(180.dp).drawBehind {
        val wide = breath?.value ?: 0f
        drawCircle(Color.White.copy(alpha = .08f), (82 + 8 * wide).dp.toPx())
        drawCircle(Color.White.copy(alpha = .12f), (74 + 5 * wide).dp.toPx())
    }, Alignment.Center) { picture() }
}

/** A round button with its word below. */
@Composable
internal fun CallControl(icon: Int, label: String, modifier: Modifier = Modifier, color: Color = Color.White.copy(.2f),
                         selected: Boolean = false, large: Boolean = false, click: () -> Unit) {
    Column(modifier.widthIn(min = 60.dp).clip(androidx.compose.foundation.shape.RoundedCornerShape(16.dp)).clickable(role = Role.Button, onClick = click).padding(bottom = 4.dp),
        horizontalAlignment = Alignment.CenterHorizontally) {
        Box(Modifier.size(if (large) 60.dp else 52.dp).background(if (selected) Color.White else color, CircleShape), Alignment.Center) {
            Icon(painterResource(icon), null, Modifier.size(28.dp), tint = if (selected) Color(0xFF193956) else Color.White)
        }
        Text(label, Modifier.padding(top = 6.dp), color = Color.White, style = Texts.callButton, textAlign = TextAlign.Center)
    }
}

internal val callAccept = Color(0xFF40C749) // AcceptDeclineView
internal val callEnd = Color(0xFFF01D2C)
