package org.telegram.friends

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

@Composable
internal fun PublisherControls(video: CallVideo) {
    val directory = video.sources
    if (directory.available.isEmpty()) return
    val selected = directory.selected
    val pending = directory.available.firstOrNull { it.id == directory.focus }
    val display = selected ?: pending
    var choosing by remember(video) { mutableStateOf(false) }
    val choices = directory.available.size > 1 || directory.focus.isNotEmpty()
    val consent = video.offer
    Row(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 7.dp)
        .background(Color.White.copy(.12f), CircleShape).padding(horizontal = 7.dp, vertical = 3.dp),
        verticalAlignment = Alignment.CenterVertically) {
        Row(Modifier.weight(1f).heightIn(min = 48.dp)
            .then(if (choices) Modifier.clickable(role = Role.Button) { choosing = true }
                .semantics { contentDescription = "Choose video" } else Modifier)
            .padding(start = 8.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            Icon(painterResource(if (display?.kind == Source.Screen) R.drawable.msg_screencast
                else R.drawable.msg_videocall), null, Modifier.size(21.dp), tint = Color.White)
            Spacer(Modifier.width(9.dp))
            Column(Modifier.weight(1f)) {
                Text(display?.name ?: "Group video", color = Color.White, fontSize = 15.sp,
                    fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                val detail = display?.label ?: "Waiting for video"
                Text(if (choices) "$detail · ${directory.available.size} available" else detail,
                    color = Color.White.copy(.86f), maxLines = 1, fontSize = 12.sp)
            }
            if (choices) Text("▾", Modifier.padding(end = 7.dp), color = Color.White, fontSize = 19.sp)
        }
        if (selected != null && !video.viewing && consent.publisher == selected.id && consent.source == selected.kind) {
            // Cancel a gesture in progress if a different offer replaces it.
            key(consent) {
                Button(onClick = { video.view(consent) }, modifier = Modifier.semantics {
                    liveRegion = LiveRegionMode.Polite
                    contentDescription = "View ${selected.label.lowercase()} from ${selected.name}"
                }, colors = ButtonDefaults.buttonColors(containerColor = Color.White, contentColor = Color(0xFF193956))) {
                    Text("View")
                }
            }
        } else if (selected == null || !video.canReceive) {
            Text("Waiting…", Modifier.padding(end = 8.dp), color = Color.White, fontSize = 13.sp)
        }
    }
    if (video.galleryAvailable && !video.viewing) {
        Row(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 3.dp),
            verticalAlignment = Alignment.CenterVertically) {
            Text("Cameras and screens can switch automatically.", Modifier.weight(1f).padding(end = 6.dp),
                color = Color.White.copy(.86f), fontSize = 13.sp, lineHeight = 17.sp)
            key(directory.available) {
                Button(onClick = { video.viewGroup(directory) },
                    colors = ButtonDefaults.buttonColors(containerColor = Color(0xFF54BAFF), contentColor = Color(0xFF09243C))) {
                    Text("View group video")
                }
            }
        }
    }
    if (choosing) PublisherDialog(directory, directory.focus, { choosing = false }) { video.choose(it) }
}

@Composable
internal fun PublisherDialog(directory: VideoSources, focus: String, dismiss: () -> Unit, choose: (Publisher?) -> Unit) {
    var query by remember { mutableStateOf("") }
    AlertDialog(onDismissRequest = dismiss,
        title = { StaysOverLock(); Text("Choose video") }, text = {
            LazyColumn(Modifier.fillMaxWidth().heightIn(max = 360.dp)) {
                item {
                    PublisherRow(null, focus.isEmpty()) {
                        choose(null)
                        dismiss()
                    }
                }
                item { ListSearch(query, directory.available.size) { query = it } }
                val shown = directory.available.filter { found(query, it.name) }
                if (shown.isEmpty() && directory.available.isNotEmpty()) item { NothingFound() }
                items(shown, key = { it.id }) { option ->
                    PublisherRow(option, focus == option.id) {
                        choose(option)
                        dismiss()
                    }
                }
            }
        }, confirmButton = { TextButton(onClick = dismiss) { Text("Close") } })
}

@Composable
private fun PublisherRow(option: Publisher?, selected: Boolean, choose: () -> Unit) {
    Row(Modifier.fillMaxWidth().selectable(selected, role = Role.RadioButton, onClick = choose)
        .heightIn(min = 56.dp).padding(vertical = 7.dp), verticalAlignment = Alignment.CenterVertically) {
        RadioButton(selected, onClick = null)
        Spacer(Modifier.width(14.dp))
        Column(Modifier.weight(1f)) {
            Text(option?.name ?: "Automatic", maxLines = 2, overflow = TextOverflow.Ellipsis)
            if (option != null) Text(option.label, color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = 13.sp)
        }
    }
}
