package org.telegram.friends

import android.content.Context
import android.graphics.Bitmap
import android.graphics.ImageDecoder
import android.graphics.Rect
import android.util.Base64
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import kotlinx.coroutines.*
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import org.json.JSONArray
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.math.BigDecimal
import java.math.RoundingMode
import java.net.HttpURLConnection
import java.net.URL
import java.nio.ByteBuffer

/** The models that make a picture from a description, at companies that keep nothing. */
internal object PictureModels : ModelList() {
    override val note = "Where no price is shown, it depends on the picture. You see what each one cost."
    private const val BASE = "https://openrouter.ai/api/v1"
    // Priced for each picture and among the cheapest.
    private const val FIRST = "krea/krea-2-medium-turbo"
    private val tiers = listOf("512", "768", "1K", "1.5K", "2K", "2.5K", "3.5K", "4K", "8K")
    private var abilities = emptyMap<String, JSONObject>()

    override suspend fun load() {
        if (list == null) {
            val kept = fetch("$BASE/models?output_modalities=image&zdr=true").entries("data").map { it.string("id") }.toSet()
            val rows = usable(fetch("$BASE/images/models"), kept)
            abilities = rows.associate { it.string("id") to (it.optJSONObject("supported_parameters") ?: JSONObject()) }
            list = options(rows).also { check(it.isNotEmpty()) }
        }
        prices()
    }

    /** Only what makes a square picture out of words alone. */
    internal fun usable(answer: JSONObject, kept: Set<String>) = answer.entries("data").filter { row ->
        val can = row.optJSONObject("supported_parameters") ?: JSONObject()
        fun values(key: String) = can.optJSONObject(key)?.optJSONArray("values")?.let { all -> List(all.length()) { all.optString(it) } }
        val id = row.string("id")
        id in kept && validModel(id) && !id.endsWith(":batch") &&
            row.optJSONObject("architecture")?.strings("output_modalities")?.contains("image") == true &&
            (can.optJSONObject("input_references")?.optInt("min") ?: 0) == 0 &&
            values("aspect_ratio")?.contains("1:1") != false &&
            values("output_format")?.any { it == "png" || it == "jpeg" || it == "webp" } != false
    }

    // Each model has its own list of prices. The models are shown before those are here.
    private suspend fun prices() = coroutineScope {
        val few = Semaphore(4)
        for (model in list.orEmpty()) if (model.price.isEmpty() && model.id !in asked) launch {
            val price = few.withPermit {
                try {
                    val answer = fetch("$BASE/images/models/${model.id}/endpoints")
                    cleaning[model.id] = price(answer, size(model.id), given = true)
                    price(answer, size(model.id))
                }
                catch (cancel: CancellationException) { throw cancel }
                catch (_: Exception) { return@launch }
            }
            asked += model.id
            if (price.isNotEmpty()) list = list?.map { if (it.id == model.id) it.copy(price = price) else it }
        }
    }
    private val asked = mutableSetOf<String>()
    private val cleaning = mutableMapOf<String, String>()

    /** What one picture costs, if there is a price for that. With several companies, the highest. */
    internal fun price(answer: JSONObject, size: String?, given: Boolean = false): String {
        val each = answer.entries("endpoints").map { company ->
            val lines = company.entries("pricing").filter { it.string("billable") == "output_image" }
            if (lines.any { it.string("unit") != "image" }) return ""
            val line = lines.firstOrNull { it.string("variant").equals(size, true) && size != null } ?: lines.firstOrNull { it.string("variant").isEmpty() }
            val made = line?.opt("cost_usd")?.toString()?.toBigDecimalOrNull()?.takeIf { it.signum() > 0 } ?: return ""
            // Some also charge for the picture they are given.
            val taken = company.entries("pricing").filter { given && it.string("billable").startsWith("input_") && it.string("billable") != "input_text" }
            if (taken.any { it.string("unit") != "image" }) return ""
            made + (taken.maxOfOrNull { it.opt("cost_usd")?.toString()?.toBigDecimalOrNull() ?: return "" } ?: BigDecimal.ZERO)
        }
        return each.maxOrNull()?.let { "${cost(it)} per picture" }.orEmpty()
    }

