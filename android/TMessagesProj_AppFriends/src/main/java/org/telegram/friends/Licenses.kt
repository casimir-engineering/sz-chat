package org.telegram.friends

import android.content.Context
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/** What SZ Chat is made of, and the files in the package with the license of each. */
internal enum class License(val title: String, vararg val files: String) {
    APP("SZ Chat and Telegram for Android", "Telegram-LICENSE.txt"),
    FRIENDS("Shenzhen Friends", "friends-licenses/NOTICE", "friends-licenses/LICENSE"),
    PARTS("Parts of Shenzhen Friends", "friends-licenses/ACKNOWLEDGEMENTS.txt"),
    RUST("Rust libraries", "friends-licenses/CRATE-NOTICES.txt"),
    IROH("iroh", "friends-licenses/iroh-LICENSE-BSD3"),
    NOQ("noq-proto", "friends-licenses/noq-proto-LICENSE-MIT", "friends-licenses/noq-proto-LICENSE-APACHE"),
    TAURI("Tauri plugins", "friends-licenses/Tauri-plugins-LICENSE-MIT.txt", "friends-licenses/Tauri-plugins-LICENSE-APACHE-2.0.txt"),
    JAVA("Java and Kotlin libraries", "library-licenses.txt"),
    SCANNER("Code and ID scanner", "scanner-licenses/NOTICE.txt", "scanner-licenses/zxing.txt", "scanner-licenses/leptonica.txt",
        "scanner-licenses/libjpeg.txt", "scanner-licenses/libpng.txt", "tessdata/LICENSE"),
    BITCHAT("bitchat for Android", "Bitchat-Android-LICENSE.txt"),
    EMOJI("Emoji list", "emoji/LICENSE.txt"),
    ZSTD("Zstandard", "zstd-LICENSE.txt"),
}

@Composable
internal fun LicenseList(back: () -> Unit, open: (License) -> Unit) = SettingsPage("Open-source licenses", back) {
    SettingsCard { for (license in License.entries) SettingsRow(license.title) { open(license) } }
}

@Composable
internal fun LicenseText(license: License, back: () -> Unit) = Column(Modifier.fillMaxSize().background(Tones.card.now)) {
    Header(license.title, back = back)
    val context = LocalContext.current.applicationContext
    val parts by produceState(emptyList<String>(), license) { value = withContext(Dispatchers.IO) { paragraphs(context, license) } }
    SelectionContainer {
        LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 6.dp, bottom = 16.dp + barSpace)) {
            items(parts) { Text(it, Modifier.fillMaxWidth().padding(vertical = 6.dp), fontSize = 13.sp, lineHeight = 18.sp, color = Tones.text.now) }
        }
    }
}

/** The texts have lines for a wide screen. Those of one paragraph are joined, lists stay as they are. */
private fun paragraphs(context: Context, license: License): List<String> = license.files.flatMap { file ->
    context.assets.open(file).bufferedReader().use { it.readText() }.replace("\r", "").replace("\u000c", "").split(Regex("\n[ \t]*\n")).mapNotNull { part ->
        val lines = part.lines().map(String::trim).filter { line -> line.any { it !in "=-" } }
        buildString {
            lines.forEachIndexed { index, line ->
                if (index > 0) append(if (lines[index - 1].length > 55) ' ' else '\n')
                append(line)
            }
        }.ifEmpty { null }
    }
}
