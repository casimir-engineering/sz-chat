package org.telegram.friends

import android.content.ClipData
import android.content.ClipboardManager
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.os.Build
import android.widget.Toast
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.shenzhen.friends.plugin.FriendsHost
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** The person's own QR code, from Settings and from Profile. It holds their Friends ID alone, so whoever scans it still has to ask. */
@Composable
internal fun MyCode(close: () -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val list by FriendsHost.list.collectAsState()
    val footer = list?.optJSONObject("footer")
    val id = footer?.string("friends_id").orEmpty()
    val name = footer?.string("name").orEmpty()
    // Until the host has confirmed a new ID it could still become another, so nobody gets to see it.
    val given = id.isNotEmpty() && idReady(footer)
    val note = nativeView("profile")?.optJSONObject("id")?.takeIf { it.string("state") in setOf("waiting", "setting_up") }?.string("note").orEmpty()
    val code by key(id, given) { produceState<Bitmap?>(null) {
        if (given) value = withContext(Dispatchers.Default) { runCatching { friendsIdBitmap(id) }.getOrNull() }
    } }
    // Scanned from this screen it also shows that it is really this person's, so it is another one each time. A picture
    // of it can't, so Share gives the plain one.
    val own = canCompare()
    val live = if (own) nativeView("my_code") else null
    val shown by produceState<Bitmap?>(null, live, given) {
        value = if (given && live?.string("friends_id") == id) withContext(Dispatchers.Default) { ownCode(live) } else null
    }
    ScanQuestion(live?.optJSONObject("question"))
    fun notice(text: String) = Toast.makeText(context, text, Toast.LENGTH_SHORT).show()
    AlertDialog(onDismissRequest = close, title = { Text(name.ifBlank { "My QR code" }) }, text = {
        Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()), Arrangement.spacedBy(10.dp), Alignment.CenterHorizontally) {
            if (given) {
                CodePicture(if (own) shown else code, "My QR code")
                Text("@$id", style = LocalTextStyle.current.leftToRight(), color = MaterialTheme.colorScheme.onSurface, fontSize = 16.sp, textAlign = TextAlign.Center)
                Text(note.ifBlank {
                    if (own) "Others scan this in SZ Chat to add you, or to check that it’s really you they’re writing to."
                    else "Your friend scans this in SZ Chat to send you a friend request."
                }, fontSize = 14.sp, lineHeight = 19.sp, textAlign = TextAlign.Center)
            } else Text(note.ifBlank { "Your QR code isn’t ready yet. Connect to the internet and it appears here." })
        }
    }, confirmButton = {
        if (given) {
            TextButton({
                context.getSystemService(ClipboardManager::class.java)?.setPrimaryClip(ClipData.newPlainText("Friends ID", id))
                if (Build.VERSION.SDK_INT < 33) notice("Copied")
            }) { Text("Copy Friends ID") }
            TextButton({
                scope.launch {
                    try { shareCode(context, "SZ Chat", "To add me in SZ Chat, scan this code or enter @$id.", checkNotNull(code)) }
                    catch (cancel: CancellationException) { throw cancel }
                    catch (_: Exception) { notice("Couldn’t share the code.") }
                }
            }, enabled = code != null) { Text("Share") }
        }
    }, dismissButton = { TextButton(close) { Text("Close") } })
}

/** Black on white in the dark theme too, or many cameras don't find it. */
@Composable
internal fun CodePicture(code: Bitmap?, label: String) {
    Box(Modifier.fillMaxWidth().aspectRatio(1f).clip(RoundedCornerShape(14.dp)).background(Color.White)) {
        code?.let { Image(it.asImageBitmap(), label, Modifier.fillMaxSize(), filterQuality = FilterQuality.None) }
    }
}

/** Gives the code as a picture, with [words] on what to do with it, to the app that the person picks. */
internal suspend fun shareCode(context: Context, app: String, words: String, code: Bitmap) {
    val uri = withContext(Dispatchers.IO) {
        val file = cameraFile(context, "$app QR code.png".replace(Regex("""[\\/:*?"<>|\p{Cntrl}]"""), " "))
        file.outputStream().use { check(code.compress(Bitmap.CompressFormat.PNG, 100, it)) }
        shared(context, file)
    }
    val send = Intent(Intent.ACTION_SEND).setType("image/png").putExtra(Intent.EXTRA_STREAM, uri)
        .putExtra(Intent.EXTRA_TEXT, words).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
    send.clipData = ClipData.newRawUri(null, uri)
    context.startActivity(Intent.createChooser(send, null).putExtra(Intent.EXTRA_EXCLUDE_COMPONENTS, arrayOf(ComponentName(context, MainActivity::class.java))))
}
