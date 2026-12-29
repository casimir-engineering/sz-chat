package org.telegram.friends

import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

// Pages with cards on gray, as Telegram's settings are: SettingsPage { SettingsCard { SettingsRow(…); SettingsSwitch(…) }; SettingsNote(…) }.

/** Off on pages where the bar on top has no line below it. */
internal val LocalHeaderLine = staticCompositionLocalOf { true }

/** A gray page under [title] that scrolls. Its parts stand 12 apart. [top] stays above them. */
@Composable
internal fun SettingsPage(title: String, back: (() -> Unit)?, actions: @Composable RowScope.() -> Unit = {},
    scroll: ScrollState = rememberScrollState(), top: @Composable () -> Unit = {}, content: @Composable ColumnScope.() -> Unit) =
    Column(Modifier.fillMaxSize().background(Tones.page.now)) {
        CompositionLocalProvider(LocalHeaderLine provides false) { Header(title, back = back, actions = actions) }
        top()
        Column(Modifier.fillMaxWidth().verticalScroll(scroll).padding(bottom = Sizes.cardGap + barSpace),
            verticalArrangement = Arrangement.spacedBy(Sizes.cardGap), content = content)
    }

@Composable
internal fun SettingsCard(modifier: Modifier = Modifier, content: @Composable ColumnScope.() -> Unit) =
    Surface(modifier.fillMaxWidth().padding(horizontal = Sizes.cardSide), shape = RoundedCornerShape(Sizes.cardCorner), color = Tones.card.now,
        contentColor = Tones.text.now) { Column(content = content) }

/** What the rows of a card are about: the first line in it. */
@Composable
internal fun SettingsHeading(text: String) = Text(text, Modifier.findable(text).padding(start = Sizes.rowSide, end = Sizes.rowSide, top = 14.dp, bottom = 6.dp)
    .semantics { heading() }, style = Texts.heading, color = Tones.heading.now)

/** What a card does, below it and outside of it. */
@Composable
internal fun SettingsNote(text: String) = Text(text, Modifier.padding(start = Sizes.cardSide + Sizes.rowSide, end = Sizes.cardSide + Sizes.rowSide, bottom = 4.dp),
    style = Texts.note, color = Tones.textNote.now)

/** The colored tile with a white sign that a row of the settings begins with. */
@Composable
internal fun SettingsTile(icon: Int, tile: Tile) = Box(Modifier.size(Sizes.tile)
    .background(Brush.verticalGradient(listOf(tile.top, tile.bottom)), RoundedCornerShape(Sizes.tileCorner)), Alignment.Center) {
    Icon(painterResource(icon), null, Modifier.size(if (tile == Tile.GRAY) 20.dp else Sizes.tileIcon), tint = Color.White)
}

@Composable
private fun Line(modifier: Modifier, icon: Int?, tile: Tile?, title: String, note: String, color: Color, enabled: Boolean, end: @Composable () -> Unit) =
    Row(modifier.findable(title).fillMaxWidth().heightIn(min = if (note.isBlank()) Sizes.row else Sizes.rowTwoLines).alpha(if (enabled) 1f else .5f)
        .padding(horizontal = Sizes.rowSide, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        if (icon != null) {
            if (tile != null) SettingsTile(icon, tile) else Icon(painterResource(icon), null, Modifier.size(Sizes.tileIcon), tint = if (color == Tones.text.now) Tones.rowIcon.now else color)
            Spacer(Modifier.width(if (tile != null) Sizes.tileText else 20.dp))
        }
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
            Text(title, style = Texts.row, color = color)
            if (note.isNotBlank()) Text(note, style = Texts.rowDetail, color = Tones.textGray.now)
        }
        end()
    }

/** An entry that opens something. With [value], what is chosen there now. */
@Composable
internal fun SettingsRow(title: String, icon: Int? = null, tile: Tile? = null, value: String = "", note: String = "", danger: Boolean = false,
    enabled: Boolean = true, open: () -> Unit) {
    // Large text needs the whole width for the title; what is chosen then stands below it.
    val below = value.isNotBlank() && note.isBlank() && LocalDensity.current.fontScale > 1.3f
    Line(Modifier.clickable(enabled, role = Role.Button, onClick = open), icon, tile, title, if (below) value else note, if (danger) Tones.danger.now else Tones.text.now, enabled) {
        if (value.isNotBlank() && !below) Text(value, Modifier.padding(start = 12.dp), style = Texts.row, color = Tones.value.now)
    }
}

@Composable
internal fun SettingsSwitch(title: String, value: Boolean, icon: Int? = null, tile: Tile? = null, note: String = "", enabled: Boolean = true, set: (Boolean) -> Unit) =
    Line(Modifier.toggleable(value, enabled = enabled, role = Role.Switch, onValueChange = set), icon, tile, title, note, Tones.text.now, enabled) {
        Spacer(Modifier.width(12.dp))
        Switch(value, onCheckedChange = null)
    }

/** The line between two rows of a card. It begins where their texts begin. */
@Composable
internal fun SettingsLine(tiles: Boolean = false) =
    HorizontalDivider(Modifier.padding(start = if (tiles) Sizes.rowSide + Sizes.tile + Sizes.tileText else Sizes.rowSide), Dp.Hairline, Tones.divider.now)
