package org.telegram.friends

import org.junit.Assert.*
import org.junit.Test
import java.nio.file.Files
import java.io.File
import java.time.Instant
import org.json.JSONObject

class ChatLibraryTest {
    private val data = JSONObject("""{"rows":[{"conversation_id":"x","title":"A"},
        {"conversation_id":"z","title":"C"},{"conversation_id":"y","title":"B"}]}""")

    @Test fun chatOrderAndArchive() {
        val state = ChatIndex().pin("z").pin("y").archive("z").remind("x")
        assertEquals(listOf("B","A"), state.rows(data, null, false).map { it.string("title") })
        assertEquals("C", state.rows(data, null, true).single().string("title"))
        assertEquals("C", state.rows(data, "c", false).single().string("title"))
        assertEquals(listOf("C","A","B"), state.archive("z").pin("y").rows(data,null,false).map { it.string("title") })
        assertTrue(state.remind("x").reminders.isEmpty())
    }

    @Test fun persistedDraftRespectsStagingAndToken() {
        val dir = Files.createTempDirectory("chat-private").toFile()
        try {
            val outgoing = File(dir,"Outgoing").apply { mkdirs() }
            val voice = File(outgoing, "Voice.m4a").apply { writeText("clip") }
            val draft = Draft("good morning", listOf(voice))
            val state = ChatIndex().edit("y", draft).pin("y").archive("y")
            val bytes = state.encode()
            assertEquals("B", state.rows(data, "morning", false).single().string("title"))
            val saved = ChatIndex.decode(bytes, outgoing)
            assertEquals(draft.token, saved.drafts.getValue("y").token)
            assertEquals(voice.canonicalFile, saved.drafts.getValue("y").files.single())
            assertTrue(saved.edit("y", Draft()).drafts.isEmpty())
            voice.delete()
            val other = File(dir,"secret").apply { writeText("secret") }
            Files.createSymbolicLink(voice.toPath(), other.toPath())
            val invalid = ChatIndex.decode(bytes, outgoing).drafts.getValue("y")
            assertTrue(invalid.files.isEmpty())
            assertNotEquals(draft.token, invalid.token)
        } finally { dir.deleteRecursively() }
    }

    @Test fun solarThemeTracksLauncher() {
        val sz = Sky.cities.first { it.name == "Shenzhen" }
        val day = Instant.parse("2026-06-21T04:00:00Z").toEpochMilli()
        val night = day + 12 * 3600000
        assertFalse(Sky.colors(Sky.moment(day, sz.lat, sz.lon).t, false).dark)
        assertTrue(Sky.colors(Sky.moment(night, sz.lat, sz.lon).t, true).dark)
        val dusk = Sky.nextChange(day, sz.lat, sz.lon)
        assertTrue(dusk in day+60000 until night)
        assertTrue(Sky.moment(dusk, sz.lat, sz.lon).evening)
        assertFalse(Sky.colors(.56f, true).dark)
        assertTrue(Sky.colors(.561f, true).dark)
        assertEquals(0xFF000000.toInt(), Sky.colors(1f, true).top)
    }
}
