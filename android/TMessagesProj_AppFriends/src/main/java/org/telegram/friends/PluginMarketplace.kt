package org.telegram.friends

import android.content.Context
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue

internal const val BITCHAT_PUBLIC_NOTICE = "Your nickname and messages are public. Nicknames are unverified. " +
    "Other devices can save public messages and relay them beyond Bluetooth range."
internal const val BITCHAT_FOREGROUND_NOTICE =
    "You stay joined when switching tabs. Tap Leave to disconnect while SZ Chat is open."

internal enum class BundledPlugin(val title: String, val summary: String, val icon: Int) {
    BITCHAT("bitchat", "Public chat over nearby Bluetooth", R.drawable.msg_link)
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
internal fun MarketplaceScreen(marketplace: PluginMarketplace, back: () -> Unit, open: (BundledPlugin) -> Unit) {
    SettingsPage("Plugins", back) {
        SettingsCard {
            BundledPlugin.entries.forEach { plugin ->
                SettingsRow(plugin.title, plugin.icon, Tile.PURPLE,
                    value = when {
                        marketplace.bitchatEnabled -> "Enabled"
                        marketplace.bitchatInstalled -> "Disabled"
                        else -> ""
                    },
                    note = plugin.summary) { open(plugin) }
            }
        }
    }
}

@Composable
internal fun PluginDetail(plugin: BundledPlugin, marketplace: PluginMarketplace, back: () -> Unit,
                          setEnabled: (Boolean) -> Unit) {
    SettingsPage(plugin.title, back) {
        SettingsCard { SettingsHeading(plugin.summary) }
        SettingsNote(BITCHAT_PUBLIC_NOTICE)
        SettingsNote("bitchat uses its own nickname and keeps your SZ Chat account separate.")
        SettingsNote("Open the bitchat tab and tap Join to start. Help people nearby has its own settings.")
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
