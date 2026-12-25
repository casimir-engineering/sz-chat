package org.telegram.friends

import android.content.Context
import android.graphics.Bitmap
import android.graphics.ImageDecoder
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.util.Base64
import androidx.core.text.HtmlCompat
import coil3.ImageLoader
import coil3.request.CachePolicy
import coil3.request.ImageRequest
import coil3.request.SuccessResult
import coil3.request.allowHardware
import coil3.svg.SvgDecoder
import coil3.toBitmap
import kotlinx.coroutines.*
import kotlinx.coroutines.channels.Channel
import java.io.ByteArrayOutputStream
import java.io.IOException
import java.net.HttpURLConnection
import java.net.Inet4Address
import java.net.InetAddress
import java.net.Proxy
import java.net.Socket
import java.net.URI
import java.net.URL
import java.net.URLDecoder
import java.net.URLEncoder
import java.nio.ByteBuffer
import java.nio.charset.Charset
import javax.net.ssl.HttpsURLConnection
import javax.net.ssl.SSLSocketFactory

internal class WebHit(val title: String, val url: String, val text: String)
internal class WebLink(val label: String, val url: String)
/** [kind]: icon, logo, preview or image. */
internal class WebPicture(val url: String, val label: String, val width: Int, val height: Int, val kind: String)
/** [pictures]: those most likely to stand for the site come first. */
internal class WebPage(val url: String, val title: String, val text: String, val links: List<WebLink>, val pictures: List<WebPicture>)

/** [message] can be shown to the person. */
internal class WebFailure(message: String) : Exception(message)

/**
 * Pages and pictures from the public web. Only https, only public addresses, no cookies, no scripts, nothing kept, and
 * nothing in a request about the person or the phone. What comes back is data from strangers.
 */
internal object WebFetch {
    private const val CLIENT = "Mozilla/5.0 (compatible; SZChat)"
    private const val PAGE = 2 * 1024 * 1024
    private const val PICTURE = 8 * 1024 * 1024
    private const val DRAWING = 512 * 1024
    private const val HOPS = 5

    private class Answer(val url: String, val type: String, val bytes: ByteArray)

    /** The address as it may be opened, or null. */
    fun address(raw: String): String? {
        var text = raw.trim()
        if (text.length > 2000) return null
        if ("://" !in text) text = "https://$text"
        if (text.startsWith("http://", true)) text = "https://" + text.substring(7)
        val uri = runCatching { URI(text.replace(" ", "%20")) }.getOrNull() ?: return null
        val host = uri.host?.lowercase()?.trimEnd('.') ?: return null
        if (!uri.scheme.equals("https", true) || uri.rawUserInfo != null || uri.port !in setOf(-1, 443)) return null
        // Names only. A number could be a device at home, written in one of many ways.
        if ('.' !in host || ':' in host || host.substringAfterLast('.').none(Char::isLetter)) return null
        if (listOf("local", "localhost", "internal", "lan", "home", "arpa", "test", "invalid", "onion").any { host.endsWith(".$it") }) return null
        val path = uri.rawPath.orEmpty().ifEmpty { "/" }
        return "https://$host$path" + uri.rawQuery?.let { "?$it" }.orEmpty()
    }

