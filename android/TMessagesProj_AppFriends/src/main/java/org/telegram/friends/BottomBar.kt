package org.telegram.friends

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.ContentTransform
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.json.JSONObject

// The bar that floats at the bottom of the main pages, as in Telegram's MainTabsActivity.

/** The main pages in start-to-end order. */
internal enum class MainTab(val title: String, val icon: Int, val filled: Int) {
    CHATS("Chats", R.drawable.tab_chats, R.drawable.tab_chats_filled),
    CONTACTS("Contacts", R.drawable.tab_contacts, R.drawable.tab_contacts_filled),
    SETTINGS("Settings", R.drawable.tab_settings, R.drawable.tab_settings_filled),
    PROFILE("Profile", 0, 0),
}

/** What a page has to know about the bar over it, and what it can ask of it. */
internal class BarPlace {
    private var reasons by mutableIntStateOf(0)
    val hidden get() = reasons > 0

    /** Takes the bar away for as long as [hide] holds, for example while the page is searched. */
    @Composable
    fun Hide(hide: Boolean) = DisposableEffect(hide) {
        if (hide) reasons++
        onDispose { if (hide) reasons-- }
    }
}

/** Null on a page without the bar. */
internal val LocalBar = staticCompositionLocalOf<BarPlace?> { null }

/** How much the bar covers at the bottom of a page. Lists end this much earlier. */
internal val barSpace: Dp @Composable get() = if (LocalBar.current == null) 0.dp else Sizes.tabs + Sizes.tabsGap * 2

/** The main pages beside each other, with the bar over them. [tab] is null for any other page, which is shown alone. */
@Composable
internal fun MainTabs(tab: MainTab?, unread: Int, me: JSONObject?, choose: (MainTab) -> Unit, page: @Composable (MainTab?) -> Unit) {
    if (tab == null) return page(null)
    val bar = remember { BarPlace() }
    val end = if (LocalLayoutDirection.current == LayoutDirection.Ltr) 1 else -1
    CompositionLocalProvider(LocalBar provides bar) {
        Box(Modifier.fillMaxSize()) {
            AnimatedContent(tab, transitionSpec = {
                val way = if (targetState > initialState) end else -end
                ContentTransform(slideInHorizontally(tween(TAB_MS, easing = ease)) { way * it },
                    slideOutHorizontally(tween(TAB_MS, easing = ease)) { -way * it }, sizeTransform = null)
            }, label = "Main page") { shown -> Box(Modifier.fillMaxSize()) { page(shown) } }
            BottomBar(tab, !bar.hidden && !typing(), unread, me, Modifier.align(Alignment.BottomCenter), choose)
        }
    }
}

@Composable
private fun typing(): Boolean {
    val ime = WindowInsets.ime
    val density = LocalDensity.current
    // Only crossing zero changes bar visibility during an IME animation.
    return remember(ime, density) {
        derivedStateOf(structuralEqualityPolicy()) { ime.getBottom(density) > 0 }
    }.value
}

@Composable
private fun BottomBar(tab: MainTab, shown: Boolean, unread: Int, me: JSONObject?, modifier: Modifier, choose: (MainTab) -> Unit) {
    val at by animateFloatAsState(if (shown) 1f else 0f, tween(Motion.SHOW_MS, easing = Motion.easeOutQuint), label = "Bottom bar")
    if (at == 0f) return
    val page = MaterialTheme.colorScheme.surface
    Box(modifier.fillMaxWidth().graphicsLayer { alpha = at; translationY = (1 - at) * 40.dp.toPx() }) {
        // The page fades out behind the bar.
        Spacer(Modifier.align(Alignment.BottomCenter).fillMaxWidth().height(60.dp).background(Brush.verticalGradient(listOf(page.copy(alpha = 0f), page))))
        val dark = LocalAppearance.current.dark
        Row(Modifier.align(Alignment.BottomCenter).keepClear().padding(Sizes.tabsGap).widthIn(max = 328.dp).fillMaxWidth().height(Sizes.tabs)
            .shadow(if (dark) 0.dp else 4.dp, CircleShape, ambientColor = Color(0x60000000), spotColor = Color(0x60000000))
            .background(Tones.glass.now, CircleShape)
            .border(.5.dp, if (dark) Color(0x20FFFFFF) else Color(0x11000000), CircleShape)
            .padding(4.dp).selectableGroup()) {
            for (one in MainTab.entries) {
                key(one) {
                    BarEntry(one, one == tab, if (one == MainTab.CHATS) unread else 0, me, Modifier.weight(1f)) {
                        if (shown) choose(one)
                    }
                }
            }
        }
    }
}

@Composable
private fun BarEntry(tab: MainTab, chosen: Boolean, count: Int, me: JSONObject?, modifier: Modifier, choose: () -> Unit) {
    val at by animateFloatAsState(if (chosen) 1f else 0f, tween(320, easing = remember { Motion.decelerate(1f) }), label = "Main page chosen")
    val ink = lerp(Tones.tab.now, Tones.tabChosen.now, at)
    val says = if (count == 0) tab.title else "${tab.title}, $count new"
    Box(modifier.fillMaxHeight().clip(CircleShape)
        .selectable(chosen, remember { MutableInteractionSource() }, null, role = Role.Tab, onClick = choose).semantics { contentDescription = says }) {
        Box(Modifier.fillMaxSize().graphicsLayer { val size = .6f + .4f * at; scaleX = size; scaleY = size; alpha = at }
            .background(Tones.tabChosen.now.copy(alpha = .09f), CircleShape))
        if (tab == MainTab.PROFILE) Box(Modifier.align(Alignment.TopCenter).padding(top = 5.dp).size(22.dp).then(
            if (at > 0) Modifier.border(1.33.dp, ink.copy(alpha = at), CircleShape).padding(2.dp * at) else Modifier)) { FriendsAvatar(me, 22.dp - 4.dp * at) }
        else Box(Modifier.align(Alignment.TopCenter).padding(top = 4.dp).size(24.dp)) {
            if (tab.icon == tab.filled) Icon(painterResource(tab.icon), null, Modifier.fillMaxSize(), tint = ink)
            else {
                Icon(painterResource(tab.icon), null, Modifier.fillMaxSize().graphicsLayer { alpha = 1 - at }, tint = ink)
                Icon(painterResource(tab.filled), null, Modifier.fillMaxSize().graphicsLayer { alpha = at }, tint = ink)
            }
        }
        // There is room for one line of this height only, so it grows a little with the text size of the phone, not all the way.
        val size = with(LocalDensity.current) { minOf(12.sp.toDp(), 14.dp).toSp() }
        Text(tab.title, Modifier.align(Alignment.TopCenter).padding(start = 4.dp, end = 4.dp, top = 28.dp).clearAndSetSemantics {}, color = ink, fontSize = size,
            fontWeight = if (chosen) FontWeight.Bold else Texts.strong, maxLines = 1, softWrap = false, overflow = TextOverflow.Ellipsis)
        if (count > 0) Box(Modifier.align(Alignment.TopCenter).offset(x = 11.dp, y = 2.dp).defaultMinSize(16.dp, 16.dp)
            .background(Tones.accent.now, CircleShape).padding(horizontal = 4.dp).clearAndSetSemantics {},
            Alignment.Center) {
            Text((if (count > 999) "999+" else count.toString()).asLabel(), color = Color.White, fontWeight = Texts.strong, maxLines = 1,
                fontSize = with(LocalDensity.current) { 10.dp.toSp() })
        }
    }
}
