package org.telegram.friends

import android.view.animation.DecelerateInterpolator
import androidx.compose.animation.core.CubicBezierEasing
import androidx.compose.animation.core.Easing
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.Shapes
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

// The measures, colors and motions of Telegram for Android, for all screens. They are copied from its source
// (13.4.6); the name behind each is where to find it there. Take a value from here instead of writing a number.

/** A color by day and by night. */
internal class Tone(day: Long, night: Long) {
    val day = Color(day)
    val night = Color(night)
    val now: Color @Composable @ReadOnlyComposable get() = if (LocalAppearance.current.dark) night else day
}

/** The colors, by the names they have in Telegram's themes. */
internal object Tones {
    val accent = Tone(0xFF229AF0, 0xFF229AF0) // chat_messagePanelSend
    val danger = Tone(0xFFCC2929, 0xFFEE686F) // text_RedRegular
    val divider = Tone(0xFFE6E6E6, 0xFF000000)
    val pressed = Tone(0x0F000000, 0x0DFFFFFF) // listSelector

    // The bar on top.
    val barIcon = Tone(0xFF404E56, 0xFFFFFFFF) // actionBarDefaultIcon
    val barTitle = Tone(0xFF333333, 0xFFFFFFFF) // actionBarDefaultTitle
    val barSubtitle = Tone(0xFF79817E, 0x73F2F2F2) // actionBarDefaultSubtitle
    val barStatus = Tone(0xFF0785D9, 0xFF74BDF9) // chat_status

    // Pages with cards, as the settings are.
    val page = Tone(0xFFF1F1F3, 0xFF000000) // windowBackgroundGray
    val card = Tone(0xFFFFFFFF, 0xFF181819) // windowBackgroundWhite
    val text = Tone(0xFF333333, 0xFFFFFFFF) // windowBackgroundWhiteBlackText
    val textGray = Tone(0xFF808384, 0x6EFFFFFF) // windowBackgroundWhiteGrayText
    val textNote = Tone(0xFF808080, 0xFF6A6A6A) // windowBackgroundWhiteGrayText4
    val heading = Tone(0xFF298ACF, 0xFF6CB6F8) // windowBackgroundWhiteBlueHeader
    val value = Tone(0xFF238AE3, 0xFF64B5EF) // windowBackgroundWhiteBlueText
    val rowIcon = Tone(0xFF1A1D21, 0xFF7D7D7D) // windowBackgroundWhiteGrayIcon
    val switchOff = Tone(0xFFA6ADB3, 0xFF606060) // switchTrack
    val switchOn = Tone(0xFF229AF0, 0xFF459CE3) // switchTrackChecked

    val profileButton = Tone(0xFF000000, 0xFFFFFFFF) // ProfileActionsView, sign and word

    // The list of chats.
    val chatName = Tone(0xFF1A1D21, 0xFFF1F1F1) // chats_name
    val chatMessage = Tone(0xFF75787A, 0xFF828282) // chats_message
    val chatSender = Tone(0xFF298ACF, 0xFFEBEBEB) // chats_nameMessage
    val chatAttachment = Tone(0xFF2E8CCF, 0xFF828282) // chats_attachMessage
    val chatDraft = Tone(0xFAE32246, 0xD9FC474A) // chats_draft
    val chatAction = Tone(0xFF2E8CCF, 0xFF64AFE9) // chats_actionMessage
    val chatDate = Tone(0xFF848688, 0xFF787878) // chats_date
    val chatCheck = Tone(0xFF1A9FEF, 0xFF46ADF3) // chats_sentCheck, chats_sentReadCheck
    val chatClock = Tone(0x7B96B4C6, 0xFF6E6E6E) // chats_sentClock
    val chatBadge = Tone(0xFF24AEF7, 0xFF399EF3) // chats_unreadCounter
    val chatBadgeMuted = Tone(0xFFBEC3C7, 0xFF454545) // chats_unreadCounterMuted
    val chatMute = Tone(0xFFBDC1C4, 0xFF555555) // chats_muteIcon
    val chatPin = Tone(0xFF919294, 0xFF646464) // chats_pinnedIcon
    val chatPinned = Tone(0x06000000, 0x0BFFFFFF) // chats_pinnedOverlay
    val chatSelected = Tone(0x0F000000, 0x0FFFFFFF) // chats_tabletSelectedOverlay
    val chatArchive = Tone(0xFF53A6F3, 0xFF458AD2) // chats_archiveBackground
    val folderBadge = Tone(0xFF7F878E, 0xFF55585D) // ours
    val check = Tone(0xFF5EC245, 0xFF5EC245) // checkbox
    val chatOnline = Tone(0xFF29A8E7, 0xFF37A4F9) // chats_onlineCircle
    val pencil = Tone(0xFF4DA0EB, 0xFF229AF0) // featuredStickers_addButton