    /** With a VPN, names can lead to stand-in addresses that only the VPN understands. */
    internal fun public(address: InetAddress, vpn: Boolean): Boolean {
        if (address.isAnyLocalAddress || address.isLoopbackAddress || address.isLinkLocalAddress ||
            address.isSiteLocalAddress || address.isMulticastAddress) return false
        val b = address.address.map { it.toInt() and 255 }
        if (address is Inet4Address) return when {
            b[0] == 0 || b[0] == 10 || b[0] == 127 || b[0] >= 224 -> false
            b[0] == 100 && b[1] in 64..127 -> false
            b[0] == 169 && b[1] == 254 || b[0] == 172 && b[1] in 16..31 || b[0] == 192 && b[1] == 168 -> false
            b[0] == 192 && b[1] == 0 && b[2] in setOf(0, 2) || b[0] == 198 && b[1] == 51 && b[2] == 100 -> false
            b[0] == 203 && b[1] == 0 && b[2] == 113 -> false
            b[0] == 198 && b[1] in 18..19 -> vpn
            else -> true
        }
        if (b[0] == 0xfc && b[1] == 0) return vpn
        // Only global addresses, and none that carries an IPv4 address inside.
        return b[0] and 0xe0 == 0x20 && !(b[0] == 0x20 && b[1] == 0x02) && !(b[0] == 0x20 && b[1] == 0x01 && b[2] == 0 && b[3] == 0) &&
            !(b[0] == 0x20 && b[1] == 0x01 && b[2] == 0x0d && b[3] == 0xb8)
    }

    private fun vpn(context: Context): Boolean {
        val manager = context.getSystemService(ConnectivityManager::class.java) ?: return false
        return manager.getNetworkCapabilities(manager.activeNetwork)?.hasTransport(NetworkCapabilities.TRANSPORT_VPN) == true
    }

    /** Looks at the address really connected to, before anything is said to it. */
    private class Guarded(private val inner: SSLSocketFactory, private val vpn: Boolean) : SSLSocketFactory() {
        override fun getDefaultCipherSuites(): Array<String> = inner.defaultCipherSuites
        override fun getSupportedCipherSuites(): Array<String> = inner.supportedCipherSuites
        override fun createSocket(socket: Socket, host: String, port: Int, autoClose: Boolean): Socket {
            val reached = socket.inetAddress
            if (reached == null || !public(reached, vpn)) { socket.close(); throw IOException("Not a public address") }
            return inner.createSocket(socket, host, port, autoClose)
        }
        override fun createSocket(host: String, port: Int): Socket = throw IOException("Unsupported")
        override fun createSocket(host: String, port: Int, local: InetAddress, localPort: Int): Socket = throw IOException("Unsupported")
        override fun createSocket(host: InetAddress, port: Int): Socket = throw IOException("Unsupported")
        override fun createSocket(host: InetAddress, port: Int, local: InetAddress, localPort: Int): Socket = throw IOException("Unsupported")
    }

    /** A search engine and its own parts. Some words, such as "!w", make it pass the search on to another website. */
    private fun within(host: String, engine: String) = host.equals(engine, true) || host.endsWith(".$engine", true)

    /** [cut]: a longer answer is used up to [limit] instead of refused. [engine]: the answer comes from there or not at all. */
    private suspend fun get(context: Context, raw: String, accept: String, limit: Int, cut: Boolean, engine: String? = null): Answer = try {
        withTimeout(40_000) { withContext(Dispatchers.IO) {
            val vpn = vpn(context)
            var next = address(raw) ?: throw WebFailure("This address can’t be opened. Only public https pages can.")
            repeat(HOPS + 1) {
                val url = URL(next)
                if (engine != null && !within(url.host, engine)) throw WebFailure("No answer")
                val found = runInterruptible { InetAddress.getAllByName(url.host) }
                if (found.isEmpty() || found.any { !public(it, vpn) }) throw WebFailure("${url.host} isn’t a public website.")
                val connection = url.openConnection(Proxy.NO_PROXY) as HttpsURLConnection
                val stop = launch(start = CoroutineStart.UNDISPATCHED) { try { awaitCancellation() } finally { connection.disconnect() } }
                try {
                    connection.sslSocketFactory = Guarded(connection.sslSocketFactory, vpn)
                    connection.instanceFollowRedirects = false
                    connection.useCaches = false
                    connection.connectTimeout = 10_000
                    connection.readTimeout = 15_000
                    // Android's own would name the phone's model.
                    connection.setRequestProperty("User-Agent", CLIENT)
                    connection.setRequestProperty("Accept", accept)
                    val code = connection.responseCode
                    if (code in setOf(301, 302, 303, 307, 308)) {
                        val target = connection.getHeaderField("Location") ?: throw WebFailure("${url.host} didn’t answer properly.")
                        next = resolve(next, target) ?: throw WebFailure("${url.host} leads to an address that can’t be opened.")
                        return@repeat
                    }
                    if (code != HttpURLConnection.HTTP_OK) throw WebFailure(when (code) {
                        404, 410 -> "${url.host} has no such page."
                        401, 403, 429 -> "${url.host} doesn’t let apps read this page."
                        else -> "${url.host} didn’t answer properly."
                    })
                    val output = ByteArrayOutputStream()
                    connection.inputStream.use { input ->
                        val buffer = ByteArray(32768)
                        while (true) {
                            ensureActive()
                            val count = input.read(buffer)
                            if (count < 0) break
                            if (output.size() + count > limit) {
                                if (!cut) throw WebFailure("This picture is too large.")
                                output.write(buffer, 0, limit - output.size())
                                break
                            }
                            output.write(buffer, 0, count)
                        }
                    }
                    return@withContext Answer(next, connection.contentType.orEmpty().lowercase(), output.toByteArray())
                } finally {
                    stop.cancel()
                    connection.disconnect()
                }
            }
            throw WebFailure("This address leads in circles.")
        } }
    } catch (_: TimeoutCancellationException) {
        throw WebFailure("The website took too long to answer.")
    } catch (_: IOException) {
        currentCoroutineContext().ensureActive()
        throw WebFailure("The website can’t be reached.")
    }

