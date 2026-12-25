package org.telegram.friends

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Rect
import kotlinx.coroutines.*
import org.json.JSONObject
import java.net.URI
import java.net.URLEncoder
import kotlin.math.abs
import kotlin.math.hypot

/** A picture on somebody's website. [small] is enough for the list, [full] is what is used. */
/** [ready]: it is here already, finished, and needs no fetching. */
internal class FoundPicture(val small: String, val full: String, page: String, val ready: Bitmap? = null) {
    val site = host(page).ifEmpty { host(full) }
    companion object { fun host(address: String) = runCatching { URI(address).host }.getOrNull().orEmpty().removePrefix("www.") }
}

/** What to look for, and the official website if one is meant. */
internal class SearchPlan(val search: String, val site: String?)

/** Finds pictures for some words. The text that comes back from the web is only ever read for addresses, never passed to a model. */
internal object PictureSearch {
    /** [bingOnly]: the words go nowhere else, also not to a website that is named in them. */
    suspend fun find(context: Context, words: String, plan: SearchPlan? = null, bingOnly: Boolean = false): List<FoundPicture> = supervisorScope {
        // A website that the person names leads straight there. No model has to guess it.
        val typed = if (bingOnly) null else SiteLogo.named(words)
        val query = plan?.search ?: if (typed != null && ' ' !in words.trim()) "${FoundPicture.host(typed)} logo" else simple(words)
        val named = typed ?: plan?.site
        val site = async { caught { named?.let { onSite(context, it) }.orEmpty() } }
        val searched = async { caught { bing(WebFetch.source(context, "https://www.bing.com/images/async?q=${coded(query)}&first=0&count=24&mmasync=1&adlt=strict", "bing.com")) } }
        val free = async { if (bingOnly) Result.failure(WebFailure("Not asked")) else caught { openverse(WebFetch.source(context, "https://api.openverse.org/v1/images/?q=${coded(query)}&page_size=10&license_type=modification", "openverse.org")) } }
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

    private fun coded(text: String) = URLEncoder.encode(few(text), "UTF-8")
    /** The page promises that the search engines get only a few words, whatever the person or the model wrote. */
    private fun few(text: String): String {
        val words = text.trim().split(Regex("\\s+")).take(8).joinToString(" ")
        val short = words.takeCodePoints(60)
        return if (short == words || words.startsWith("$short ")) short else short.substringBeforeLast(' ')
    }
    private suspend fun <T> caught(act: suspend () -> T): Result<T> = try { Result.success(act()) }
        catch (stop: CancellationException) { currentCoroutineContext().ensureActive(); Result.failure(stop) }
        catch (failure: Exception) { Result.failure(failure) }

    /** "Logo of X from its website" finds texts about logos. "X logo" finds the logo. */
    internal fun simple(words: String): String {
        val short = words.trim().replace(Regex("\\s+(from|on) (its|their|the)( own| official)? (web ?site|homepage|page)\\.?$", RegexOption.IGNORE_CASE), "")
        return Regex("^(?:the )?(logo|icon) (?:of|from|for) (.+)$", RegexOption.IGNORE_CASE).find(short)
            ?.let { "${it.groupValues[2]} ${it.groupValues[1]}" } ?: short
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