    // Bubbles. By day the incoming one is white, as in the theme Classic, because our background has a color:
    // the gray one of the theme Day belongs on its white background.
    val bubbleIn = Tone(0xFFFFFFFF, 0xFF1F2123) // chat_inBubble
    val bubbleOut = Tone(0xFF2D7ED5, 0xFF366CAF) // chat_outBubble
    val messageIn = Tone(0xFF000000, 0xFFFAFAFA) // chat_messageTextIn
    val messageOut = Tone(0xFFFFFFFF, 0xFFFAFAFA) // chat_messageTextOut
    val linkIn = Tone(0xFF127ACA, 0xFF79C4FC) // chat_messageLinkIn
    val linkOut = Tone(0xFFFFFFFF, 0xFFAEDFFF) // chat_messageLinkOut
    val timeIn = Tone(0xFF939599, 0xFF7D7F81) // chat_inTimeText
    val timeOut = Tone(0xFFC7E6FF, 0xFF94D3F6) // chat_outTimeText
    val checkOut = Tone(0xF5FFFFFF, 0xE1C9F0FF) // chat_outSentCheck, chat_outSentCheckRead
    val clockOut = Tone(0x70FFFFFF, 0xFF99C9EF) // chat_outSentClock
    val quoteIn = Tone(0xFF3E91E0, 0xFF79C4FC) // chat_inReplyLine
    val quoteOut = Tone(0xFFFFFFFF, 0xFF7ECEFF) // chat_outReplyLine
    val quoteNameIn = Tone(0xFF3186DF, 0xFF79C4FC) // chat_inReplyNameText
    val quoteNameOut = Tone(0xFFFFFFFF, 0xFF9FD9FF) // chat_outReplyNameText
    val messageSelected = Tone(0x08000000, 0x2A5F9DE3) // chat_selectedBackground

    /** The names of people in a group, in Telegram's order: red, orange, violet, green, cyan, blue, pink. */
    val people = listOf(Tone(0xFFCC5049, 0xFFE88878), Tone(0xFFD67722, 0xFFE8AB5A), Tone(0xFF836FE6, 0xFF8C8DEA),
        Tone(0xFF40A920, 0xFF7DD071), Tone(0xFF309EBA, 0xFF53CCC6), Tone(0xFF2586D6, 0xFF5CADEA), Tone(0xFFCB4F86, 0xFFE8749A))

    // A chat around its bubbles.
    val chatPage = Tone(0xFFD8EBDE, 0xFF0F0F10) // chat_wallpaper; ours by day
    val chatPageEnd = Tone(0xFFC3DFE7, 0xFF0F0F10)
    val service = Tone(0xF4FFFFFF, 0x96373737) // chat_serviceBackground
    val serviceText = Tone(0xFF383838, 0xFFFFFFFF) // chat_serviceText
    val topPanel = Tone(0xFFFFFFFF, 0xFF1A1A1B) // chat_topPanelBackground
    val field = Tone(0xFFFFFFFF, 0xFF1E1E1F) // chat_messagePanelBackground
    val fieldText = Tone(0xFF000000, 0xFFFFFFFF) // chat_messagePanelText
    val fieldHint = Tone(0xFF858A84, 0x64FFFFFF) // chat_messagePanelHint
    val fieldIcon = Tone(0xFF8E959B, 0x64FFFFFF) // chat_messagePanelIcons
    val roundButton = Tone(0xFFFFFFFF, 0xFF212122) // chat_goDownButton
    val roundBadge = Tone(0xFF229AF0, 0xFF51AAEE) // chat_goDownButtonCounterBackground
    val glass = Tone(0xFFFFFFFF, 0xFF232324) // glass_targetMainTabs, at Glass.ALPHA
    val glassIcon = Tone(0x991B2227, 0xA0FFFFFF) // glass_defaultIcon

    // The bar at the bottom. The original has no colors of its own for the night there.
    val tab = Tone(0xFF1A1D21, 0xFFFFFFFF) // glass_tabUnselected
    val tabChosen = Tone(0xFF1A91E6, 0xFF51AAEE) // glass_tabSelected