    /** A link on a page, as an address that may be opened. */
    private fun resolve(base: String, link: String): String? {
        val clean = link.trim().replace(" ", "%20")
        if (clean.isEmpty() || clean.startsWith("#")) return null
        val full = runCatching { URI(base).resolve(clean).toString() }.getOrNull() ?: return null
        return if (full.startsWith("https://", true) || full.startsWith("http://", true)) address(full) else null
    }

    suspend fun page(context: Context, url: String): WebPage {
        val answer = get(context, url, "text/html,application/xhtml+xml,text/plain;q=0.8", PAGE, cut = true)
        if (answer.type.startsWith("image/")) return WebPage(answer.url, "", "", emptyList(), listOf(WebPicture(answer.url, "", 0, 0, "image")))
        if (answer.type.isNotEmpty() && !answer.type.startsWith("text/") && "html" !in answer.type && "xml" !in answer.type)
            throw WebFailure("This isn’t a page that can be read.")
        return withContext(Dispatchers.Default) { read(answer.url, decode(answer), "text/plain" in answer.type) }
    }

    /** The text of a page or of a service's answer as it came, for those who know its form. */
    suspend fun source(context: Context, url: String, engine: String? = null): String {
        val answer = get(context, url, "text/html,application/json;q=0.9,application/xml;q=0.8,text/plain;q=0.7", PAGE, cut = true, engine = engine)
        if (!answer.type.startsWith("text/") && listOf("html", "xml", "json").none { it in answer.type }) throw WebFailure("This isn’t a page that can be read.")
        return withContext(Dispatchers.Default) { decode(answer) }
    }

    private fun decode(answer: Answer): String {
        val head = String(answer.bytes, 0, minOf(answer.bytes.size, 2048), Charsets.ISO_8859_1)
        val name = Regex("charset=[\"']?([A-Za-z0-9_:.-]+)", RegexOption.IGNORE_CASE).let { it.find(answer.type) ?: it.find(head) }
        val charset = name?.let { runCatching { Charset.forName(it.groupValues[1]) }.getOrNull() } ?: Charsets.UTF_8
        return String(answer.bytes, charset)
    }

    private fun plain(html: String) = (if ('&' in html) HtmlCompat.fromHtml(html.replace("<", "&lt;"), HtmlCompat.FROM_HTML_MODE_LEGACY).toString() else html)
        .replace(Regex("\\s+"), " ").trim()

    private class Mark(val name: String, val closing: Boolean, val values: Map<String, String>, val end: Int)

