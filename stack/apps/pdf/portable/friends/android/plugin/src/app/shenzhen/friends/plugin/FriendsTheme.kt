package app.shenzhen.friends.plugin

import androidx.compose.foundation.shape.CornerBasedShape
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Shapes
import androidx.compose.material3.Typography
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.GenericFontFamily
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import java.util.Locale

/**
 * How Friends looks in an app: the panel (a WebView, as CSS variables, apps/3d/src/friends/theme.css) and the native
 * sheets read the same values. [FriendsTheme.fromMaterial] takes them from the app's Material theme; [shenzhen] is
 * Shenzhen 3D's look. Pass a new one when the app's theme changes (dark mode, dynamic colour): the panel follows at once.
 */
@Immutable
data class FriendsTheme(
    val dark: Boolean,
    val colors: FriendsColors,
    val type: FriendsType = FriendsType(),
    val shapes: FriendsShapes = FriendsShapes(),
    val layout: FriendsLayout = FriendsLayout(),
    /** CSS appended after the tokens (for example an @font-face for a font of the app's): rarely needed. */
    val extraCss: String = "",
) {
    companion object {
        /** Shenzhen 3D's look: its palette, type, corners and compact layout. */
        fun shenzhen(dark: Boolean) = FriendsTheme(dark, if (dark) FriendsColors.ShenzhenDark else FriendsColors.ShenzhenLight)

        /**
         * The app's Material 3 theme, so the panel reads as one of the app's own screens: its surfaces, text and outline
         * colours, [accent] for Friends' own colour (the app's primary unless given), its type scale (following the
         * system's font size), its corners, and Material's controls: a top bar with a back arrow (none with
         * [backArrow] false, for a panel that isn't a screen of its own), outlined text fields, a pill search field
         * with a magnifier, segmented Friends/Nearby tabs, pill buttons, flat cards and dialogs, switches in Settings,
         * the touch layout.
         */
        @Composable
        fun fromMaterial(
            colorScheme: ColorScheme = MaterialTheme.colorScheme,
            typography: Typography = MaterialTheme.typography,
            shapes: Shapes = MaterialTheme.shapes,
            accent: Color = colorScheme.primary,
            onAccent: Color = colorScheme.onPrimary,
            density: FriendsDensity = FriendsDensity.Comfortable,
            dark: Boolean = colorScheme.surface.luminance() < 0.5f,
            backArrow: Boolean = true,
        ): FriendsTheme {
            val d = LocalDensity.current
            val cs = colorScheme
            // Sizes in the page's px (dp), following the system's font size as the app's sp do.
            fun TextStyle.px(default: Float) = (if (fontSize.isSp) fontSize.value else default) * d.fontScale
            fun TextStyle.weight(default: Int) = fontWeight?.weight ?: default
            val body = typography.bodyMedium
            val size = body.px(14f)
            // The app's own container colours behind accent text when the accent is its primary.
            val ownAccent = accent == cs.primary
            return FriendsTheme(
                dark = dark,
                colors = FriendsColors(
                    bench = cs.surfaceContainer,
                    surface = cs.surface,
                    raised = cs.surfaceContainerHigh,
                    inset = cs.surfaceContainerHighest,
                    line = cs.outlineVariant,
                    lineStrong = cs.outline.copy(alpha = 0.7f),
                    ink = cs.onSurface,
                    secondary = cs.onSurfaceVariant,
                    muted = cs.onSurfaceVariant.copy(alpha = 0.72f),
                    accent = accent,
                    accentWash = if (ownAccent) cs.primaryContainer else accent.copy(alpha = 0.12f),
                    accentInk = onAccent,
                    error = cs.error,
                    bubbleOut = if (ownAccent) cs.primaryContainer else null,
                    bubbleOutInk = if (ownAccent) cs.onPrimaryContainer else null,
                    sheet = cs.surfaceContainerLow,
                    field = Color.Transparent, fieldLine = cs.outline,
                    search = cs.surfaceContainerHigh, searchLine = Color.Transparent, searchIcon = cs.onSurfaceVariant,
                    headingIcon = cs.onSurface,
                    tab = cs.onSurface, tabSelected = cs.secondaryContainer, tabSelectedInk = cs.onSecondaryContainer,
                    tabLine = cs.outline,
                    buttonLine = cs.outline,
                    card = cs.surfaceContainerLow, cardLine = Color.Transparent,
                    dialog = cs.surfaceContainerHigh, dialogLine = Color.Transparent,
                    menu = cs.surfaceContainer, menuLine = Color.Transparent,
                    footer = cs.surfaceContainer, footerLine = Color.Transparent,
                    switchTrack = cs.surfaceContainerHighest, switchLine = cs.outline,
                ),
                type = FriendsType(
                    fontFamily = cssFamily(body.fontFamily), fontSize = size.dp,
                    // Friends' small text (subtitles, times, notes) is sized for a 12.5 px body: at the app's body size
                    // it lands on Material's bodySmall and labelSmall.
                    fontScale = size / 12.5f,
                    headingSize = typography.titleLarge.px(22f).dp, headingWeight = typography.titleLarge.weight(400),
                    rowTitleSize = typography.bodyLarge.px(16f).dp, rowTitleWeight = typography.bodyLarge.weight(400),
                    labelSize = typography.labelLarge.px(14f).dp, labelWeight = typography.labelLarge.weight(500),
                    strongWeight = typography.titleMedium.weight(500),
                    fieldSize = typography.bodyLarge.px(16f).dp,
                ),
                shapes = FriendsShapes(
                    xs = shapes.extraSmall.dp(d), s = shapes.small.dp(d), m = shapes.medium.dp(d),
                    l = shapes.large.dp(d), xl = shapes.extraLarge.dp(d), bubble = shapes.large.dp(d),
                    // Material's own: outlined fields extraSmall, search bars, segmented and plain buttons full, cards
                    // medium, dialogs extraLarge, menus extraSmall.
                    field = shapes.extraSmall.dp(d), search = Pill, tab = Pill, button = Pill,
                    card = shapes.medium.dp(d), dialog = shapes.extraLarge.dp(d), menu = shapes.extraSmall.dp(d),
                    composer = shapes.large.dp(d),
                ),
                layout = FriendsLayout(
                    density = density, elevation = false,
                    tabs = FriendsTabs.Segmented, toggles = FriendsToggles.Switch,
                    backArrow = backArrow, searchIcon = true, searchIconSize = 24.dp, searchIconGap = 16.dp,
                    headingHeight = 64.dp, headingPadding = 16.dp, gutter = 16.dp, rowsGutter = 4.dp,
                    tabHeight = 40.dp, buttonHeight = 40.dp, buttonPadding = 24.dp,
                    fieldHeight = 56.dp, fieldPadding = 16.dp, searchHeight = 48.dp, searchPadding = 16.dp,
                    cardPadding = 16.dp, dialogPadding = 24.dp, composerHeight = 40.dp, conversationSearchHeight = 40.dp,
                ),
            )
        }

        private val Pill = 999.dp

        private fun CornerBasedShape.dp(density: Density): Dp {
            val px = topStart.toPx(Size(1000f, 1000f), density)
            return (px / density.density).dp
        }

        private fun cssFamily(family: FontFamily?): String = when ((family as? GenericFontFamily)?.name) {
            "serif" -> "serif"
            "monospace" -> "monospace"
            "cursive" -> "cursive"
            // The system's sans-serif (Roboto, or the phone maker's) for the default and any font the page can't load.
            else -> "sans-serif"
        }
    }

    /** The tokens as CSS, for the panel's page. */
    fun css(): String {
        val c = colors
        val t = LinkedHashMap<String, String>()
        t["bench"] = c.bench.css(); t["surface"] = c.surface.css(); t["raised"] = c.raised.css(); t["inset"] = c.inset.css()
        t["line"] = c.line.css(); t["line-strong"] = c.lineStrong.css()
        t["ink"] = c.ink.css(); t["secondary"] = c.secondary.css(); t["muted"] = c.muted.css()
        t["accent"] = c.accent.css(); t["accent-wash"] = c.accentWash.css(); t["accent-ink"] = c.accentInk.css()
        t["error"] = c.error.css(); t["on-color"] = c.onColor.css()
        t["route-lan"] = c.routeLan.css(); t["route-p2p-wifi"] = c.routeP2pWifi.css(); t["route-internet"] = c.routeInternet.css()
        t["route-bluetooth"] = c.routeBluetooth.css(); t["route-relay"] = c.routeRelay.css()
        c.bubbleIn?.let { t["bubble-in"] = it.css() }
        c.bubbleOut?.let { t["bubble-out"] = it.css() }
        c.bubbleOutInk?.let { t["bubble-out-ink"] = it.css() }
        t["header-bg"] = c.headerBackground.css()
        c.headerLine?.let { t["header-line"] = it.css() }
        c.field?.let { t["field-bg"] = it.css() }
        c.fieldLine?.let { t["field-line"] = it.css() }
        c.search?.let { t["search-bg"] = it.css() }
        c.searchLine?.let { t["search-line"] = it.css() }
        c.searchIcon?.let { t["search-icon"] = it.css() }
        c.headingIcon?.let { t["heading-icon"] = it.css() }
        c.tab?.let { t["tab-ink"] = it.css() }
        c.tabSelected?.let { t["tab-selected-bg"] = it.css() }
        c.tabSelectedInk?.let { t["tab-selected-ink"] = it.css() }
        c.tabLine?.let { t["tab-line"] = it.css() }
        c.buttonLine?.let { t["button-line"] = it.css() }
        c.card?.let { t["card-bg"] = it.css() }
        c.cardLine?.let { t["card-line"] = it.css() }
        c.dialog?.let { t["dialog-bg"] = it.css() }
        c.dialogLine?.let { t["dialog-line"] = it.css() }
        c.menu?.let { t["menu-bg"] = it.css() }
        c.menuLine?.let { t["menu-line"] = it.css() }
        c.footer?.let { t["footer-bg"] = it.css() }
        c.footerLine?.let { t["footer-line"] = it.css() }
        c.switchTrack?.let { t["switch-track"] = it.css() }
        c.switchLine?.let { t["switch-line"] = it.css() }
        if (!layout.elevation) for (s in listOf("panel", "menu", "popover", "float")) t["shadow-$s"] = "none"
        t["font"] = type.fontFamily
        t["font-mono"] = type.monoFamily
        type.fontSize?.let { t["font-size"] = it.css() }
        val scale = type.fontScale ?: type.fontSize?.let { it.value / 14f }
        scale?.let { t["font-scale"] = num(it) }
        type.headingSize?.let { t["heading-size"] = it.css() }
        type.headingWeight?.let { t["heading-weight"] = "$it" }
        type.rowTitleSize?.let { t["row-title-size"] = it.css() }
        type.rowTitleWeight?.let { t["row-title-weight"] = "$it" }
        type.labelSize?.let { t["label-size"] = it.css() }
        type.labelWeight?.let { t["weight-label"] = "$it" }
        type.strongWeight?.let { t["weight-strong"] = "$it" }
        type.fieldSize?.let { t["field-font-size"] = it.css() }
        t["radius-xs"] = shapes.xs.css(); t["radius-s"] = shapes.s.css(); t["radius-m"] = shapes.m.css()
        t["radius-l"] = shapes.l.css(); t["radius-xl"] = shapes.xl.css(); t["radius-pill"] = shapes.pill.css()
        t["avatar-radius"] = when (shapes.avatar) {
            FriendsAvatarShape.Circle -> "50%"
            FriendsAvatarShape.Rounded -> shapes.m.css()
            FriendsAvatarShape.Square -> "0"
        }
        shapes.bubble?.let { t["bubble-radius"] = it.css() }
        shapes.field?.let { t["field-radius"] = it.css() }
        shapes.search?.let { t["search-radius"] = it.css() }
        shapes.tab?.let { t["tab-radius"] = it.css() }
        shapes.button?.let { t["button-radius"] = it.css() }
        shapes.card?.let { t["card-radius"] = it.css() }
        shapes.dialog?.let { t["dialog-radius"] = it.css() }
        shapes.menu?.let { t["menu-radius"] = it.css() }
        shapes.composer?.let { t["composer-radius"] = it.css() }
        layout.rowHeight?.let { t["row-height"] = it.css() }
        layout.rowPadding?.let { t["row-padding"] = it.css() }
        layout.headerHeight?.let { t["header-height"] = it.css() }
        layout.controlHeight?.let { t["control-height"] = it.css() }
        layout.fieldHeight?.let { t["field-height"] = it.css() }
        layout.fieldPadding?.let { t["field-padding"] = it.css() }
        layout.searchHeight?.let { t["search-height"] = it.css() }
        layout.searchPadding?.let { t["search-padding"] = it.css() }
        layout.searchIconSize?.let { t["search-icon-size"] = it.css() }
        layout.searchIconGap?.let { t["search-icon-gap"] = it.css() }
        layout.tabHeight?.let { t["tab-height"] = it.css() }
        layout.buttonHeight?.let { t["button-height"] = it.css() }
        layout.buttonPadding?.let { t["button-padding"] = "0 " + it.css() }
        layout.headingHeight?.let { t["heading-height"] = it.css() }
        layout.headingPadding?.let { t["heading-padding"] = "0 " + it.css() }
        layout.gutter?.let { t["gutter"] = it.css() }
        layout.rowsGutter?.let { t["rows-gutter"] = it.css() }
        layout.cardPadding?.let { t["card-padding"] = it.css() }
        layout.dialogPadding?.let { t["dialog-padding"] = it.css() }
        layout.composerHeight?.let { t["composer-height"] = it.css() }
        layout.conversationSearchHeight?.let { t["search-button-height"] = it.css() }
        val body = t.entries.joinToString(";") { "--szf-${it.key}:${it.value}" }
        return ":root{$body}" + extraCss
    }

    /** The attributes `<html>` carries: the light defaults and the density's sizes. */
    internal val htmlAttributes: Map<String, String?>
        get() = mapOf(
            "data-theme" to (if (dark) null else "light"),
            "data-szf-density" to (if (layout.density == FriendsDensity.Comfortable) "comfortable" else null),
            "data-szf-tabs" to (if (layout.tabs == FriendsTabs.Segmented) "segmented" else null),
            "data-szf-toggle" to (if (layout.toggles == FriendsToggles.Switch) "switch" else null),
            "data-szf-back" to (if (layout.backArrow) "" else null),
            "data-szf-search-icon" to (if (layout.searchIcon) "" else null),
        )
}

