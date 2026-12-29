package org.telegram.friends

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.LocalActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.compose.LifecycleResumeEffect
import androidx.lifecycle.lifecycleScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

class UpdateActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        setContent {
            TelegramTheme {
                Surface(Modifier.fillMaxSize()) {
                    Box(Modifier.safeDrawingPadding()) { UpdateScreen { finish() } }
                }
            }
        }
    }
}

@Composable
internal fun UpdateLink(open: () -> Unit) {
    val state by Updates.state.collectAsState()
    SettingsRow("App updates", R.drawable.msg_download, Tile.GRAY,
        if (state.ready) "Install" else if (state.release != null) "Available" else "Build ${BuildConfig.VERSION_CODE}".asLabel(), open = open)
}

private fun size(bytes: Long) = android.icu.text.NumberFormat.getInstance().apply { maximumFractionDigits = if (bytes < 10_000_000) 1 else 0 }
    .format(bytes / 1_000_000.0) + " MB"

/** "34 MB of 56 MB · 3.2 MB/s · about 2 minutes left". Speed and time only once they are measured. */
private fun downloading(pace: Pace, whole: Long): String {
    val so = "${size(pace.got)} of ${size(whole)}"
    if (pace.still) return "$so\nNothing is arriving right now. Still trying."
    val speed = pace.speed?.takeIf { it > 0 } ?: return so
    val minutes = (whole - pace.got) / speed / 60 + 1
    val left = if (minutes == 1L) "less than a minute left" else if (minutes < 60) "about $minutes minutes left" else "more than an hour left"
    return "$so · " + (if (speed >= 100_000) "${size(speed)}/s" else "${maxOf(1, speed / 1000)} kB/s") + " · $left"
}

@Composable
internal fun UpdateScreen(back: (() -> Unit)? = null) {
    val activity = LocalActivity.current ?: return
    val state by Updates.state.collectAsState()
    val automatic by Updates.auto.collectAsState()
    LifecycleResumeEffect(state) {
        val again = lifecycleScope.launch {
            if (!state.resumes) return@launch
            delay(15_000)
            Updates.again()
        }
        onPauseOrDispose { again.cancel() }
    }
    val colors = MaterialTheme.colorScheme
    Column(Modifier.fillMaxSize().background(colors.surface)) {
        Header("App updates", back = back)
        Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal = 20.dp)) {
            Spacer(Modifier.height(24.dp))
            Text("SZ Chat", fontWeight = FontWeight.Medium, fontSize = 21.sp)
            Text("Build ${BuildConfig.VERSION_CODE}".asLabel(), color = colors.onSurfaceVariant, fontSize = 15.sp)
            Spacer(Modifier.height(22.dp))
            if (state.message != "Check for updates") {
                Text(state.message, color = colors.primary, fontSize = 17.sp, fontWeight = FontWeight.Medium)
            }
            state.release?.let { release ->
                Text(if (state.ready) "Build ${release.build}" else "Build ${release.build} · ${android.text.format.Formatter.formatShortFileSize(activity, state.size ?: release.size)}",
                    fontSize = 15.sp, modifier = Modifier.padding(vertical = 6.dp))
                if (release.notes.isNotBlank()) Text(release.notes, color = colors.onSurfaceVariant, fontSize = 15.sp)
            }
            if (state.busy) {
                val progress = state.progress
                val bar = Modifier.fillMaxWidth().padding(vertical = 18.dp)
                if (progress == null) LinearProgressIndicator(modifier = bar)
                else LinearProgressIndicator(progress = { progress }, modifier = bar)
                state.pace?.let { Text(downloading(it, (state.size ?: state.release?.size) ?: it.got), Modifier.padding(bottom = 18.dp),
                    color = colors.onSurfaceVariant, fontSize = 15.sp) }
            } else {
                val begun = state.pace?.takeIf { it.got > 0 && !state.ready }
                val so = listOfNotNull(begun?.let { "${size(it.got)} of ${size((state.size ?: state.release?.size) ?: it.got)} are here." },
                    if (!state.resumes) null else if (begun != null) "The rest follows by itself." else "It starts again by itself.")
                if (so.isNotEmpty()) Text(so.joinToString(" "), Modifier.padding(top = 10.dp), color = colors.onSurfaceVariant, fontSize = 15.sp)
                val onCall = Updates.activeCall()
                if (state.ready && onCall) Text("Finish your call to install.", fontSize = 15.sp)
                if (state.release != null) {
                    Button(modifier = Modifier.fillMaxWidth().padding(top = 14.dp), enabled = !state.ready || !onCall,
                        onClick = { if (state.ready) Updates.install(activity) else Updates.manual(true) }) {
                        Text(if (state.ready) "Install update" else if (state.resumes) "Continue now" else if (begun != null) "Continue download" else "Download update")
                    }
                }
                TextButton(onClick = { Updates.manual() }, modifier = Modifier.padding(vertical = 8.dp).findable("Check for updates")) {
                    Text("Check for updates")
                }
            }
            HorizontalDivider()
            Row(Modifier.findable("Auto-download").fillMaxWidth().heightIn(min = 62.dp).toggleable(automatic, role = Role.Switch,
                onValueChange = Updates::automatic), verticalAlignment = Alignment.CenterVertically) {
                Text("Auto-download", Modifier.weight(1f), fontSize = 17.sp)
                Switch(checked = automatic, onCheckedChange = null)
            }
            Text("Checks for updates once a day.",
                color = colors.onSurfaceVariant, fontSize = 14.sp, lineHeight = 20.sp)
        }
    }
}