    internal fun cost(value: BigDecimal): String {
        if (value < BigDecimal("0.001")) return "less than $0.001"
        val short = value.setScale(3, RoundingMode.HALF_UP).stripTrailingZeros()
        return "$" + (if (short.scale() < 2) short.setScale(2) else short).toPlainString()
    }

    /** The smallest there is. The picture is shown small. */
    private fun size(model: String): String? {
        val sizes = abilities[model]?.optJSONObject("resolution")?.optJSONArray("values") ?: return null
        return List(sizes.length()) { sizes.optString(it) }.filter { it in tiers }.minByOrNull(tiers::indexOf)
    }

    /** Can redraw a picture that it is given. */
    fun cleans(model: String) = (abilities[model]?.optJSONObject("input_references")?.optInt("max") ?: 0) > 0
    fun cleanPrice(model: String) = cleaning[model].orEmpty()

    fun request(model: String, words: String, given: String? = null): JSONObject = JSONObject().put("model", model)
        .put("prompt", if (given != null) "Redraw this picture as a small round icon. Keep the same subject, shapes, colours and letters. " +
            "Make it sharp and clean, in the middle, on a plain background of one colour. Add nothing." else "A picture for a small round icon: one clear subject in the middle, a plain background, no text. The subject: $words")
        .put("provider", JSONObject().put("data_collection", "deny").put("zdr", true)).apply {
            if (abilities[model]?.has("aspect_ratio") == true) put("aspect_ratio", "1:1")
            size(model)?.let { put("resolution", it) }
            given?.let { put("input_references", JSONArray().put(JSONObject().put("type", "image_url").put("image_url", JSONObject().put("url", it)))) }
        }

    private fun prefs(context: Context) = context.getSharedPreferences("pictures", Context.MODE_PRIVATE)
    /** What was chosen last, for pictures only. */
    fun chosen(context: Context): String {
        val before = prefs(context).getString("model", null)?.takeIf(::validModel)
        val all = list ?: return before ?: FIRST
        return listOfNotNull(before, FIRST).firstOrNull { id -> all.any { it.id == id } } ?: all.first().id
    }
    fun choose(context: Context, model: String, cleaning: Boolean = false) =
        prefs(context).edit().putString(if (cleaning) "cleaner" else "model", model).apply()
    /** What cleans up a picture: what was chosen for that, else what makes pictures if it can, else the first that can. */
    fun cleaner(context: Context): String {
        val before = prefs(context).getString("cleaner", null)?.takeIf(::validModel)
        val all = list ?: return before ?: FIRST
        return listOfNotNull(before, chosen(context), FIRST).firstOrNull { id -> cleans(id) && all.any { it.id == id } }
            ?: all.firstOrNull { cleans(it.id) }?.id ?: FIRST
    }
}

/** Those of them that can clean up a picture. */
internal object PictureCleaners : ModelList() {
    override val note = "Where no price is shown, it depends on the picture. You see what each one cost."
    override suspend fun load() {
        PictureModels.load()
        list = PictureModels.list?.filter { PictureModels.cleans(it.id) }?.map { it.copy(price = PictureModels.cleanPrice(it.id)) }?.also { check(it.isNotEmpty()) }
    }
}

/** A picture that was made and isn't used yet. */
internal class MadePicture(val image: Bitmap, val cost: String) {
    val crop get() = profileCrop(image.width, image.height, 1f, image.width / 2f, image.height / 2f)
        .let { Rect(it.left, it.top, it.left + it.side, it.top + it.side) }
}

private const val LARGEST = 24 * 1024 * 1024