/** Friends' colours. [ShenzhenDark] and [ShenzhenLight] are Shenzhen 3D's (theme.css's defaults). */
@Immutable
data class FriendsColors(
    /** Behind a dialog, around the panel. */
    val bench: Color,
    /** The panel. */
    val surface: Color,
    /** Cards, a friend's messages, menus, a pressed row. */
    val raised: Color,
    /** Fields, the footer, notices. */
    val inset: Color,
    val line: Color,
    val lineStrong: Color,
    /** Text. */
    val ink: Color,
    /** Subtitles. */
    val secondary: Color,
    /** Times, notes, placeholders. */
    val muted: Color,
    /** Friends' own colour: primary buttons, links, unread, selection, reachable rings. */
    val accent: Color,
    /** Behind accent text: the selected tab, your messages, chips. */
    val accentWash: Color,
    /** Text on the accent. */
    val accentInk: Color,
    val error: Color,
    /** Initials on an avatar's colour, route icons on their colour. */
    val onColor: Color = Color.White,
    /** A friend's messages; null: [raised]. */
    val bubbleIn: Color? = null,
    /** Your messages; null: [accentWash]. */
    val bubbleOut: Color? = null,
    /** Text in your messages; null: [ink]. */
    val bubbleOutInk: Color? = null,
    /** The native sheets (Send to a friend, choose friends); null: [surface]. */
    val sheet: Color? = null,
    /** Behind a page's header (back, title). */
    val headerBackground: Color = Color.Transparent,
    /** Under a page's header; null: [line]. */
    val headerLine: Color? = null,
    /** Text fields (the outlined field's inside, transparent for Material's); null: [inset]. */
    val field: Color? = null,
    /** Text fields' border; null: [lineStrong]. */
    val fieldLine: Color? = null,
    /** The list's search field; null: [field]. */
    val search: Color? = null,
    /** The search field's border; null: [fieldLine]. */
    val searchLine: Color? = null,
    /** The Friends/Nearby tabs' text; null: [secondary]. */
    val tab: Color? = null,
    /** The selected tab; null: [accentWash]. */
    val tabSelected: Color? = null,
    /** The selected tab's text; null: [accent]. */
    val tabSelectedInk: Color? = null,
    /** The segmented tabs' outline ([FriendsTabs.Segmented]); null: [lineStrong]. */
    val tabLine: Color? = null,
    /** Outlined (secondary) buttons' border; null: [lineStrong]. */
    val buttonLine: Color? = null,
    /** Cards and banners in the list (choose your name, Make myself visible); null: [raised]. */
    val card: Color? = null,
    val cardLine: Color? = null,
    /** Confirmations (Remove Mei?); null: [raised]. */
    val dialog: Color? = null,
    val dialogLine: Color? = null,
    /** A row's menu (long press); null: [surface]. */
    val menu: Color? = null,
    val menuLine: Color? = null,
    /** The list's footer (your picture, ID, Add by ID); null: [inset]. */
    val footer: Color? = null,
    /** Above the footer; null: [line]. */
    val footerLine: Color? = null,
    /** An off switch's track ([FriendsToggles.Switch]); null: [inset]. */
    val switchTrack: Color? = null,
    /** An off switch's outline and thumb; null: [lineStrong]. */
    val switchLine: Color? = null,
    val routeLan: Color = Color(0xFF22A35A),
    val routeP2pWifi: Color = Color(0xFF0EA5B0),
    val routeInternet: Color = Color(0xFF8B5CF6),
    val routeBluetooth: Color = Color(0xFFF59E0B),
    val routeRelay: Color = Color(0xFF3983F7),
    /** The search field's magnifier ([FriendsLayout.searchIcon]); null: [muted]. */
    val searchIcon: Color? = null,
    /** The back arrow before the list's title ([FriendsLayout.backArrow]); null: [ink]. */
    val headingIcon: Color? = null,
) {
    companion object {
        val ShenzhenDark = FriendsColors(
            bench = Color(0xFF151C20), surface = Color(0xFF192226), raised = Color(0xFF202B30), inset = Color(0xFF11191D),
            line = Color(173, 201, 207).copy(alpha = 0.12f), lineStrong = Color(173, 201, 207).copy(alpha = 0.22f),
            ink = Color(0xFFEDF2F3), secondary = Color(0xFFA8BABF), muted = Color(0xFF718990),
            accent = Color(0xFF74DFB7), accentWash = Color(109, 221, 176).copy(alpha = 0.09f), accentInk = Color(0xFF102B22),
            error = Color(0xFFFFB2A3),
        )
        val ShenzhenLight = FriendsColors(
            bench = Color(0xFFF3F6F6), surface = Color(0xFFF7F9F9), raised = Color.White, inset = Color(0xFFE8EEEE),
            line = Color(32, 64, 76).copy(alpha = 0.12f), lineStrong = Color(32, 64, 76).copy(alpha = 0.22f),
            ink = Color(0xFF1A3039), secondary = Color(0xFF4F6871), muted = Color(0xFF6B8189),
            accent = Color(0xFF197655), accentWash = Color(32, 136, 97).copy(alpha = 0.08f), accentInk = Color.White,
            error = Color(0xFFA63221),
        )
    }
}

