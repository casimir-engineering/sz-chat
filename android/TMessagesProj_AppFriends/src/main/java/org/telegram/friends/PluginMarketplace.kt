package org.telegram.friends

import android.content.Context
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.material3.Text
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue

internal const val BITCHAT_PUBLIC_NOTICE = "Your nickname and messages are public. Nicknames are unverified. " +
    "Other devices can save public messages and relay them beyond Bluetooth range."
internal const val BITCHAT_FOREGROUND_NOTICE =
    "You stay joined when switching tabs. Tap Leave to disconnect while SZ Chat is open."

internal enum class BundledPlugin(val title: String, val summary: String) {
    BITCHAT("bitchat", "Public chat over nearby Bluetooth")
}

/** Compact rendering of the upstream public-domain BIT mark. The adjacent title labels it. */
@Composable
internal fun BundledPlugin.Mark(side: Dp) {
    when (this) {
        BundledPlugin.BITCHAT -> Canvas(Modifier.size(side)) {
            drawCircle(Color.Black)
            val unit = size.width / 20f
            fun bar(x: Int, y: Int, w: Int, h: Int, ink: Color = Color.White) =
                drawRect(ink, Offset(x * unit, y * unit), Size(w * unit, h * unit))
            bar(3, 7, 3, 7)
            bar(6, 8, 1, 2)
            bar(6, 11, 1, 2)
            bar(4, 8, 2, 2, Color.Black)
            bar(4, 11, 2, 2, Color.Black)
            bar(8, 7, 3, 1)
            bar(9, 8, 1, 5)
            bar(8, 13, 3, 1)
            bar(12, 7, 5, 1)
            bar(14, 8, 1, 6)
        }
    }
}

/** These choices belong to this installation of the app. */
internal class PluginMarketplace(context: Context) {
    private val preferences = context.getSharedPreferences("bundled_plugins", Context.MODE_PRIVATE)
    var bitchatEnabled by mutableStateOf(preferences.getBoolean("bitchat_enabled", false))
        private set
    var bitchatInstalled by mutableStateOf(preferences.getBoolean("bitchat_installed", bitchatEnabled))
        private set
    var nickname by mutableStateOf(preferences.getString("bitchat_nickname", "").orEmpty())
        private set

    fun changeBitchatEnabled(enabled: Boolean) {
        if (bitchatEnabled == enabled) return
        bitchatEnabled = enabled
        if (enabled) bitchatInstalled = true
        preferences.edit().putBoolean("bitchat_enabled", enabled).putBoolean("bitchat_installed", bitchatInstalled).apply()
    }

    fun rememberNickname(value: String) {
        if (value == nickname) return
        nickname = value
        preferences.edit().putString("bitchat_nickname", value).apply()
    }
}

@Composable
internal fun MarketplaceScreen(marketplace: PluginMarketplace, back: () -> Unit, linkedApps: () -> Unit, open: (BundledPlugin) -> Unit) {
    SettingsPage("Plugins", back) {
        if ("chat.folders" in app.shenzhen.friends.plugin.FriendsHost.helperCapabilities()) SettingsCard {
            SettingsRow("Linked apps", R.drawable.settings_apps, Tile.PURPLE, open = linkedApps)
        }
        SettingsCard {
            BundledPlugin.entries.forEach { plugin ->
                Row(Modifier.fillMaxWidth().clickable(role = Role.Button) { open(plugin) }
                    .findable(plugin.title).heightIn(min = Sizes.rowTwoLines)
                    .padding(horizontal = Sizes.rowSide, vertical = 8.dp),
                    verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Sizes.tileText)) {
                    plugin.Mark(Sizes.tile)
                    Column(Modifier.weight(1f)) {
                        Text(plugin.title, style = Texts.row, color = Tones.text.now)
                        Text(plugin.summary, style = Texts.rowDetail, color = Tones.textGray.now)
                    }
                    if (marketplace.bitchatInstalled) Text(if (marketplace.bitchatEnabled) "Enabled" else "Disabled",
                        style = Texts.row, color = Tones.value.now)
                }
            }
        }
    }
}

@Composable
internal fun PluginDetail(plugin: BundledPlugin, marketplace: PluginMarketplace, back: () -> Unit,
                          setEnabled: (Boolean) -> Unit) {
    SettingsPage(plugin.title, back) {
        SettingsCard {
            Row(Modifier.padding(start = Sizes.rowSide), verticalAlignment = Alignment.CenterVertically) {
                plugin.Mark(Sizes.tile)
                SettingsHeading(plugin.summary)
            }
        }
        SettingsNote(BITCHAT_PUBLIC_NOTICE)
        SettingsNote("bitchat uses its own nickname and keeps your SZ Chat account separate.")
        SettingsNote("Once enabled, go to Chats, scroll the top tabs to bitchat, and tap Join to connect. Help people nearby is a separate relay setting.")
        SettingsNote(BITCHAT_FOREGROUND_NOTICE)
        SettingsCard {
            val action = when {
                marketplace.bitchatEnabled -> "Disable"
                marketplace.bitchatInstalled -> "Enable"
                else -> "Install"
            }
            SettingsRow(action,
                danger = marketplace.bitchatEnabled) { setEnabled(!marketplace.bitchatEnabled) }
        }
    }
}