    // Menus and dialogs.
    val menu = Tone(0xFFFFFFFF, 0xFF282829) // actionBarDefaultSubmenuBackground
    val menuText = Tone(0xFF1A1D21, 0xFFFFFFFF) // actionBarDefaultSubmenuItem, ...Icon
    val menuGap = Tone(0xFFF5F5F5, 0xFF1E1E1F) // actionBarDefaultSubmenuSeparator
    val dialog = Tone(0xFFFFFFFF, 0xFF1E1E1E) // dialogBackground
    val dialogText = Tone(0xFF1A1D21, 0xFFF6F6F6) // dialogTextBlack
    val dialogGray = Tone(0xFF757575, 0xFF7D7D7D) // dialogTextGray2
    val dialogButton = Tone(0xFF2A90EC, 0xFF64B5EF)
    val dialogDanger = Tone(0xFFE6555E, 0xFFEE686F) // text_RedBold
}

/** The two colors of the tile behind an icon in the settings, from top to bottom (IconBackgroundColors). */
internal enum class Tile(top: Long, bottom: Long) {
    BLUE(0xFF1CA5ED, 0xFF1488E1), DEEP_BLUE(0xFF4F85F6, 0xFF3568E8), ORANGE(0xFFF09F1B, 0xFFE18A11),
    DEEP_ORANGE(0xFFF28B31, 0xFFE26314), GREEN(0xFF55CA47, 0xFF27B434), RED(0xFFF45255, 0xFFDF3955),
    CYAN(0xFF32C0CE, 0xFF1D9CC6), PURPLE(0xFFC46EF4, 0xFF9F55DF), GRAY(0xFF8699AA, 0xFF6E8397);

    val top = Color(top)
    val bottom = Color(bottom)
}

/** The measures. */
internal object Sizes {
    val bar = 56.dp // ActionBar

    // A chat in the list (DialogCell). All tops are from the top of the row.
    val chatRow = 70.dp
    val chatPicture = 52.dp
    val chatPictureStart = 11.dp
    val chatTextStart = 76.dp
    val chatTextEnd = 15.dp
    val chatNameTop = 14.dp
    val chatMessageTop = 39.dp
    val chatTimeTop = 16.dp
    val chatBadgeTop = 38.dp
    val chatBadge = 20.7.dp
    val chatBadgePad = 6.3.dp

    // A person in a list (UserCell).
    val personRow = 58.dp
    val personPicture = 46.dp
    val personTextStart = 57.dp // from the left edge of the picture

    // Cards on a gray page (RecyclerListView.setSections, TextCell, TextDetailCell).
    val cardSide = 12.dp
    val cardGap = 12.dp
    val search = 40.dp // FragmentSearchField
    val cardCorner = 16.dp
    val row = 50.dp
    val rowTwoLines = 60.dp
    val rowSide = 18.dp
    val tile = 28.dp
    val tileCorner = 10.dp
    val tileIcon = 24.dp
    val tileText = 18.dp // between the tile and the text
    val ownPicture = 90.dp // SettingsActivity
    val profilePicture = 96.dp // ProfileActivity
    val profileButton = 54.dp // ProfileActionsView, the tile without the room around it

    // The floating parts of a chat (ChatActivity, BlurredBackgroundDrawable).
    val capsule = 46.dp
    val capsuleCorner = 23.dp
    val capsuleGap = 6.dp
    val headerPicture = 42.dp
    val headerTextStart = 49.7.dp // from the left edge of the picture
    val field = 44.dp // ChatActivityEnterView
    val fieldCorner = 22.dp
    val fieldBottom = 9.dp
    val fieldSide = 7.dp
    val roundButton = 44.dp // ChatActivityBlurredRoundButton
    val dateLinePad = 7.dp // ChatActionCell, above and below the text

    // Bubbles (MessageDrawable, ChatMessageCell).
    val bubbleCorner = 17.dp
    val bubbleNear = 6.dp

    // The bar at the bottom (DialogsActivity.MAIN_TABS_...) and the pencil (FragmentFloatingButton).
    val tabs = 56.dp
    val tabsGap = 8.dp
    val pencil = 48.dp
    val pencilEnd = 20.dp
    val pencilBottom = 14.dp

    // Menus and dialogs (ActionBarMenuSubItem, AlertDialog).
    val menuCorner = 12.dp
    val menuRow = 48.dp
    val menuSide = 18.dp
    val menuIcon = 24.dp
    val menuText = 43.dp // from the left edge of the icon
    val dialogCorner = 20.dp
    val dialogWidth = 356.dp
    val dialogSide = 24.dp
    val dialogButton = 40.dp
}

/** How see-through the floating parts are where the background behind them is blurred. */
internal object Glass { const val ALPHA = .85f }

/** The text styles. Sizes grow with the text size of the phone. */
internal object Texts {
    /** Telegram's bold for names, titles and headings. */
    val strong = FontWeight.Medium