/** Friends' type: a CSS font family, the body text size, and a factor for every other size. */
@Immutable
data class FriendsType(
    /** A CSS font-family list; the WebView can use the system's fonts (sans-serif, serif, monospace). */
    val fontFamily: String = "-apple-system, BlinkMacSystemFont, \"Segoe UI\", sans-serif",
    val monoFamily: String = "\"IBM Plex Mono\", \"SFMono-Regular\", Consolas, monospace",
    /** The panel's body text; null: 12.5 dp, 14 dp on phones. */
    val fontSize: Dp? = null,
    /** Subtitles, times and badges grow by this; null: [fontSize] / 14 dp (1 without a [fontSize]). */
    val fontScale: Float? = null,
    /** The list's title ("Friends"), as the app's screen titles; null: 13 dp × [fontScale], bold. */
    val headingSize: Dp? = null,
    val headingWeight: Int? = null,
    /** A list row's name; null: the body size, 600. */
    val rowTitleSize: Dp? = null,
    val rowTitleWeight: Int? = null,
    /** Buttons and tabs; null: 12 dp × [fontScale] (buttons), the body size (tabs), 550. */
    val labelSize: Dp? = null,
    val labelWeight: Int? = null,
    /** Names, titles and other bold words; null: 600 to 650 as Shenzhen 3D has them. */
    val strongWeight: Int? = null,
    /** What is typed in fields and the message field on phones; null: 16 dp × [fontScale]. */
    val fieldSize: Dp? = null,
)

