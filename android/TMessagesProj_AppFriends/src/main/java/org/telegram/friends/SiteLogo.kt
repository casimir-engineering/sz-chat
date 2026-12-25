package org.telegram.friends

import android.content.Context
import android.graphics.Bitmap
import kotlinx.coroutines.*
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import org.json.JSONObject
import java.net.URI

/** The logo that a website shows of itself, ready for a round picture. */
internal object SiteLogo {
    /** [image] is square, without gaps, and shows the whole logo inside the circle. [address] is where it came from. */
    class Found(val image: Bitmap, val address: String, val kind: String)
    /** [drawing]: an SVG that stands in the page itself. A lower [rank] is better. */
    private class Candidate(val address: String, val kind: String, val rank: Int, val drawing: String? = null)

    /** A website named in some words, like "logo of example.com". */
    fun named(words: String): String? = words.split(Regex("[\\s,;()“”\"]+")).map { it.trimEnd('.', '?', '!', ':') }
        .firstOrNull { Regex("(https?://)?([a-z0-9-]+\\.)+[a-z]{2,}(/\\S*)?", RegexOption.IGNORE_CASE).matches(it) }?.let(WebFetch::address)

    suspend fun find(context: Context, site: String, limit: Int = 6): List<Found> {
        val address = WebFetch.address(site) ?: throw WebFailure("This isn’t the address of a public website.")
        val host = FoundPicture.host(address)
        val candidates = try {
            val page = WebFetch.page(context, address)
            // The page once more as it was sent: it can hold its logo as a drawing, and names its list of icons.
            val html = quiet { WebFetch.source(context, page.url) }.orEmpty()
            page.pictures.mapNotNull(::rated) + listed(context, page.url, html) + drawn(page.url, html)
        } catch (failure: WebFailure) {
            // Some let nobody but browsers read their pages, and still give away their icon.
            val icon = quiet { WebFetch.picture(context, "https://${URI(address).host}/apple-touch-icon.png", 768) } ?: throw failure
            return listOf(Found(square(icon), address, "icon"))
        }
        if (listOf("x.com", "twitter.com").any { host == it || host.endsWith(".$it") } && candidates.none { "/profile_images/" in it.address })
            throw WebFailure("X shows profile pictures only to people who are signed in there. Use the website instead.")
        val best = candidates.sortedBy { it.rank }.distinctBy { it.drawing ?: it.address }.take(10)
        val few = Semaphore(5)
        val loaded = coroutineScope {
            best.map { one -> async {
                few.withPermit { withTimeoutOrNull(12_000) { quiet { load(context, one) } } }?.let { one to it }
            } }.awaitAll().filterNotNull()
        }
        // Too small to be sharp comes last, whatever it is.
        val found = loaded.filter { (_, image) -> maxOf(image.width, image.height) >= 32 }
            .sortedBy { (one, image) -> one.rank + if (maxOf(image.width, image.height) < 120) 100 else 0 }
            .take(limit).map { (one, image) -> withContext(Dispatchers.Default) { Found(square(image), one.address, one.kind) } }
        return found.ifEmpty { throw WebFailure("$host has no logo that can be used.") }
    }

    private suspend fun <T> quiet(act: suspend () -> T): T? = try { act() }
        catch (stop: CancellationException) { currentCoroutineContext().ensureActive(); null }
        catch (_: Exception) { null }

    private fun svg(address: String) = address.substringBefore('?').endsWith(".svg", true)

    private fun rated(picture: WebPicture): Candidate? {
        val side = maxOf(picture.width, picture.height)
        val rank = when (picture.kind) {
            "icon" -> if (svg(picture.url)) 0 else if (side >= 180 || "apple" in picture.url) 20 - minOf(side, 512) / 64 else 40
            "logo" -> if (svg(picture.url)) 25 else 30
            "preview" -> if (picture.url.contains("logo", true)) 32 else if ("/profile_images/" in picture.url) 1 else 60
            else -> return null
        }
        return Candidate(picture.url, picture.kind, rank)
    }

    /** The icons in the page's manifest, usually the largest there are. */
    private suspend fun listed(context: Context, base: String, html: String): List<Candidate> {
        val tag = Regex("<link\\b[^>]{0,600}\\brel=[\"']?manifest\\b[^>]{0,600}>", RegexOption.IGNORE_CASE).find(html)?.value ?: return emptyList()
        val target = resolve(base, Regex("\\bhref=[\"']?([^\"'\\s>]+)", RegexOption.IGNORE_CASE).find(tag)?.groupValues?.get(1) ?: return emptyList()) ?: return emptyList()
        val icons = quiet { JSONObject(WebFetch.source(context, target)).entries("icons") }.orEmpty()
        return icons.filter { "monochrome" !in it.string("purpose") }.take(20).mapNotNull { icon ->
            val address = resolve(target, icon.string("src")) ?: return@mapNotNull null
            val side = icon.string("sizes").lowercase().split(' ').mapNotNull { it.substringBefore('x').toIntOrNull() }.maxOrNull() ?: 0
            Candidate(address, "icon", if (svg(address)) 1 else if (side >= 180) 20 - minOf(side, 512) / 64 else 41)
        }
    }

    /** Drawings in the page's upper part that call themselves its logo. */
    private fun drawn(base: String, html: String): List<Candidate> {
        val found = ArrayList<Candidate>()
        var at = 0
        while (found.size < 3) {
            val open = html.indexOf("<svg", at, ignoreCase = true)
            if (open < 0) break
            val close = html.indexOf("</svg>", open, ignoreCase = true)
            if (close < 0) break
            at = close + 6
            if (at - open > 100_000 || open > html.length / 2) continue
            val named = html.substring(maxOf(0, open - 300), html.indexOf('>', open)).lowercase()
            if ("logo" in named || "brand" in named) found += Candidate(base, "logo", 26 + found.size, html.substring(open, at))
        }
        return found
    }

    private fun resolve(base: String, link: String) = runCatching { URI(base).resolve(link.trim().replace("&amp;", "&").replace(" ", "%20")).toString() }.getOrNull()
        ?.takeIf { it.startsWith("http", true) }?.let(WebFetch::address)

    private suspend fun load(context: Context, one: Candidate): Bitmap = when {
        one.drawing != null -> WebFetch.drawing(context, plain(one.drawing).toByteArray(), 768)
        svg(one.address) -> WebFetch.drawing(context, plain(WebFetch.source(context, one.address)).toByteArray(), 768)
        else -> WebFetch.picture(context, one.address, 768)
    }

    /** The drawing as it looks by day: what it would change for the night, or take from the page around it, isn't there. */
    internal fun plain(svg: String): String {
        var text = svg
        while (true) {
            val start = text.indexOf("@media")
            if (start < 0) break
            var depth = 0
            var end = text.indexOf('{', start)
            if (end < 0) break
            while (end < text.length) {
                if (text[end] == '{') depth++ else if (text[end] == '}' && --depth == 0) break
                end++
            }
            text = text.removeRange(start, minOf(end + 1, text.length))
        }
        text = text.replace("currentColor", "#000000", true)
        return if ("xmlns=" in text.substringBefore('>')) text else text.replaceFirst("<svg", "<svg xmlns=\"http://www.w3.org/2000/svg\"", true)
    }

    private fun square(image: Bitmap): Bitmap {
        val whole = wholePicture(image)
        if (whole.width == whole.height) return whole
        val side = minOf(whole.width, whole.height)
        return Bitmap.createBitmap(whole, (whole.width - side) / 2, (whole.height - side) / 2, side, side)
    }
}
