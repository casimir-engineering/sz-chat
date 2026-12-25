package org.telegram.friends

import android.content.Context
import android.content.pm.PackageInfo
import android.content.pm.PackageManager
import org.json.JSONObject
import java.io.File
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL
import java.security.KeyFactory
import java.security.MessageDigest
import java.security.Signature
import java.security.spec.X509EncodedKeySpec
import java.util.Base64
import kotlin.coroutines.cancellation.CancellationException

internal const val MAX_FEED = 16384
private const val MAX_APK = 256L * 1024 * 1024
internal class UntrustedUpdate : Exception()
/** What changed from the build [from], whose package has the SHA-256 [base]. */
internal data class Delta(val from: Int, val base: String, val size: Long, val sha256: String)
/** A file to fetch: its name in the release [build], and what the signed manifest says of it. */
internal class Parcel(val name: String, val build: Int, val size: Long, val sha256: String)

internal data class Release(val build: Int, val version: String, val size: Long, val sha256: String, val notes: String,
                            val deltas: List<Delta> = emptyList()) {
    val parcel get() = Parcel("$ASSET.apk", build, size, sha256)
    fun parcel(delta: Delta) = Parcel("$ASSET-from-${delta.from}.zst", build, delta.size, delta.sha256)

    companion object {
        fun parse(envelope: String, key: String): Release {
            try {
                require(envelope.toByteArray().size <= MAX_FEED)
                val json = JSONObject(envelope)
                val b64 = Base64.getDecoder()
                val payload = b64.decode(json.getString("payload"))
                val verifier = Signature.getInstance("SHA256withECDSA")
                verifier.initVerify(KeyFactory.getInstance("EC").generatePublic(X509EncodedKeySpec(b64.decode(key))))
                verifier.update(payload)
                require(verifier.verify(b64.decode(json.getString("signature"))))
                val data = JSONObject(payload.decodeToString(throwOnInvalidSequence = true))
                require(data.get("schema") == 1 && data.get("platform") == "android-arm64")
                val build = data.get("build") as Int
                val size = when (val size = data.get("size")) {
                    is Long -> size
                    is Int -> size.toLong()
                    else -> error("size")
                }
                val version = data.get("version") as String
                val notes = data.get("notes") as String
                val hash = data.get("sha256") as String
                require(build > 0 && size in 1..MAX_APK && data.get("file") == "$build.apk")
                require(hash.matches(Regex("[0-9a-f]{64}")))
                require(version.isNotBlank() && version.codePointCount(0, version.length) <= 64 &&
                    version.none(Char::isISOControl) && notes.codePointCount(0, notes.length) <= 1000)
                return Release(build, version, size, hash, notes, deltas(data, build, size))
            } catch (_: Exception) {
                throw UntrustedUpdate()
            }
        }
    }

    // The publisher key authenticates metadata. The local Android package signer
    // independently restricts replacements to this app's existing identity.
    fun verify(context: Context, file: File) {
        if (file.length() != size) throw UntrustedUpdate()
        if (sha256(file) != sha256) throw UntrustedUpdate()
        val pm = context.packageManager
        val flags = PackageManager.GET_SIGNING_CERTIFICATES
        fun signers(info: PackageInfo) = info.signingInfo?.apkContentsSigners?.toSet().orEmpty()
        val current = pm.getPackageInfo(context.packageName, flags)
        val candidate = pm.getPackageArchiveInfo(file.absolutePath, flags) ?: throw UntrustedUpdate()
        val ours = signers(current)
        if (candidate.packageName != context.packageName || candidate.longVersionCode != build.toLong() ||
            candidate.longVersionCode <= current.longVersionCode || ours.isEmpty() || signers(candidate) != ours ||
            (candidate.applicationInfo?.minSdkVersion ?: Int.MAX_VALUE) > android.os.Build.VERSION.SDK_INT
        ) throw UntrustedUpdate()
    }
}

private const val ASSET = "SZChat-android-arm64"

internal fun sha256(file: File): String {
    val digest = MessageDigest.getInstance("SHA-256")
    file.inputStream().use { input ->
        val buf = ByteArray(64 * 1024)
        while (true) {
            val n = input.read(buf)
            if (n < 0) break
            digest.update(buf, 0, n)
        }
    }
    return digest.digest().joinToString("") { "%02x".format(it) }
}

