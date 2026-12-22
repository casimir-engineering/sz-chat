package org.telegram.friends

import android.os.Bundle
import android.view.WindowManager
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

class UpdateActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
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
    Row(Modifier.fillMaxWidth().clickable(onClick = open).heightIn(min = 58.dp).padding(horizontal = 18.dp),
        verticalAlignment = Alignment.CenterVertically) {
        Icon(painterResource(R.drawable.msg_download), null, Modifier.size(26.dp), tint = MaterialTheme.colorScheme.primary)
        Text("App updates", Modifier.weight(1f).padding(start = 20.dp), fontSize = 17.sp)
        Text(if (state.ready) "Install" else if (state.release != null) "Available" else "Build ${BuildConfig.VERSION_CODE}",
            color = MaterialTheme.colorScheme.primary, fontSize = 15.sp)
    }
    HorizontalDivider(Modifier.padding(start = 64.dp), thickness = 0.5.dp)
}

@Composable
internal fun UpdateScreen(back: (() -> Unit)? = null) {
    val activity = LocalActivity.current ?: return
    val state by Updates.state.collectAsState()
    val automatic by Updates.auto.collectAsState()
    val colors = MaterialTheme.colorScheme
    Column(Modifier.fillMaxSize().background(colors.surface)) {
        Header("App updates", back = back)
        Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal = 20.dp)) {
            Spacer(Modifier.height(24.dp))
            Text("SZ Chat", fontWeight = FontWeight.Medium, fontSize = 21.sp)
            Text("Build ${BuildConfig.VERSION_CODE}", color = colors.onSurfaceVariant, fontSize = 15.sp)
            Spacer(Modifier.height(22.dp))
            if (state.message != "Check for updates") {
                Text(state.message, color = colors.primary, fontSize = 17.sp, fontWeight = FontWeight.Medium)
            }
            state.release?.let { release ->
                Text("Build ${release.build} · ${android.text.format.Formatter.formatShortFileSize(activity, release.size)}",
                    fontSize = 15.sp, modifier = Modifier.padding(vertical = 6.dp))
                if (release.notes.isNotBlank()) Text(release.notes, color = colors.onSurfaceVariant, fontSize = 15.sp)
            }
            if (state.busy) {
                val progress = state.progress
                val bar = Modifier.fillMaxWidth().padding(vertical = 18.dp)
                if (progress == null) LinearProgressIndicator(modifier = bar)
                else LinearProgressIndicator(progress = { progress }, modifier = bar)
            } else {
                val onCall = Updates.activeCall()
                if (state.ready && onCall) Text("Finish your call to install.", fontSize = 15.sp)
                if (state.release != null) {
                    Button(modifier = Modifier.fillMaxWidth().padding(top = 14.dp), enabled = !state.ready || !onCall,
                        onClick = { if (state.ready) Updates.install(activity) else Updates.manual(true) }) {
                        Text(if (state.ready) "Install update" else "Download update")
                    }
                }
                TextButton(onClick = { Updates.manual() }, modifier = Modifier.padding(vertical = 8.dp)) {
                    Text("Check for updates")
                }
            }
            HorizontalDivider()
            Row(Modifier.fillMaxWidth().heightIn(min = 62.dp).toggleable(automatic, role = Role.Switch,
                onValueChange = Updates::automatic), verticalAlignment = Alignment.CenterVertically) {
                Text("Auto-download", Modifier.weight(1f), fontSize = 17.sp)
                Switch(checked = automatic, onCheckedChange = null)
            }
            Text("Checks daily and when a friend has a newer release. If GitHub is unavailable, SZ Chat tries verified mirrors.",
                color = colors.onSurfaceVariant, fontSize = 14.sp, lineHeight = 20.sp)
        }
    }
}
