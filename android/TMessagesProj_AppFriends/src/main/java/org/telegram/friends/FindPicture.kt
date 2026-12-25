package org.telegram.friends

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Rect
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.*
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import org.json.JSONArray
import org.json.JSONObject
import java.net.URI
import java.net.URLEncoder
import kotlin.math.abs
import kotlin.math.hypot

/** A picture on somebody's website. [small] is enough for the list, [full] is what is used. */
/** [ready]: it is here already, and needs no fetching. */
internal class FoundPicture(val small: String, val full: String, page: String, val ready: Bitmap? = null) {
    val site = host(page).ifEmpty { host(full) }
    var preview by mutableStateOf<Bitmap?>(null)
    companion object { fun host(address: String) = runCatching { URI(address).host }.getOrNull().orEmpty().removePrefix("www.") }
}

/** Finds pictures for some words. What comes back from the web is only ever read for addresses, never passed to a model. */
internal object PictureSearch {
    private class Plan(val search: String, val site: String?)

    suspend fun find(context: Context, words: String, key: String): List<FoundPicture> = supervisorScope {
        // A website that the person names leads straight there. No model has to guess it.
        val typed = SiteLogo.named(words)
        val plan = if (key.isEmpty() || typed != null) null else withTimeoutOrNull(8_000) { caught { plan(key, words) }.getOrNull() }
        val query = plan?.search ?: if (typed != null && ' ' !in words.trim()) "${FoundPicture.host(typed)} logo" else simple(words)
        val named = typed ?: plan?.site
        val site = async { caught { named?.let { onSite(context, it) }.orEmpty() } }
        val searched = async { caught { bing(WebFetch.source(context, "https://www.bing.com/images/async?q=${coded(query)}&first=0&count=24&mmasync=1&adlt=strict")) } }
        val free = async { caught { openverse(WebFetch.source(context, "https://api.openverse.org/v1/images/?q=${coded(query)}&page_size=10&license_type=modification")) } }
        val first = withTimeoutOrNull(if (typed != null) 25_000 else 12_000) { site.await() }
        val second = withTimeoutOrNull(12_000) { searched.await() }
        var all = first?.getOrNull().orEmpty() + second?.getOrNull().orEmpty()
        // Mostly photos: only where the others gave little.
        val third = if (all.size < SHOWN) withTimeoutOrNull(if (all.isEmpty()) 10_000 else 3_000) { free.await() } else null
        all = all + third?.getOrNull().orEmpty()
        listOf(site, searched, free).forEach { it.cancel() }
        if (all.isEmpty() && (named == null || first?.isSuccess != true) && second?.isSuccess != true && third?.isSuccess != true)
            throw WebFailure("The picture search can’t be reached. Check your internet connection.")
        all.distinctBy { it.ready ?: it.full }.take(SHOWN + 8)
    }
    const val SHOWN = 12

    private fun coded(text: String) = URLEncoder.encode(text.take(200), "UTF-8")
    private suspend fun <T> caught(act: suspend () -> T): Result<T> = try { Result.success(act()) }
        catch (stop: CancellationException) { currentCoroutineContext().ensureActive(); Result.failure(stop) }
        catch (failure: Exception) { Result.failure(failure) }

    /** "Logo of X from its website" finds texts about logos. "X logo" finds the logo. */
    internal fun simple(words: String): String {
        val short = words.trim().replace(Regex("\\s+(from|on) (its|their|the)( own| official)? (web ?site|homepage|page)\\.?$", RegexOption.IGNORE_CASE), "")
        return Regex("^(?:the )?(logo|icon) (?:of|from|for) (.+)$", RegexOption.IGNORE_CASE).find(short)
            ?.let { "${it.groupValues[2]} ${it.groupValues[1]}" } ?: short
    }

