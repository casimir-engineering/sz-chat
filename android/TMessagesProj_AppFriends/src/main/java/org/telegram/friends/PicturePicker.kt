package org.telegram.friends

import android.graphics.Bitmap
import android.widget.Toast
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts.PickVisualMedia
import androidx.compose.runtime.*
import androidx.compose.ui.platform.LocalContext
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject

/** Chooses a photo and the part of it to use. [save] gets it as the library takes pictures. */
@Composable
internal fun rememberPicturePicker(save: suspend (JSONObject) -> Unit): () -> Unit {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var photo by remember { mutableStateOf<Bitmap?>(null) }
    var busy by remember { mutableStateOf(false) }
    fun notice(text: String) = Toast.makeText(context, text, Toast.LENGTH_SHORT).show()
    fun perform(problem: String, act: suspend () -> Unit) {
        if (busy) return
        busy = true
        scope.launch {
            try { act() }
            catch (_: TimeoutCancellationException) { notice("No response. Try again.") }
            catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { notice(problem) }
            finally { busy = false }
        }
    }
    val picker = rememberLauncherForActivityResult(PickVisualMedia()) { uri ->
        if (uri != null) perform("Couldn’t open that image.") { photo = withContext(Dispatchers.IO) { profileBitmap(context, uri) } }
    }
    photo?.let { image ->
        PhotoCrop(image, busy, { photo = null }) { crop ->
            perform("Couldn’t save the photo. Try again.") {
                save(JSONObject().put("kind", "image").put("data_base64", withContext(Dispatchers.Default) { profileJpeg(image, crop) }))
                photo = null
            }
        }
    }
    return {
        try { picker.launch(PickVisualMediaRequest(PickVisualMedia.ImageOnly)) }
        catch (_: Exception) { notice("Couldn’t open the photo picker.") }
    }
}