/** Friends' corners. */
@Immutable
data class FriendsShapes(
    /** Tags, mentions, thumbnails. */
    val xs: Dp = 4.dp,
    /** Buttons, fields, tabs. */
    val s: Dp = 6.dp,
    /** Rows, menus, cards, the message field. */
    val m: Dp = 8.dp,
    /** Files in a conversation, dialogs, the native sheets' buttons. */
    val l: Dp = 10.dp,
    /** The dropdown; the native sheets' top corners. */
    val xl: Dp = 12.dp,
    /** Pills, round buttons, badges: a large value keeps them round. */
    val pill: Dp = 999.dp,
    val avatar: FriendsAvatarShape = FriendsAvatarShape.Circle,
    /** Message bubbles; null: [xl]. */
    val bubble: Dp? = null,
    /** Text fields; null: [s]. */
    val field: Dp? = null,
    /** The list's search field; null: [field]. */
    val search: Dp? = null,
    /** Tabs (the ends of segmented ones); null: [s]. */
    val tab: Dp? = null,
    /** Buttons, the panel's and the native sheets'; null: [s]. */
    val button: Dp? = null,
    /** Cards and banners; null: [m]. */
    val card: Dp? = null,
    /** Confirmations; null: [l]. */
    val dialog: Dp? = null,
    /** A row's menu; null: [m]. */
    val menu: Dp? = null,
    /** The message field; null: [m]. */
    val composer: Dp? = null,
)