    private suspend fun plan(key: String, words: String): Plan {
        val text = JSONObject().put("type", "string")
        val body = JSONObject().put("model", DEFAULT_MODEL).put("stream", false).put("max_tokens", 200)
            .put("messages", JSONArray()
                .put(JSONObject().put("role", "system").put("content", "Somebody describes a picture they want to find on the internet. " +
                    "search: the best short search words for a picture search, in the language that finds most. For a logo: the name and the word logo. " +
                    "site: the https address of the official website if a company, product or organisation is meant and you are sure of it, else empty."))
                .put(JSONObject().put("role", "user").put("content", words)))
            .put("response_format", JSONObject().put("type", "json_schema").put("json_schema", JSONObject().put("name", "picture_search").put("strict", true)
                .put("schema", JSONObject().put("type", "object").put("additionalProperties", false).put("required", JSONArray(listOf("search", "site")))
                    .put("properties", JSONObject().put("search", text).put("site", text)))))
            .put("provider", JSONObject().put("data_collection", "deny").put("zdr", true).put("require_parameters", true))
        val answer = JSONObject(openRouter(key, body))
        return Plan(answer.string("search").trim().take(200).ifEmpty { simple(words) }, answer.string("site").takeIf { it.isNotBlank() }?.let(WebFetch::address))
    }

    private suspend fun onSite(context: Context, address: String): List<FoundPicture> {
        return SiteLogo.find(context, address, 4).map { FoundPicture(it.address, it.address, address, it.image) }
    }