    /** The tag at [start], read by hand: a broken page must not cost more than its length. */
    private fun mark(html: String, start: Int): Mark? {
        var at = start + 1
        val closing = html.getOrNull(at) == '/'
        if (closing) at++
        val from = at
        while (at < html.length && (html[at].isLetterOrDigit() || html[at] == '-' || html[at] == ':')) at++
        if (at == from) return null
        val name = html.substring(from, at).lowercase()
        val values = HashMap<String, String>()
        while (at < html.length && html[at] != '>') {
            if (html[at].isWhitespace() || html[at] == '/' || html[at] == '=') { at++; continue }
            val key = at
            while (at < html.length && !html[at].isWhitespace() && html[at] != '=' && html[at] != '>' && html[at] != '/') at++
            if (at == key) { at++; continue }
            val field = html.substring(key, at).lowercase()
            while (at < html.length && html[at].isWhitespace()) at++
            var value = ""
            if (html.getOrNull(at) == '=') {
                at++
                while (at < html.length && html[at].isWhitespace()) at++
                val quote = html.getOrNull(at)
                if (quote == '"' || quote == '\'') {
                    val close = html.indexOf(quote, at + 1).let { if (it < 0) html.length else it }
                    value = html.substring(at + 1, close)
                    at = minOf(close + 1, html.length)
                } else {
                    val open = at
                    while (at < html.length && !html[at].isWhitespace() && html[at] != '>') at++
                    value = html.substring(open, at)
                }
            }
            if (values.size < 40) values.putIfAbsent(field, value)
        }
        return Mark(name, closing, values, minOf(at + 1, html.length))
    }

    private val silent = setOf("script", "style", "noscript", "svg", "template", "iframe")
    private val breaks = setOf("p", "br", "div", "li", "tr", "h1", "h2", "h3", "h4", "h5", "h6", "section", "article", "header", "footer", "ul", "ol", "table", "blockquote")

    internal fun read(url: String, html: String, text: Boolean = false): WebPage {
        if (text) return WebPage(url, "", html.take(60_000), emptyList(), emptyList())
        val words = StringBuilder()
        val links = LinkedHashMap<String, String>()
        val pictures = ArrayList<Pair<Int, WebPicture>>()
        var title = ""
        var link: String? = null
        var linkFrom = 0
        fun picture(raw: String?, label: String, width: Int, height: Int, kind: String, rank: Int) {
            val target = raw?.let { resolve(url, plain(it)) } ?: return
            if (pictures.size < 300) pictures += rank to WebPicture(target, plain(label).take(120), width, height, kind)
        }
        var at = 0
        while (at < html.length) {
            val open = html.indexOf('<', at).let { if (it < 0) html.length else it }
            if (open > at && words.length < 200_000) words.append(html, at, open)
            if (open == html.length) break
            if (html.startsWith("<!--", open)) {
                at = html.indexOf("-->", open + 4).let { if (it < 0) html.length else it + 3 }
                continue
            }
            val tag = mark(html, open)
            if (tag == null) { at = open + 1; continue }
            at = tag.end
            val v = tag.values
            if (!tag.closing && (tag.name in silent || tag.name == "title")) {
                val close = html.indexOf("</${tag.name}", at, ignoreCase = true).let { if (it < 0) html.length else it }
                if (tag.name == "title" && title.isEmpty()) title = plain(html.substring(at, close)).take(300)
                at = close
                continue
            }
            when (tag.name) {
                "a" -> if (tag.closing) {
                    link?.let { target ->
                        val label = plain(words.substring(minOf(linkFrom, words.length))).take(120)
                        if (label.isNotEmpty() && links.size < 400) links.putIfAbsent(target, label)
                    }
                    link = null
                } else {
                    link = v["href"]?.let { resolve(url, plain(it)) }
                    linkFrom = words.length
                }
                "link" -> {
                    val rel = v["rel"].orEmpty().lowercase()
                    val side = v["sizes"].orEmpty().lowercase().split(' ').mapNotNull { it.substringBefore('x').toIntOrNull() }.maxOrNull() ?: 0
                    val drawing = v["href"].orEmpty().substringBefore('?').endsWith(".svg", true)
                    if ("apple-touch-icon" in rel) picture(v["href"], "Website icon", side, side, "icon", 1000 + side)
                    else if (rel.split(' ').any { it == "icon" }) picture(v["href"], "Website icon", side, side, "icon", if (drawing) 900 else 300 + side)
                }
                "meta" -> if (v["property"] == "og:image" || v["name"] == "twitter:image") picture(v["content"], "Preview picture", 0, 0, "preview", 400)
                "img" -> {
                    val source = v["src"]?.takeUnless { it.startsWith("data:") || it.isBlank() } ?: v["data-src"]
                        ?: v["srcset"]?.substringBefore(',')?.trim()?.substringBefore(' ')
                    val logo = listOf("src", "alt", "class", "id").any { v[it].orEmpty().contains("logo", true) }
                    val width = v["width"]?.toIntOrNull() ?: 0
                    val height = v["height"]?.toIntOrNull() ?: 0
                    // The site's own logo stands near the top. Those further down are often its customers'.
                    val early = if (open < html.length / 4) 50 else 0
                    picture(source, v["alt"].orEmpty().ifBlank { v["title"].orEmpty() }, width, height,
                        if (logo) "logo" else "image", (if (logo) 700 else 100) + early)
                }
            }
            if (tag.name in breaks) words.append('\n')
        }
        // Where a page names none, browsers look here too.
        picture("/favicon.ico", "Website icon", 0, 0, "icon", 200)
        val body = words.lineSequence().map(::plain).filter { it.isNotEmpty() }.joinToString("\n").take(60_000)
        return WebPage(url, title, body, links.map { WebLink(it.value, it.key) },
            pictures.sortedByDescending { it.first }.map { it.second }.distinctBy { it.url }.take(40))
    }