// The same rules as for the Assistant: one fixed address, no redirects, no second try, the key only in the header.
internal suspend fun makePicture(key: String, model: String, words: String, given: Bitmap? = null): MadePicture = withContext(Dispatchers.IO) {
    require(validSecret(key))
    if ("sk-or-v1-" in words || key in words) throw ModelFailure("Take your key out of the description.")
    require(BuildConfig.DEBUG || BuildConfig.OPENROUTER_IMAGES.startsWith("https://"))
    val source = given?.let { image ->
        "data:image/png;base64," + Base64.encodeToString(ByteArrayOutputStream().also { image.compress(Bitmap.CompressFormat.PNG, 100, it) }.toByteArray(), Base64.NO_WRAP)
    }
    val bytes = PictureModels.request(model, words, source).toString().toByteArray()
    val connection = URL(BuildConfig.OPENROUTER_IMAGES).openConnection() as HttpURLConnection
    // Reading waits for the whole picture. Only closing the connection ends it early.
    val stop = launch { try { awaitCancellation() } finally { connection.disconnect() } }
    try {
        connection.requestMethod = "POST"
        connection.instanceFollowRedirects = false
        connection.useCaches = false
        connection.connectTimeout = 15_000
        connection.readTimeout = 240_000
        connection.setRequestProperty("User-Agent", "SZ Chat")
        connection.setRequestProperty("Content-Type", "application/json")
        connection.setRequestProperty("Cache-Control", "no-store")
        connection.setRequestProperty("Authorization", "Bearer $key")
        connection.doOutput = true
        connection.setFixedLengthStreamingMode(bytes.size)
        ensureActive()
        connection.outputStream.use { it.write(bytes) }
        when (connection.responseCode) {
            200 -> Unit
            401 -> { Translation.answered(key, false); throw ModelFailure(KEY_REFUSED, 401) }
            402 -> throw ModelFailure("Your OpenRouter credit is used up.", 402)
            400, 403, 422 -> throw ModelFailure(if (given == null) "This model refused. Change the description or choose another model." else "This model refused. Choose another one.")
            404 -> throw ModelFailure("This model isn’t available now. Choose another one.")
            429 -> throw ModelFailure("Too many requests. Try again later.", 429)
            else -> throw ModelFailure("The model didn’t answer. Try again or choose another one.")
        }
        val response = ByteArrayOutputStream()
        connection.inputStream.use {
            val buffer = ByteArray(65536)
            while (true) {
                ensureActive()
                val count = it.read(buffer)
                if (count < 0) break
                if (count + response.size() > LARGEST) throw ModelFailure("The picture is too large. Choose another model.")
                response.write(buffer, 0, count)
            }
        }
        readPicture(JSONObject(response.toString("UTF-8")))
    } catch (late: java.net.SocketTimeoutException) {
        ensureActive()
        throw ModelFailure("The model didn’t answer. Try again or choose another one.")
    } catch (broken: java.io.IOException) {
        ensureActive()
        throw ModelFailure("Couldn’t reach OpenRouter. Check your internet connection.")
    } finally {
        stop.cancel()
        connection.disconnect()
    }
}

internal fun readPicture(answer: JSONObject): MadePicture {
    val data = (answer.optJSONArray("data") ?: JSONArray()).optJSONObject(0)?.string("b64_json").orEmpty()
    if (data.isEmpty()) throw ModelFailure("The model sent no picture. Change the description or choose another model.")
    val image = try {
        val bytes = Base64.decode(data, Base64.DEFAULT)
        plainBitmap(ImageDecoder.createSource(ByteBuffer.wrap(bytes)), 1024)
    } catch (_: Exception) { throw ModelFailure("The picture can’t be shown. Choose another model.") }
    val cost = answer.optJSONObject("usage")?.opt("cost")?.toString()?.toBigDecimalOrNull()?.takeIf { it.signum() > 0 }
    return MadePicture(image, cost?.let(PictureModels::cost).orEmpty())
}