    internal fun bing(html: String): List<FoundPicture> {
        val rows = Regex(" m=\"(\\{[^\"]*\\})\"").findAll(html).mapNotNull { match ->
            val data = runCatching { JSONObject(match.groupValues[1].replace("&quot;", "\"").replace("&#39;", "'").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")) }.getOrNull()
            val full = data?.string("murl")?.let(WebFetch::address) ?: return@mapNotNull null
            FoundPicture(WebFetch.address(data.string("turl")) ?: full, full, data.string("purl"))
        }.toList()
        // A question whether a person asks is no answer, and never got around.
        if (rows.isEmpty() && listOf("captcha", "turnstile").any { html.contains(it, true) }) throw WebFailure("No answer")
        return rows
    }

    private fun openverse(json: String) = JSONObject(json).entries("results").mapNotNull { row ->
        val full = WebFetch.address(row.string("url")) ?: return@mapNotNull null
        FoundPicture(WebFetch.address(row.string("thumbnail")) ?: full, full, row.string("foreign_landing_url"))
    }
}

/** A logo is shown whole in the circle, on a ground that it stands out from. A photo stays as it is. */
internal fun wholePicture(image: Bitmap): Bitmap {
    val small = Bitmap.createScaledBitmap(image, 32, 32, true)
    val points = IntArray(1024).also { small.getPixels(it, 0, 32, 0, 0, 32, 32) }
    if (small !== image) small.recycle()
    val solid = points.filter { Color.alpha(it) > 128 }
    val clear = solid.size < 1000
    val corners = listOf(points[0], points[31], points[992], points[1023])
    val even = corners.all { c -> listOf(16, 8, 0).all { abs((c shr it and 255) - (corners[0] shr it and 255)) < 12 } }
    val wide = maxOf(image.width, image.height) > 1.2f * minOf(image.width, image.height)
    if (!clear && !(wide && even)) return image
    val light = solid.isNotEmpty() && solid.map { Color.luminance(it) }.average() > .8
    val room = if (wide) hypot(image.width.toFloat(), image.height.toFloat()) * 1.04f else maxOf(image.width, image.height) * 1.2f
    val side = room.toInt().coerceIn(256, 1024)
    val scale = side / room
    val width = (image.width * scale).toInt().coerceAtLeast(1)
    val height = (image.height * scale).toInt().coerceAtLeast(1)
    return Bitmap.createBitmap(side, side, Bitmap.Config.ARGB_8888).also { square ->
        val canvas = Canvas(square)
        canvas.drawColor(if (!clear) corners[0] else if (light) 0xFF26313C.toInt() else Color.WHITE)
        canvas.drawBitmap(image, null, Rect((side - width) / 2, (side - height) / 2, (side + width) / 2, (side + height) / 2), Paint(Paint.FILTER_BITMAP_FLAG))
    }
}

/** What the person looked for, found and picked. */
internal class Finder(private val context: Context, private val scope: CoroutineScope) {
    val found = mutableStateListOf<FoundPicture>()
    var problem by mutableStateOf<String?>(null)
        private set
    /** Being fetched in full. */
    var opening by mutableStateOf<FoundPicture?>(null)
        private set
    /** Waits to be cropped. */
    var whole by mutableStateOf<Bitmap?>(null)
    /** Cropped by the person. */
    var picked by mutableStateOf<Bitmap?>(null)
        private set
    var cleaned by mutableStateOf<MadePicture?>(null)
        private set
    var original by mutableStateOf(true)
    var refusal by mutableStateOf<ModelFailure?>(null)
        private set
    private var job by mutableStateOf<Job?>(null)
    private var cleaning by mutableStateOf<Job?>(null)
    val busy get() = job != null
    val paying get() = cleaning != null

    fun search(words: String, key: String) {
        job?.cancel()
        found.clear()
        problem = null
        val text = words.trim()
        if ("sk-or-v1-" in text || key.isNotEmpty() && key in text) { problem = "Take your key out of the description."; return }
        var own: Job? = null
        own = scope.launch(start = CoroutineStart.LAZY) {
            try {
                val all = PictureSearch.find(context, text, key)
                val few = Semaphore(6)
                val ready = arrayOfNulls<Long>(all.size)
                coroutineScope {
                    all.forEachIndexed { index, one -> launch {
                        val image = few.withPermit {
                            if (found.size >= PictureSearch.SHOWN) return@launch
                            try { one.ready ?: withTimeoutOrNull(15_000) { WebFetch.picture(context, one.small, 320) } }
                            catch (stop: CancellationException) { throw stop }
                            catch (_: Exception) { null }
                        } ?: return@launch
                        if (minOf(image.width, image.height) < 24 || maxOf(image.width, image.height) < 48) return@launch
                        val print = withContext(Dispatchers.Default) { if (empty(image)) null else print(image) } ?: return@launch
                        if (found.size >= PictureSearch.SHOWN || print in ready) return@launch
                        ready[index] = print
                        one.preview = image
                        // The best come first, however long each takes.
                        found.add(ready.take(index).count { it != null }, one)
                    } }
                }
                if (found.isEmpty()) problem = "No picture found. Try the name of the company or its website."
            } catch (stop: CancellationException) { throw stop }
            catch (failure: WebFailure) { problem = failure.message }
            catch (_: Exception) { problem = "No picture found. Try other words." }
            finally { if (job === own) job = null }
        }
        job = own
        own.start()
    }

    /** One colour all over, such as the small picture of a white logo on white. */
    private fun empty(image: Bitmap): Boolean {
        val small = Bitmap.createScaledBitmap(image, 64, 64, true)
        val points = IntArray(4096).also { small.getPixels(it, 0, 64, 0, 0, 64, 64) }
        if (small !== image) small.recycle()
        return listOf(24, 16, 8, 0).all { part -> points.maxOf { it ushr part and 255 } - points.minOf { it ushr part and 255 } < 12 }
    }

    private fun print(image: Bitmap): Long {
        val small = Bitmap.createScaledBitmap(image, 8, 8, true)
        val points = IntArray(64).also { small.getPixels(it, 0, 8, 0, 0, 8, 8) }
        // The colours count too: the same logo in white is another picture.
        return points.fold(1125899906842597L) { sum, c -> 31 * sum + ((c ushr 28) * 4096 + (c shr 20 and 15) * 256 + (c shr 12 and 15) * 16 + (c shr 4 and 15)) }
    }

    fun open(one: FoundPicture) {
        if (opening != null) return
        opening = one
        problem = null
        scope.launch {
            try {
                val image = one.ready ?: try { WebFetch.picture(context, one.full, 1024) } catch (_: WebFailure) { one.preview ?: return@launch }
                whole = withContext(Dispatchers.Default) { wholePicture(image) }
            } catch (stop: CancellationException) { throw stop }
            catch (_: Exception) { problem = "This picture can’t be used. Choose another one." }
            finally { opening = null }
        }
    }

    fun crop(area: Rect) {
        val from = whole ?: return
        picked = Bitmap.createBitmap(768, 768, Bitmap.Config.ARGB_8888).also {
            val canvas = Canvas(it)
            canvas.drawColor(Color.WHITE)
            canvas.drawBitmap(from, area, Rect(0, 0, 768, 768), Paint(Paint.FILTER_BITMAP_FLAG))
        }
        whole = null
        cleaned = null
        original = true
        refusal = null
    }

    fun clean(key: String, model: String) {
        val from = picked ?: return
        if (paying) return
        refusal = null
        cleaning = scope.launch {
            try { cleaned = makePicture(key, model, "", from); original = false }
            catch (stop: CancellationException) { throw stop }
            catch (failure: ModelFailure) { refusal = failure }
            catch (_: Exception) { refusal = ModelFailure("The model didn’t answer. Try again or choose another one.") }
            finally { cleaning = null }
        }
    }
    fun stop() { cleaning?.cancel(); refusal = ModelFailure("Stopped. OpenRouter may still charge for it.") }
    fun back() { picked = null; cleaned = null; refusal = null }
}

@Composable
internal fun FoundPictures(finder: Finder, enabled: Boolean) {
    val colors = MaterialTheme.colorScheme
    if (finder.busy && finder.found.isEmpty()) Row(Modifier.padding(vertical = 14.dp), verticalAlignment = Alignment.CenterVertically) {
        CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp)
        Text("Looking for pictures…", Modifier.padding(start = 12.dp), color = colors.onSurfaceVariant)
    }
    finder.problem?.let { Text(it, Modifier.padding(top = 10.dp).semantics { liveRegion = LiveRegionMode.Polite }, color = colors.error) }
    for (row in finder.found.chunked(3)) Row(Modifier.fillMaxWidth().padding(top = 10.dp), Arrangement.spacedBy(10.dp)) {
        for (one in row) Column(Modifier.weight(1f).clip(RoundedCornerShape(10.dp)).clickable(enabled && finder.opening == null, "Use this picture", Role.Button) { finder.open(one) },
            horizontalAlignment = Alignment.CenterHorizontally) {
            Box(Modifier.fillMaxWidth().aspectRatio(1f).clip(RoundedCornerShape(10.dp)).background(colors.surfaceContainerHighest), Alignment.Center) {
                one.preview?.let { image -> Image(remember(image) { wholePicture(image).asImageBitmap() }, "Picture from ${one.site}", Modifier.fillMaxSize(),
                    contentScale = ContentScale.Fit, alpha = if (finder.opening == one) .35f else 1f) }
                if (finder.opening == one) CircularProgressIndicator()
            }
            Text(one.site.asLabel(), Modifier.padding(vertical = 3.dp), fontSize = 12.sp, lineHeight = 15.sp, maxLines = 1, overflow = TextOverflow.Ellipsis, color = colors.onSurfaceVariant)
        }
        repeat(3 - row.size) { Spacer(Modifier.weight(1f)) }
    }
}

/** The picture the person picked, and if they want, a cleaner one beside it. */
@Composable
internal fun PickedStep(finder: Finder, saving: Boolean, notSaved: @Composable () -> Unit, use: (Bitmap, Rect) -> Unit) {
    val context = LocalContext.current
    val colors = MaterialTheme.colorScheme
    val picked = finder.picked ?: return
    var picking by remember { mutableStateOf(false) }
    var asking by remember { mutableStateOf(false) }
    var choice by remember { mutableIntStateOf(0) }
    val list = PictureModels.list
    val model = remember(list, choice) { PictureModels.cleaner(context) }
    fun clean() { if (Translation.secret.isEmpty()) asking = true else finder.clean(Translation.secret, model) }
    Column(Modifier.fillMaxWidth()) {
        Row(Modifier.fillMaxWidth().padding(horizontal = 6.dp), verticalAlignment = Alignment.CenterVertically) {
            TelegramButton(R.drawable.msg_arrow_back, "Back", enabled = !finder.paying && !saving, onClick = finder::back)
            Text("Your picture", Modifier.padding(start = 4.dp), fontSize = 20.sp, fontWeight = FontWeight.SemiBold)
        }
        Column(Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState()).padding(horizontal = 20.dp)) {
            val cleaned = finder.cleaned
            Row(Modifier.fillMaxWidth().padding(vertical = 10.dp), Arrangement.spacedBy(20.dp, Alignment.CenterHorizontally)) {
                @Composable fun face(image: Bitmap?, label: String, chosen: Boolean, choose: () -> Unit) = Column(
                    Modifier.selectable(chosen, enabled = image != null && !saving && !finder.paying, role = Role.RadioButton, onClick = choose),
                    horizontalAlignment = Alignment.CenterHorizontally) {
                    Box(Modifier.size(136.dp).then(if (chosen && cleaned != null) Modifier.border(3.dp, colors.primary, CircleShape) else Modifier).padding(5.dp)
                        .clip(CircleShape).background(colors.surfaceContainerHighest), Alignment.Center) {
                        if (image != null) Image(remember(image) { image.asImageBitmap() }, null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop,
                            alpha = if (finder.paying && label != "Original") .35f else 1f)
                        if (finder.paying && label != "Original") CircularProgressIndicator()
                    }
                    if (cleaned != null || finder.paying) Text(label, Modifier.padding(top = 6.dp), fontSize = 14.sp, color = if (chosen) colors.primary else colors.onSurfaceVariant)
                }
                face(picked, "Original", finder.original) { finder.original = true }
                if (cleaned != null || finder.paying) face(cleaned?.image, "Cleaned up", !finder.original) { finder.original = false }
            }
            if (finder.paying) Text("This can take a minute or two.", Modifier.align(Alignment.CenterHorizontally), color = colors.onSurfaceVariant, fontSize = 14.sp)
            else if (cleaned != null && cleaned.cost.isNotEmpty()) Text("Cleaning up cost ${cleaned.cost}.", Modifier.align(Alignment.CenterHorizontally),
                color = colors.onSurfaceVariant, fontSize = 14.sp)
            Text("“Clean up” makes it sharper, on a plain background. OpenRouter and the company behind the model get the picture for that. We ask them not to keep it.",
                Modifier.padding(top = 10.dp), fontSize = 13.sp, lineHeight = 17.sp, color = colors.onSurfaceVariant)
            PictureModelRow(list?.firstOrNull { it.id == model }?.let { it.copy(price = PictureModels.cleanPrice(it.id)) }, model, !finder.paying && !saving) { picking = true }
            finder.refusal?.let { problem ->
                Text(problem.reason, Modifier.padding(top = 4.dp).semantics { liveRegion = LiveRegionMode.Polite }, color = colors.error)
                if (problem.code == 401) TextButton({ asking = true }) { Text("Enter another key") }
            }
        }
        notSaved()
        Row(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 12.dp), Arrangement.spacedBy(10.dp, Alignment.End), Alignment.CenterVertically) {
            if (finder.paying) OutlinedButton(finder::stop) { Text("Stop") }
            else {
                OutlinedButton(::clean, enabled = !saving) { Text(if (finder.cleaned == null) "Clean up" else "Clean up again") }
                Button({
                    val ready = finder.cleaned?.takeIf { !finder.original }
                    if (ready == null) use(picked, Rect(0, 0, picked.width, picked.height)) else use(ready.image, ready.crop)
                }, enabled = !saving) { Text("Use") }
            }
        }
    }
    if (picking) ModelPicker(model, { picking = false }, typed = false, models = PictureCleaners) {
        PictureModels.choose(context, it, cleaning = true)
        choice++
        picking = false
    }
    if (asking) AskKey({ asking = false }) { finder.clean(Translation.secret, model) }
}