    /** A picture at most [side] wide and high. */
    suspend fun picture(context: Context, url: String, side: Int = 1024): Bitmap {
        val answer = get(context, url, "image/*", PICTURE, cut = false)
        val head = String(answer.bytes, 0, minOf(answer.bytes.size, 1024), Charsets.UTF_8)
        if ("svg" in answer.type || "<svg" in head) return drawing(context, answer.bytes, side)
        return try { withContext(Dispatchers.Default) { plainBitmap(ImageDecoder.createSource(ByteBuffer.wrap(answer.bytes)), side) } }
            catch (cancel: CancellationException) { throw cancel }
            catch (_: Exception) { throw WebFailure("This isn’t a picture that can be used.") }
    }

    /** A drawing made of shapes only: nothing it names is loaded, and none that would grow without end is drawn. */
    internal suspend fun drawing(context: Context, bytes: ByteArray, side: Int): Bitmap {
        val text = String(bytes, Charsets.UTF_8)
        fun has(word: String) = text.contains(word, true)
        val uses = Regex("<(?:[a-z]+:)?use\\b", RegexOption.IGNORE_CASE).findAll(text).take(21).count()
        if (bytes.size > DRAWING || '\u0000' in text || has("<!DOCTYPE") && has("[") && has("<!ENTITY") || has("<!ENTITY") ||
            Regex("<(?:[a-z]+:)?image\\b", RegexOption.IGNORE_CASE).containsMatchIn(text) || has("<foreignObject") || uses > 20)
            throw WebFailure("This picture can’t be used.")
        val loader = ImageLoader.Builder(context).memoryCache(null).diskCache(null).build()
        try {
            val request = ImageRequest.Builder(context).data(bytes).size(side, side).allowHardware(false)
                .memoryCachePolicy(CachePolicy.DISABLED).diskCachePolicy(CachePolicy.DISABLED).networkCachePolicy(CachePolicy.DISABLED)
                .decoderFactory(SvgDecoder.Factory()).build()
            val result = withTimeoutOrNull(10_000) { loader.execute(request) } as? SuccessResult
            return result?.image?.toBitmap() ?: throw WebFailure("This picture can’t be used.")
        } finally { loader.shutdown() }
    }