// An entry that isn't understood is left out: the whole package is always there.
private fun deltas(data: JSONObject, build: Int, whole: Long): List<Delta> {
    val rows = data.optJSONArray("deltas") ?: return emptyList()
    val hash = Regex("[0-9a-f]{64}")
    return (0 until minOf(rows.length(), 32)).mapNotNull { i ->
        val row = rows.optJSONObject(i)?.takeIf { it.optString("format") == "zstd-patch-1" } ?: return@mapNotNull null
        Delta(row.optInt("from"), row.optString("from_sha256"), row.optLong("size"), row.optString("sha256"))
            .takeIf { it.from in 1 until build && it.size in 1 until whole && it.base.matches(hash) && it.sha256.matches(hash) }
    }
}
private const val TAGGED = "/casimir-engineering/sz-chat/releases/download/"

internal fun releaseRedirect(url: URL, origin: URL, name: String, fixture: Boolean): Boolean {
    if (url.userInfo != null || url.ref != null || url.protocol != origin.protocol) return false
    if (url.authority != url.host && url.authority != "${url.host}:${url.port}") return false
    if (fixture) {
        if (url.host != origin.host || url.port != origin.port || url.host !in listOf("127.0.0.1", "10.0.2.2")) return false
    } else {
        if (url.protocol != "https" || url.port !in listOf(-1, 443)) return false
        if (url.host in listOf("release-assets.githubusercontent.com", "objects.githubusercontent.com")) return true
        if (url.host != "github.com") return false
    }
    val path = url.path
    val prefix = if (fixture && path.startsWith("/_github_asset/")) "/_github_asset/" else TAGGED
    if (!path.startsWith(prefix)) return false
    val parts = path.removePrefix(prefix).split('/')
    return parts.size == 2 && parts[1] == name && parts[0].matches(Regex("[A-Za-z0-9][A-Za-z0-9._-]{0,95}"))
}

// Never persist GitHub's expiring CDN links. Resolve the release tag again
// on every check, retaining it for that check's payload and ranged requests.
// HTTPS names from the signed Friends bootstrap v4. A relay is a cache
// only. No runtime peer, JSON field or redirect can add an update origin.
internal val updateMirrors = listOf(
    "https://friends.meerkat.orgabots.com/sz-chat/",
    "https://friends-iroh.numberslabs.com/sz-chat/",
)

internal class GitHubRelease(private val relay: String? = null, private val connect: (URL) -> HttpURLConnection = { it.openConnection() as HttpURLConnection }) {
    init { require(relay == null || relay in updateMirrors) }
    private val origin = URL(BuildConfig.UPDATE_BASE)
    @Volatile private var pinned: URL? = null
    // Where the redirects of a file lead, for the pieces of this download.
    @Volatile private var asset: Pair<String, URL>? = null

    /** An answer with exactly the bytes [from]..[last] of the file. [opened] gets every connection before it is used. */
    fun piece(from: Long, last: Long, parcel: Parcel, opened: (HttpURLConnection) -> Unit): HttpURLConnection {
        val known = asset?.takeIf { it.first == parcel.name }
        var http = try { open(parcel.name, from, parcel.build, last, opened) }
            catch (e: IOException) { asset = null; throw e }
        if (known != null && http.responseCode != 206) {
            // The address found before holds for a while only.
            http.disconnect()
            asset = null
            http = open(parcel.name, from, parcel.build, last, opened)
        }
        when (http.responseCode) {
            206 -> if (http.getHeaderField("Content-Range") != "bytes $from-$last/${parcel.size}" ||
                http.contentLengthLong >= 0 && http.contentLengthLong != last - from + 1) throw WrongAnswer()
            200, 416 -> throw WrongAnswer()
            404 -> throw java.io.FileNotFoundException()
            else -> throw IOException("Download unavailable")
        }
        return http
    }

