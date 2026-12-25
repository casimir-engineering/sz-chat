package org.telegram.friends

import android.Manifest
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.widget.Toast
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts.PickVisualMedia
import androidx.activity.result.contract.ActivityResultContracts.RequestPermission
import androidx.activity.result.contract.ActivityResultContracts.TakePicture
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.platform.LocalContext
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.io.File

/** Chooses a photo and the part of it to use. [save] gets it as the library takes pictures. */
@Composable
internal fun rememberPicturePicker(save: suspend (JSONObject) -> Unit): () -> Unit = rememberPictureSources(save).choose

/** Where a photo can come from: [choose] one of the phone's, or [take] one now. */
internal class PictureSources(val choose: () -> Unit, val take: () -> Unit)

/** As [rememberPicturePicker], also with the camera. */
@Composable
internal fun rememberPictureSources(save: suspend (JSONObject) -> Unit): PictureSources {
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
    // The phone may end this app while its camera is open.
    var shooting by rememberSaveable { mutableStateOf("") }
    fun shot(done: Boolean) {
        val file = File(shooting).takeIf { shooting.isNotEmpty() }
        shooting = ""
        if (!done || file == null || file.length() == 0L) { file?.parentFile?.deleteRecursively(); return }
        perform("Couldn’t open that photo.") {
            try { photo = withContext(Dispatchers.IO) { profileBitmap(context, shared(context, file)) } }
            finally { withContext(NonCancellable + Dispatchers.IO) { file.parentFile?.deleteRecursively() } }
        }
    }
    val camera = rememberLauncherForActivityResult(TakePicture()) { shot(it) }
    fun shoot() {
        try {
            val file = cameraFile(context, "Photo.jpg")
            shooting = file.path
            camera.launch(shared(context, file))
        } catch (_: Exception) {
            shot(false)
            notice("Couldn’t open the camera.")
        }
    }
    // The phone opens its camera for this app only once this app may use the camera itself.
    val permission = rememberLauncherForActivityResult(RequestPermission()) {
        if (it) shoot() else Toast.makeText(context, "To use the camera here, allow it for SZ Chat in your phone’s settings.", Toast.LENGTH_LONG).show()
    }
    photo?.let { image ->
        PhotoCrop(image, busy, { photo = null }) { crop ->
            perform("Couldn’t save the photo. Try again.") {
                save(JSONObject().put("kind", "image").put("data_base64", withContext(Dispatchers.Default) { profileJpeg(image, crop) }))
                photo = null
            }
        }
    }
    return PictureSources({
        try { picker.launch(PickVisualMediaRequest(PickVisualMedia.ImageOnly)) }
        catch (_: Exception) { notice("Couldn’t open the photo picker.") }
    }, {
        if (context.checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) shoot()
        else permission.launch(Manifest.permission.CAMERA)
    })
}
