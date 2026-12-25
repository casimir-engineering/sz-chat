package org.telegram.friends

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.selection.selectable
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.CoroutineScope
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.math.BigDecimal
import java.math.MathContext
import java.math.RoundingMode
import java.net.URL
import javax.net.ssl.HttpsURLConnection

internal data class ModelOption(val id: String, val name: String, val maker: String, val price: String,
                                /** When OpenRouter first had it, in seconds. */
                                val released: Long = 0, /** How much it can take in, in tokens. */ val context: Int = 0) {
    private val month get() = if (released <= 0) "" else
        java.text.SimpleDateFormat("MMM yyyy", java.util.Locale.ENGLISH).format(java.util.Date(released * 1000))
    val detail get() = listOf(maker, month, price).filter(String::isNotEmpty).joinToString(" · ")
}

/** Some of OpenRouter's public list of models. Kept until the app closes. */
internal abstract class ModelList {
    var list by mutableStateOf<List<ModelOption>?>(null)
        protected set
    /** What the prices mean, above the list. */
    abstract val note: String
    abstract suspend fun load()

    // Without the key, and with nothing about the person or the phone.
    protected suspend fun fetch(address: String): JSONObject = withContext(Dispatchers.IO) {
        val connection = URL(address).openConnection() as HttpsURLConnection
        try {
            connection.instanceFollowRedirects = false
            connection.useCaches = false
            connection.connectTimeout = 15_000
            connection.readTimeout = 20_000
            // Android's own would name the phone's model.
            connection.setRequestProperty("User-Agent", "SZ Chat")
            check(connection.responseCode == 200)
            val answer = ByteArrayOutputStream()
            connection.inputStream.use {
                val buffer = ByteArray(16384)
                while (true) {
                    currentCoroutineContext().ensureActive()
                    val count = it.read(buffer)
                    if (count < 0) break
                    check(count + answer.size() <= 8_388_608)
                    answer.write(buffer, 0, count)
                }
            }
            JSONObject(answer.toString("UTF-8"))
        } finally {
            connection.disconnect()
        }
    }

    protected fun options(rows: List<JSONObject>, price: (JSONObject) -> String = { "" }): List<ModelOption> {
        fun maker(row: JSONObject) = row.string("name").substringBefore(": ", "").trim()
        // A few names don't say who made the model. Another model from the same place does.
        val makers = rows.filter { maker(it).isNotEmpty() }.associate { it.string("id").substringBefore('/') to maker(it) }
        return rows.map { row ->
            val id = row.string("id")
            val name = row.string("name").trim()
            ModelOption(id, name.substringAfter(": ").trim().ifEmpty { id },
                maker(row).ifEmpty { makers[id.substringBefore('/')].orEmpty() }, price(row),
                row.optLong("created"), row.optInt("context_length"))
        }.distinctBy { it.id }.sortedWith(compareByDescending<ModelOption> { it.released }.thenBy { plain(it.name) })
    }
}

/** The models that write. */
internal object Models : ModelList() {
    override val note = "Prices are for a million tokens, about 750,000 words. Long requests can cost more."

    // The Assistant works with tools and the translation asks for a given form, both from a provider that keeps nothing.
    private const val ADDRESS = "https://openrouter.ai/api/v1/models?output_modalities=text" +
        "&supported_parameters=structured_outputs,tools&endpoints=/api/v1/chat/completions&zdr=true"

    override suspend fun load() {
        if (list == null) {
            val answer = fetch(ADDRESS)
            looks = looks(answer)
            eyes = answer.entries("data").associate { it.string("id") to ("image" in it.optJSONObject("architecture")?.strings("input_modalities").orEmpty()) }
            papers = answer.entries("data").filter { "file" in it.optJSONObject("architecture")?.strings("input_modalities").orEmpty() }.mapTo(HashSet()) { it.string("id") }
            list = read(answer).also { check(it.isNotEmpty()) }
        }
    }

    /** The model of the agent that the person talked to last, or that comes first. */
    var assistant by mutableStateOf<String?>(null)

    private var eyes = emptyMap<String, Boolean>()
    /** The models that read PDFs themselves. */
    private var papers = emptySet<String>()
    /** What [model] can take besides text. */
    suspend fun takes(model: String): Takes {
        val sees = sees(model)
        return Takes(model, sees, if (sees == null) null else model in papers, list?.firstOrNull { it.id == model }?.context ?: 0)
    }
    private val background = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private var asking: Job? = null
    /** Whether [model] can look at pictures. Null: not known, as the list can't be loaded or doesn't have it. */
    suspend fun sees(model: String): Boolean? {
        // The connection itself can't be given up early, so nobody waits for it longer than this.
        if (list == null && asking?.isActive != true) asking = background.launch { try { load() } catch (_: Exception) { } }
        withTimeoutOrNull(4_000) { asking?.join() }
        return eyes[model]
    }

    /** The models that can see pictures, and about how many dollars it costs to choose one of a dozen. */
    private var looks = emptyMap<String, BigDecimal>()
    private fun looks(answer: JSONObject) = answer.entries("data").filter { row ->
        row.optJSONObject("architecture")?.let { "image" in it.strings("input_modalities") && it.strings("output_modalities") == listOf("text") } == true
    }.mapNotNull { row ->
        fun price(key: String) = row.optJSONObject("pricing")?.string(key)?.toBigDecimalOrNull()?.takeIf { it.signum() > 0 }
        val read = price("prompt") ?: return@mapNotNull null
        val write = price("completion") ?: return@mapNotNull null
        row.string("id") to read * BigDecimal(6_000) + write * BigDecimal(900)
    }.toMap()