    /**
     * The first search site that answers with something. The second starts a moment later: where the first can't be
     * reached at all, nobody should have to wait for it to give up.
     */
    suspend fun search(context: Context, query: String, limit: Int = 8): List<WebHit> = supervisorScope {
        val words = URLEncoder.encode(query.trim().take(300), "UTF-8")
        suspend fun ask(engine: String, address: String, read: (String) -> List<WebHit>): List<WebHit> = withTimeoutOrNull(12_000) {
            val page = decode(get(context, address, "text/html", PAGE, cut = true, engine = engine))
            val hits = withContext(Dispatchers.Default) { read(page) }
            // A site that wants to know whether a person asks gave no answer. That is never got around.
            if (hits.isEmpty() && listOf("anomaly-modal", "captcha", "turnstile").any { page.contains(it, true) }) throw WebFailure("No answer")
            hits
        } ?: throw WebFailure("No answer")
        val answers = Channel<Result<List<WebHit>>>(2)
        suspend fun caught(act: suspend () -> List<WebHit>) = try { Result.success(act()) }
            catch (failure: WebFailure) { currentCoroutineContext().ensureActive(); Result.failure(failure) }
        val first = launch { answers.send(caught { ask("duckduckgo.com", "https://html.duckduckgo.com/html/?q=$words", ::duck) }) }
        val second = launch {
            withTimeoutOrNull(2_000) { first.join() }
            answers.send(caught { ask("bing.com", "https://www.bing.com/search?q=$words", ::bing) })
        }
        try {
            val both = mutableListOf<Result<List<WebHit>>>()
            repeat(2) {
                val next = answers.receive()
                next.getOrNull()?.takeIf { it.isNotEmpty() }?.let { hits -> return@supervisorScope hits.distinctBy { it.url }.take(limit) }
                both += next
            }
            if (both.all { it.isFailure }) throw WebFailure("The web search can’t be reached.")
            emptyList()
        } finally { first.cancel(); second.cancel() }
    }

    private fun strip(html: String) = plain(html.replace(Regex("<[^>]*>"), ""))

    internal fun duck(html: String): List<WebHit> = html.split("result__a\"").drop(1).mapNotNull { part ->
        val href = Regex("href=\"([^\"]+)\"").find(part)?.groupValues?.get(1)?.let(::plain) ?: return@mapNotNull null
        val target = if ("uddg=" in href) URLDecoder.decode(href.substringAfter("uddg=").substringBefore('&'), "UTF-8") else href
        // Advertisements lead through the search site itself.
        val url = address(target)?.takeUnless { "duckduckgo.com/" in it } ?: return@mapNotNull null
        val text = part.substringAfter("result__snippet", "").substringAfter('>').substringBefore("</a>")
        WebHit(strip(part.substringAfter('>').substringBefore("</a>")), url, strip(text).take(400))
    }

    internal fun bing(html: String): List<WebHit> = html.split("<li class=\"b_algo\"").drop(1).mapNotNull { part ->
        val heading = part.substringAfter("<h2", "").substringBefore("</h2>")
        val href = Regex("href=\"([^\"]+)\"").find(heading)?.groupValues?.get(1)?.let(::plain) ?: return@mapNotNull null
        val target = Regex("[?&]u=a1([A-Za-z0-9_-]+)").find(href)?.groupValues?.get(1)
            ?.let { runCatching { String(Base64.decode(it, Base64.URL_SAFE or Base64.NO_PADDING), Charsets.UTF_8) }.getOrNull() } ?: href
        val url = address(target)?.takeUnless { "bing.com/ck/" in it } ?: return@mapNotNull null
        val text = part.substringAfter("<p", "").substringAfter('>').substringBefore("</p>")
        WebHit(strip(heading.substringAfter('>')), url, strip(text).take(400))
    }
}