    fun open(name: String, offset: Long = 0, build: Int? = null, last: Long? = null,
             opened: (HttpURLConnection) -> Unit = {}): HttpURLConnection {
        var url = asset?.takeIf { last != null && it.first == name }?.second ?: if (relay == null) URL(pinned ?: origin, name) else {
            val path = if (build == null) "latest/$ASSET.json" else "builds/$build/$name"
            URL(relay + path)
        }
        repeat(5) {
            val http = connect(url)
            try {
                opened(http)
                http.connectTimeout = 5_000
                http.readTimeout = if (build == null) 8_000 else if (last != null) 10_000 else 30_000
                http.instanceFollowRedirects = false
                http.useCaches = false
                http.setRequestProperty("Accept-Encoding", "identity")
                http.setRequestProperty("Cache-Control", "no-cache")
                if (last != null) http.setRequestProperty("Range", "bytes=$offset-$last")
                else if (offset > 0) http.setRequestProperty("Range", "bytes=$offset-")
                if (http.responseCode !in listOf(301, 302, 303, 307, 308)) {
                    if (last != null && http.responseCode == 206) asset = name to url
                    return http
                }
                if (relay != null) throw UntrustedUpdate()
                url = URL(url, http.getHeaderField("Location") ?: throw UntrustedUpdate())
                if (!releaseRedirect(url, origin, name, BuildConfig.UPDATE_TEST)) throw UntrustedUpdate()
                if (url.host == origin.host && url.path.startsWith(TAGGED)) {
                    val tag = URL(url, ".")
                    if (pinned != null && tag.path != pinned?.path) throw UntrustedUpdate()
                    pinned = tag
                }
            } catch (e: Exception) {
                http.disconnect()
                throw e
            }
            http.disconnect()
        }
        throw UntrustedUpdate()
    }
}

internal fun GitHubRelease.fetchRelease(): String {
    val connection = open("$ASSET.json")
    try {
        if (connection.responseCode != 200) throw IOException("Feed unavailable")
        if (connection.contentLengthLong > MAX_FEED) throw UntrustedUpdate()
        return connection.inputStream.use { input ->
            val bytes = ByteArray(MAX_FEED + 1)
            var used = 0
            while (used <= MAX_FEED) {
                val n = input.read(bytes, used, bytes.size - used)
                if (n < 0) break
                used += n
            }
            if (used > MAX_FEED) throw UntrustedUpdate()
            String(bytes, 0, used, Charsets.UTF_8)
        }
    } finally {
        connection.disconnect()
    }
}

internal fun Release.download(github: GitHubRelease, part: File, active: () -> Boolean, progress: (Long) -> Unit) {
    var offset = part.length()
    if (offset == size) return
    if (offset > size) {
        if (!part.delete()) throw IOException()
        offset = 0
    }
    while (true) {
        if (!active()) throw CancellationException()
        val connection = github.open("$ASSET.apk", offset, build)
        try {
            val status = connection.responseCode
            val invalidRange = status == 206 && (
                connection.getHeaderField("Content-Range") != "bytes $offset-${size - 1}/$size" ||
                (connection.contentLengthLong >= 0 && connection.contentLengthLong != size - offset))
            if (status == 416 || invalidRange) {
                // A rejected resume gets one fresh request. Never append the
                // wrong bytes or let a persisted offset cause an endless retry.
                if (offset == 0L) throw UntrustedUpdate()
                if (!part.delete()) throw IOException("Cannot reset partial download")
                offset = 0
                continue
            }
            if (status == 200) offset = 0
            else if (status != 206) throw IOException("Download unavailable")
            receive(connection, part, offset, active, progress)
            return
        } finally {
            connection.disconnect()
        }
    }
}

private fun Release.receive(connection: HttpURLConnection, part: File, offset: Long, active: () -> Boolean, progress: (Long) -> Unit) {
    if (connection.contentLengthLong > size - offset) throw UntrustedUpdate()
    if (part.parentFile!!.usableSpace < size - offset + 8L * 1024 * 1024) throw NoSpaceLeft()
    connection.inputStream.use { input ->
        java.io.FileOutputStream(part, offset > 0).use { out ->
            val buf = ByteArray(64 * 1024)
            var total = offset
            while (true) {
                if (!active()) throw CancellationException()
                val n = input.read(buf)
                if (n < 0) break
                total += n
                if (total > size) throw UntrustedUpdate()
                out.write(buf, 0, n)
                progress(total)
            }
            out.fd.sync()
            if (total != size) throw IOException("Interrupted")
        }
    }
}

internal fun updateSources(): List<GitHubRelease> = buildList {
    add(GitHubRelease())
    if (!BuildConfig.UPDATE_TEST) updateMirrors.forEach { add(GitHubRelease(it)) }
}

// A captive portal or a proxy can return HTML with status 200. Verify before
// choosing the source. Preserve the most informative error if every source fails.
internal inline fun <T> List<GitHubRelease>.firstVerified(attempt: (GitHubRelease) -> T): T {
    var error: Exception? = null
    for (source in this) {
        try { return attempt(source) }
        catch (e: UntrustedUpdate) { error = e }
        catch (e: IOException) { if (error == null) error = e }
    }
    throw error ?: IOException("No update sources")
}