    /** What looks at pictures: the assistant's own model if it can, else the cheapest of those that are good at it. */
    fun looking(): String {
        val own = assistant ?: DEFAULT_MODEL
        if (list == null || own in looks) return if (list == null) DEFAULT_MODEL else own
        return GOOD_EYES.filter { it in looks }.minByOrNull { looks.getValue(it) } ?: looks.minByOrNull { it.value }?.key ?: DEFAULT_MODEL
    }
    fun lookPrice(model: String) = looks[model]?.let(PictureModels::cost)
    private val GOOD_EYES = listOf("openai/gpt-6-luna", "google/gemini-3.1-flash-lite", "anthropic/claude-haiku-5.5", DEFAULT_MODEL)

    internal fun read(answer: JSONObject): List<ModelOption> {
        val rows = answer.entries("data").filter {
            validModel(it.string("id")) && it.optJSONObject("architecture")?.strings("output_modalities") == listOf("text")
        }
        return options(rows) { price(it.optJSONObject("pricing")) }
    }

    /** The list gives dollars for one token. A missing or negative price is unknown. */
    internal fun price(pricing: JSONObject?): String {
        fun million(key: String) = pricing?.string(key)?.toBigDecimalOrNull()?.takeIf { it.signum() >= 0 }?.movePointRight(6)
        val read = million("prompt") ?: return ""
        val write = million("completion") ?: return ""
        val each = pricing?.string("request")?.toBigDecimalOrNull()?.takeIf { it.signum() > 0 }
        val words = if (read.signum() == 0 && write.signum() == 0) if (each == null) "Free" else ""
            else "${dollars(read)} to read, ${dollars(write)} to write"
        return listOfNotNull(words.ifEmpty { null }, each?.let { "${dollars(it)} per request" }).joinToString(", ")
    }

    private fun dollars(value: BigDecimal): String {
        val short = if (value.signum() > 0 && value < BigDecimal("0.01")) value.round(MathContext(1, RoundingMode.HALF_UP))
            else value.setScale(2, RoundingMode.HALF_UP)
        val plain = short.stripTrailingZeros()
        return "$" + (if (plain.scale() == 1) plain.setScale(2) else if (plain.scale() < 0) plain.setScale(0) else plain).toPlainString()
    }
}

@Composable
internal fun ModelPicker(current: String, close: () -> Unit, typed: Boolean = true, models: ModelList = Models, choose: (String) -> Unit) {
    val scope = rememberCoroutineScope()
    val colors = MaterialTheme.colorScheme
    var query by remember { mutableStateOf("") }
    var failed by remember { mutableStateOf(false) }
    suspend fun load() {
        failed = false
        try { models.load() }
        catch (cancel: CancellationException) { throw cancel }
        catch (_: Exception) { failed = models.list == null }
    }
    LaunchedEffect(Unit) { load() }
    val all = models.list
    // The chosen one is on top, also when it was typed and isn't in the list.
    val rows = remember(all, current) {
        val chosen = all?.firstOrNull { it.id == current } ?: ModelOption(current, current, "", "").takeIf { validModel(current) }
        listOfNotNull(chosen) + all.orEmpty().filter { it.id != chosen?.id }
    }
    val shown = remember(rows, query) { rows.filter { found(query, it.name, it.maker, it.id) } }
    AlertDialog(onDismissRequest = close, title = { Text("Choose a model") }, text = {
        Column {
            when {
                failed -> Column {
                    Text(if (typed) "Couldn’t load the models. You can still type a name." else "Couldn’t load the models.",
                        Modifier.semantics { liveRegion = LiveRegionMode.Polite }, color = colors.error)
                    TextButton({ scope.launch { load() } }) { Text("Retry") }
                }
                all == null -> CircularProgressIndicator(Modifier.align(Alignment.CenterHorizontally).padding(24.dp))
                else -> {
                    ListSearch(query, rows.size) { query = it }
                    LazyColumn(Modifier.weight(1f, fill = false)) {
                        if (query.isEmpty()) item {
                            Text(models.note,
                                Modifier.padding(vertical = 8.dp), color = colors.onSurfaceVariant, fontSize = 13.sp, lineHeight = 17.sp)
                        }
                        if (shown.isEmpty()) item { NothingFound() }
                        items(shown, key = { it.id }) { model ->
                            val chosen = model.id == current
                            val listed = model.maker.isNotEmpty() || model.price.isNotEmpty()
                            Row(Modifier.fillMaxWidth().selectable(chosen, role = Role.RadioButton) { choose(model.id) }
                                .heightIn(min = 52.dp).padding(vertical = 7.dp), verticalAlignment = Alignment.CenterVertically) {
                                Column(Modifier.weight(1f)) {
                                    Text(if (listed) model.name.asLabel() else model.name, fontSize = 16.sp,
                                        fontWeight = FontWeight.Medium, color = if (chosen) colors.primary else colors.onSurface)
                                    if (model.detail.isNotEmpty()) Text(model.detail.asLabel(), fontSize = 13.sp, lineHeight = 17.sp,
                                        color = colors.onSurfaceVariant)
                                }
                                if (chosen) Icon(painterResource(R.drawable.input_done), "Chosen", tint = colors.primary)
                            }
                        }
                    }
                }
            }
        }
    }, confirmButton = { TextButton(close) { Text("Cancel") } })
}
