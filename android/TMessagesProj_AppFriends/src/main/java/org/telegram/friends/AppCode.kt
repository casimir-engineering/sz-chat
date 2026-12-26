package org.telegram.friends

import android.content.Context
import android.graphics.Bitmap
import android.widget.Toast
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.awaitLongPressOrCancellation
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.onLongClick
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

private var said: Toast? = null

/** With a press on the tab of an app whose code is there. The newest note takes the place of the one before. */
internal fun codeHint(context: Context) {
    said?.cancel()
    said = Toast.makeText(context.applicationContext, "Long press for QR code", Toast.LENGTH_SHORT).also { it.show() }
}

/** The person's own QR code in a linked app, from a long press on its tab. */
@Composable
internal fun AppCode(app: PluginApp, close: () -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val code by key(app.contactCode) { produceState<Result<Bitmap>?>(null) {
        value = withContext(Dispatchers.Default) { runCatching { qrBitmap(app.contactCode) } }
    } }
    AlertDialog(onDismissRequest = close, title = { Text("Your ${app.name} QR code") }, text = {
        Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()), Arrangement.spacedBy(10.dp), Alignment.CenterHorizontally) {
            if (code?.isFailure == true) Text("This QR code can’t be shown. You find it in ${app.name} itself.")
            else {
                CodePicture(code?.getOrNull(), "Your ${app.name} QR code")
                Text("Others scan this in ${app.name} to add you there.", fontSize = 14.sp, lineHeight = 19.sp, textAlign = TextAlign.Center)
            }
        }
    }, confirmButton = {
        code?.getOrNull()?.let { picture ->
            TextButton({
                scope.launch {
                    try { shareCode(context, app.name, "To add me in ${app.name}, scan this code there.", picture) }
                    catch (cancel: CancellationException) { throw cancel }
                    catch (_: Exception) { Toast.makeText(context, "Couldn’t share the code.", Toast.LENGTH_SHORT).show() }
                }
            }) { Text("Share") }
        }
    }, dismissButton = { TextButton(close) { Text("Close") } })
}

/** A long press on something that has only a tap of its own, such as a tab. The tap stays as it is and doesn't follow a long press. */
internal fun Modifier.held(act: () -> Unit) = composed {
    val now by rememberUpdatedState(act)
    val haptics = LocalHapticFeedback.current
    pointerInput(Unit) {
        awaitEachGesture {
            val down = awaitFirstDown(requireUnconsumed = false)
            if (awaitLongPressOrCancellation(down.id) == null) return@awaitEachGesture
            haptics.performHapticFeedback(HapticFeedbackType.LongPress)
            now()
            do {
                val event = awaitPointerEvent(PointerEventPass.Initial)
                event.changes.forEach { it.consume() }
            } while (event.changes.any { it.pressed })
        }
    }.semantics { onLongClick("Show your QR code") { now(); true } }
}