    private fun plain(size: TextUnit) = TextStyle(fontSize = size, letterSpacing = 0.sp)
    private fun strong(size: TextUnit) = TextStyle(fontSize = size, letterSpacing = 0.sp, fontWeight = strong)

    val barTitle = strong(20.sp)
    val barSubtitle = plain(14.sp)
    val headerTitle = strong(17.5.sp) // in a chat
    val headerSubtitle = plain(13.5.sp)
    val chatName = strong(17.sp)
    val chatMessage = plain(16.sp)
    val chatTime = plain(12.sp)
    val chatBadge = strong(13.sp)
    val personName = strong(16.sp)
    val personDetail = plain(15.sp)
    val letter = strong(22.sp) // beside a section of contacts
    val profileName = strong(19.6.sp) // ProfileActivity
    val profileButton = strong(11.sp)
    val callName = plain(28.sp) // VoIPFragment
    val callStatus = plain(15.sp)
    val callButton = plain(12.sp)
    val heading = strong(14.sp)
    val search = plain(15.sp) // FragmentSearchField
    val row = plain(16.sp)
    val rowDetail = plain(13.sp)
    val note = plain(14.sp)
    val dateLine = strong(14.sp)
    val messageTime = plain(12.sp)
    val dialogTitle = strong(20.sp)
    val dialogButton = strong(16.sp)
}

/** The motions: how long, and along which curve. Durations are in milliseconds. */
internal object Motion {
    val easeOutQuint = CubicBezierEasing(.23f, 1f, .32f, 1f)
    val easeOutBack = CubicBezierEasing(.34f, 1.56f, .64f, 1f)
    val standard = CubicBezierEasing(.25f, .1f, .25f, 1f) // CubicBezierInterpolator.DEFAULT
    fun decelerate(factor: Float): Easing = DecelerateInterpolator(factor).let { curve -> Easing(curve::getInterpolation) }

    const val PAGE_MS = 150 // ActionBarLayout, with decelerate(1.5)
    val pageShift = 48.dp
    const val SHOW_MS = 380 // what slides in and out over a list: search, pencil, tabs; with easeOutQuint
    const val SWITCH_MS = 200
    const val SHEET_MS = 250 // with easeOutQuint
}

/** Material's colors for everything that isn't drawn with [Tones] itself. */
internal fun lookColors(dark: Boolean): ColorScheme {
    fun Tone.of() = if (dark) night else day
    val accent = Tones.accent.of()
    return (if (dark) darkColorScheme() else lightColorScheme()).copy(
        primary = accent, onPrimary = Color.White,
        secondary = accent, secondaryContainer = accent.copy(alpha = .13f), onSecondaryContainer = accent,
        primaryContainer = Tones.bubbleOut.of(), onPrimaryContainer = Tones.messageOut.of(),
        surfaceVariant = Tones.bubbleIn.of(),
        surface = Tones.card.of(), background = Tones.card.of(), surfaceTint = Color.Transparent,
        surfaceContainer = Tones.menu.of(), surfaceContainerLow = Tones.dialog.of(), surfaceContainerHigh = Tones.dialog.of(),
        surfaceContainerHighest = Tones.page.of(),
        onSurface = Tones.chatName.of(), onBackground = Tones.chatName.of(), onSurfaceVariant = Tones.chatMessage.of(),
        error = Tones.danger.of(), outlineVariant = Tones.divider.of(),
    )
}

/** Material spreads the letters and the lines of its text. Telegram takes them as the font has them. */
internal val lookType = Typography().run {
    fun TextStyle.tight() = copy(letterSpacing = 0.sp)
    copy(
        displayLarge = displayLarge.tight(), displayMedium = displayMedium.tight(), displaySmall = displaySmall.tight(),
        headlineLarge = headlineLarge.tight(), headlineMedium = headlineMedium.tight(), headlineSmall = headlineSmall.tight(),
        titleLarge = titleLarge.tight(), titleMedium = titleMedium.tight(), titleSmall = titleSmall.tight(),
        // The style of all text that doesn't name another one. Without a height of its own a line is as high as its letters need.
        bodyLarge = bodyLarge.copy(letterSpacing = 0.sp, lineHeight = TextUnit.Unspecified),
        bodyMedium = bodyMedium.tight(), bodySmall = bodySmall.tight(),
        labelLarge = labelLarge.tight(), labelMedium = labelMedium.tight(), labelSmall = labelSmall.tight(),
    )
}

internal val lookShapes = Shapes(extraSmall = RoundedCornerShape(Sizes.menuCorner), extraLarge = RoundedCornerShape(Sizes.dialogCorner))