enum class FriendsAvatarShape { Circle, Rounded, Square }

/** Compact: Shenzhen 3D's desktop sizes. Comfortable: taller rows, headers and controls, for touch. */
enum class FriendsDensity { Compact, Comfortable }

/** Friends' layout sizes; null keeps the density's. */
@Immutable
data class FriendsLayout(
    val density: FriendsDensity = FriendsDensity.Compact,
    /** A list row's least height. */
    val rowHeight: Dp? = null,
    /** Inside a list row. */
    val rowPadding: Dp? = null,
    /** A page's header (back, title). */
    val headerHeight: Dp? = null,
    /** Buttons and tabs. */
    val controlHeight: Dp? = null,
    /** Search and text fields. */
    val fieldHeight: Dp? = null,
    /** Shadows under menus, popovers and floating buttons; false for a flat app. */
    val elevation: Boolean = true,
    /** Friends/Nearby as separate tabs, or one segmented control. */
    val tabs: FriendsTabs = FriendsTabs.Plain,
    /** Settings' on/off rows: checkboxes, or switches. */
    val toggles: FriendsToggles = FriendsToggles.Checkbox,
    /** Inside text fields, left and right. */
    val fieldPadding: Dp? = null,
    /** The list's search field; null: [fieldHeight]. */
    val searchHeight: Dp? = null,
    /** Inside the search field, left and right; null: [fieldPadding]. */
    val searchPadding: Dp? = null,
    /** Tabs; null: [controlHeight]. */
    val tabHeight: Dp? = null,
    /** Buttons; null: [controlHeight] (the touch size on phones). */
    val buttonHeight: Dp? = null,
    /** Inside buttons, left and right. */
    val buttonPadding: Dp? = null,
    /** The list's title bar; null: as tall as its text. */
    val headingHeight: Dp? = null,
    /** The list's title, from the sides. */
    val headingPadding: Dp? = null,
    /** The list's side margins (search, tabs, cards, footer); null: 12 dp. */
    val gutter: Dp? = null,
    /** Around the list's rows; null: 6 dp. */
    val rowsGutter: Dp? = null,
    /** Inside cards and banners. */
    val cardPadding: Dp? = null,
    /** Inside confirmations. */
    val dialogPadding: Dp? = null,
    /** The message field's least height; null: 30 dp. */
    val composerHeight: Dp? = null,
    /** A conversation's search field; null: 26 dp. */
    val conversationSearchHeight: Dp? = null,
    /** A magnifier at the start of the list's search field. */
    val searchIcon: Boolean = false,
    /** The magnifier; null: 20 dp. */
    val searchIconSize: Dp? = null,
    /** Between the magnifier and the text; null: 10 dp. */
    val searchIconGap: Dp? = null,
    /**
     * A back arrow before the list's title, as an app's own top bar has: tapping it does what the system's Back does
     * there (FriendsPanel's onClose, or the app's own Back when [FriendsPanelOptions.handleBack] is false).
     */
    val backArrow: Boolean = false,
)

/** Plain: two tabs, the selected one tinted (Shenzhen 3D). Segmented: one outlined control (Material's segmented buttons). */
enum class FriendsTabs { Plain, Segmented }

/** Settings' on/off rows end in a checkbox (Shenzhen 3D) or a switch (an Android app's settings). */
enum class FriendsToggles { Checkbox, Switch }

internal fun Color.css(): String {
    val r = Math.round(red * 255); val g = Math.round(green * 255); val b = Math.round(blue * 255)
    return if (alpha >= 0.999f) String.format(Locale.ROOT, "#%02x%02x%02x", r, g, b)
    else String.format(Locale.ROOT, "rgba(%d,%d,%d,%s)", r, g, b, num(alpha))
}

internal fun Dp.css(): String = num(value) + "px"

private fun num(v: Float): String {
    val s = String.format(Locale.ROOT, "%.3f", v).trimEnd('0').trimEnd('.')
    return if (s.isEmpty() || s == "-0") "0" else s
}
