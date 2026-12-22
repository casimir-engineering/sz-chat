package org.telegram.friends

import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test
import java.io.File
import java.nio.file.Files

class ProtocolTest {
    @Test fun rowsIgnoreMissingIdsNullsAndDuplicates() {
        val list = JSONObject("""{"rows":[null,{},{"conversation_id":"x","title":"Zoe","subtitle":null},
            {"conversation_id":"x"},{"conversation_id":"y","subtitle":"Hello"}]}""")
        assertEquals(listOf("x", "y"), dialogs(list, null).map { it.string("conversation_id") })
        assertEquals("x", dialogs(list, "zoE").single().string("conversation_id"))
        assertEquals("y", dialogs(list, "helLO").single().string("conversation_id"))
        assertTrue(dialogs(list, "null").isEmpty())
        assertTrue(dialogs(null, null).isEmpty())
    }

    @Test fun retryUsesSameTokenUntilDraftChanges() {
        val draft = Draft("你好")
        val first = draft.fields("bob")
        assertEquals("bob", first.getString("conversation_id"))
        assertEquals("你好", first.getString("text"))
        assertFalse(first.has("attachments"))
        assertEquals(first.getString("client_token"), draft.fields("bob").getString("client_token"))
        assertNotEquals(first.getString("client_token"), Draft("你好").fields("bob").getString("client_token"))
    }

    @Test fun attachmentsAndFileOnlySendsUseDifferentFields() {
        val file = File("sample.txt")
        val message = Draft("Hi", listOf(file)).fields("alice")
        val files = Draft("", listOf(file)).fields("alice")
        assertEquals(file.absolutePath, message.getJSONArray("attachments").getJSONObject(0).getString("path"))
        assertEquals(file.name, files.getJSONArray("files").getJSONObject(0).getString("display_name"))
        assertFalse(files.has("text"))
        assertFalse(files.has("attachments"))
    }

    @Test fun filePickerRejectsLinksOutsideItsOwnStagingFolder() {
        val root = Files.createTempDirectory("messenger-test").toFile()
        try {
            val folder = File(root, "outgoing").apply { mkdir() }
            val dir = File(folder, "1").apply { mkdir() }
            val real = File(dir, "picked").apply { writeText("file") }
            val other = File(root, "other").apply { writeText("private") }
            val link = Files.createSymbolicLink(File(dir, "link").toPath(), other.toPath()).toFile()
            val paths = JSONArray().apply {
                for (file in listOf(real, real, other, link)) put(JSONObject().put("path", file.absolutePath))
            }
            assertEquals(listOf(real.canonicalFile), stagedFiles(folder, paths.toString()))
            assertEquals(listOf(real.canonicalFile), stagedFiles(folder, JSONObject().put("files", paths).toString()))
        } finally {
            root.deleteRecursively()
        }
    }

    @Test(expected = IllegalArgumentException::class)
    fun rejectEmptyDraft() { Draft("  ").fields("alice") }
}
