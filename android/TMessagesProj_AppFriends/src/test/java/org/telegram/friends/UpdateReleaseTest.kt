package org.telegram.friends

import java.io.File
import java.net.HttpURLConnection
import java.net.URL
import java.security.KeyPairGenerator
import java.security.Signature
import java.security.spec.ECGenParameterSpec
import java.util.Base64
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class UpdateReleaseTest {
    private val generator = KeyPairGenerator.getInstance("EC").apply { initialize(ECGenParameterSpec("secp256r1")) }
    private val pair = generator.generateKeyPair()
    private val key = Base64.getEncoder().encodeToString(pair.public.encoded)
    private fun valid() = JSONObject().put("schema", 1).put("build", 42).put("platform", "android-arm64")
        .put("version", "0.5").put("file", "42.apk").put("size", 1234).put("sha256", "ab".repeat(32))
        .put("notes", "Faster calls")
    private fun sign(payload: JSONObject): String {
        val bytes = payload.toString().toByteArray()
        val sig = Signature.getInstance("SHA256withECDSA").run { initSign(pair.private); update(bytes); sign() }
        return JSONObject().put("payload", Base64.getEncoder().encodeToString(bytes))
            .put("signature", Base64.getEncoder().encodeToString(sig)).toString()
    }

    @Test fun signedBuildAndTampering() {
        val envelope = sign(valid())
        assertEquals(42, Release.parse(envelope, key).build)
        val wrong = Base64.getEncoder().encodeToString(generator.generateKeyPair().public.encoded)
        assertThrows(UntrustedUpdate::class.java) { Release.parse(envelope, wrong) }
        val changed = JSONObject(envelope).put("payload", Base64.getEncoder().encodeToString(
            valid().put("size", 1).toString().toByteArray()))
        assertThrows(UntrustedUpdate::class.java) { Release.parse(changed.toString(), key) }
    }

    @Test fun rejectBadSignedFields() {
        for ((field, value) in listOf("build" to 0, "build" to -2, "build" to "42", "build" to 4294967338L,
            "file" to "../42.apk", "file" to "43.apk", "file" to "https://other.test/42.apk",
            "size" to 0, "size" to 268435457L, "size" to 1.4, "size" to "100",
            "platform" to "macos-arm64", "version" to "   ", "schema" to 2, "notes" to "a".repeat(1001),
            "sha256" to "00", "sha256" to "gg".repeat(32)
        )) assertThrows(field, UntrustedUpdate::class.java) { Release.parse(sign(valid().put(field, value)), key) }
    }

    @Test fun rejectMalformedOrOversizedFeed() {
        for (value in listOf("", "{}", "x".repeat(MAX_FEED + 1), sign(valid()).dropLast(4))) {
            assertThrows(UntrustedUpdate::class.java) { Release.parse(value, key) }
        }
    }

    private val asset = "SZChat-android-arm64.apk"
    private val prefix = "/casimir-engineering/sz-chat/releases/download/"

    @Test fun exactGitHubRedirectTargets() {
        val origin = URL("https://github.com/casimir-engineering/sz-chat/releases/latest/download/")
        val path = "${prefix}preview-0.5-42/$asset"
        fun allowed(url: String) = releaseRedirect(URL(url), origin, asset, false)
        assertTrue(allowed("https://github.com$path"))
        assertTrue(allowed("https://release-assets.githubusercontent.com/github-production-release-asset/42?sig=abc"))
        assertTrue(allowed("https://objects.githubusercontent.com:443/github-production-release-asset/42"))
        for (bad in listOf("http://github.com$path", "https://github.com:8443$path", "https://user@github.com$path",
            "https://github.com$path#fragment", "https://github.com${prefix}$asset",
            "https://github.com${prefix}a/b/$asset", "https://github.com${prefix}%2e%2e/$asset",
            "https://github.com${prefix}42/other.apk", "https://github.com/other/repo/releases/download/42/$asset",
            "https://release-assets.githubusercontent.com.evil.test/x", "https://objects.githubusercontent.com@evil.test/x",
            "https://evil.test@objects.githubusercontent.com/x", "https://127.0.0.1$path"
        )) assertFalse(bad, allowed(bad))
    }

    private class Reply(url: URL, val status: Int, val body: String = "", val range: String? = null,
                        val location: String? = null) : HttpURLConnection(url) {
        var closed = false
        override fun connect() = Unit
        override fun disconnect() { closed = true }
        override fun usingProxy() = false
        override fun getResponseCode() = status
        override fun getHeaderField(name: String?) = when (name) {
            "Content-Range" -> range
            "Location" -> location
            else -> null
        }
        override fun getContentLengthLong() = body.length.toLong()
        override fun getInputStream() = body.byteInputStream()
    }

    @Test fun keepsTagAndRangeAcrossRedirects() {
        val replies = mutableListOf<Reply>()
        val github = GitHubRelease { url ->
            when (replies.size) {
                0 -> Reply(url, 302, location = "${prefix}preview-42/SZChat-android-arm64.json")
                1 -> Reply(url, 200, "manifest")
                2 -> Reply(url, 302, location = "${prefix}preview-43/$asset")
                else -> error("Followed a different tag")
            }.also { replies.add(it) }
        }
        assertEquals("manifest", github.fetchRelease())
        assertThrows(UntrustedUpdate::class.java) { github.open(asset, 2) }
        assertEquals("${prefix}preview-42/$asset", replies.last().url.path)
        assertEquals("bytes=2-", replies.last().getRequestProperty("Range"))
        assertTrue(replies.all { it.closed })
    }

    private val release = Release(42, "0.5", 6, "ab".repeat(32), "")
    private fun withPartial(block: (File) -> Unit) {
        val part = File.createTempFile("sz-update-", ".part")
        try {
            part.writeText("ab")
            block(part)
        } finally {
            part.delete()
        }
    }

    @Test fun fallbackSkipsOutageAndInvalidFeedAndResumesDirectly() = withPartial { part ->
        val blocked = GitHubRelease { throw java.io.IOException("offline") }
        val portal = GitHubRelease(updateMirrors.first()) { Reply(it, 200, "<html>") }
        val base = updateMirrors.last()
        val replies = mutableListOf<Reply>()
        val mirror = GitHubRelease(base) { url ->
            when (url.toString()) {
                base + "latest/SZChat-android-arm64.json" -> Reply(url, 200, sign(valid()))
                base + "builds/42/$asset" -> Reply(url, 206, "cdef", "bytes 2-5/6")
                else -> error("Unexpected URL $url")
            }.also { replies.add(it) }
        }
        val selected = listOf(blocked, portal, mirror).firstVerified {
            assertEquals(42, Release.parse(it.fetchRelease(), key).build)
            it
        }
        release.download(selected, part, { true }) {}
        assertEquals("abcdef", part.readText())
        assertEquals("bytes=2-", replies.last().getRequestProperty("Range"))
        assertTrue(replies.all { it.closed })
    }

    @Test fun mirrorOriginsAreFixedAndForbidRedirects() {
        assertThrows(IllegalArgumentException::class.java) { GitHubRelease("https://other.test/") }
        val redirect = GitHubRelease(updateMirrors.first()) {
            Reply(it, 302, location = "https://github.com${prefix}preview-42/$asset")
        }
        assertThrows(UntrustedUpdate::class.java) { redirect.open(asset, build = 42) }
    }

    @Test fun rejectedResumeRetriesOnceWithoutRange() {
        for (scenario in 0..3) withPartial { part ->
            val replies = mutableListOf<Reply>()
            val github = GitHubRelease { url ->
                when (replies.size) {
                    0 -> when (scenario) {
                        0 -> Reply(url, 416)
                        1 -> Reply(url, 206, "xxxx", "bytes 1-4/6")
                        2 -> Reply(url, 206, "xxxx")
                        else -> Reply(url, 206, "xx", "bytes 2-5/6")
                    }
                    1 -> Reply(url, 200, "abcdef")
                    else -> error("Too many retries")
                }.also { replies.add(it) }
            }
            release.download(github, part, { true }) {}
            assertEquals(listOf("bytes=2-", null), replies.map { it.getRequestProperty("Range") })
            assertTrue(replies.all { it.closed })
            assertEquals("abcdef", part.readText())
        }
    }

    @Test fun repeatedRejectionsFailClosed() = withPartial { part ->
        var attempts = 0
        val github = GitHubRelease { url ->
            check(++attempts <= 2)
            Reply(url, 416)
        }
        assertThrows(UntrustedUpdate::class.java) { release.download(github, part, { true }) {} }
        assertEquals(2, attempts)
        assertFalse(part.exists())
    }

    @Test fun appendOnlyCorrectPartialResponse() {
        for (status in listOf(200, 206)) withPartial { part ->
            val replies = mutableListOf<Reply>()
            val github = GitHubRelease { url ->
                when (replies.size) {
                    0 -> Reply(url, 302, location = "${prefix}preview-42/$asset")
                    1 -> if (status == 206) Reply(url, 206, "cdef", "bytes 2-5/6") else Reply(url, 200, "abcdef")
                    else -> error("Unexpected retry")
                }.also { replies.add(it) }
            }
            release.download(github, part, { true }) {}
            assertEquals("abcdef", part.readText())
            assertEquals(listOf("bytes=2-", "bytes=2-"), replies.map { it.getRequestProperty("Range") })
            assertTrue(replies.all { it.closed })
        }
    }
}
