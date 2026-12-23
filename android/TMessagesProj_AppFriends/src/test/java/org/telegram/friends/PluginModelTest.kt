package org.telegram.friends

import kotlinx.coroutines.runBlocking
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class PluginModelTest {
    @Test fun appsAndThreadsDecodeWithoutConvertingVirtualThreadsToChats() = runBlocking {
        val calls = mutableListOf<Pair<String, JSONObject>>()
        val store = PluginStore { kind, args ->
            calls += kind to args
            when (kind) {
                "plugin_apps" -> JSONObject().put("apps", JSONArray().put(JSONObject()
                    .put("app_id", "opaque").put("peer_id", "peer").put("source", "example.chat")
                    .put("name", "Example").put("linked", false).put("unread", 2).put("thread_count", 3)))
                "plugin_threads" -> JSONObject().put("threads", JSONArray().put(JSONObject()
                    .put("thread_id", "thread").put("title", "A thread").put("sender", "Ada")
                    .put("text", "Hello").put("timestamp_ms", 100L).put("unread", 2)
                    .put("can_reply", true).put("event_id", "event").put("match_id", ""))).put("more", false)
                else -> JSONObject()
            }
        }
        store.load()
        val app = store.apps.single()
        assertEquals("opaque", app.id)
        assertFalse(app.linked)
        assertEquals(2, app.unread)
        val thread = PluginThread.decode(store.threads(app.id, "hello").getJSONArray("threads").getJSONObject(0))
        assertEquals("thread", thread.id)
        assertEquals("event", thread.eventId)
        assertEquals("hello", calls.last().second.getString("query"))
    }

    @Test fun historyReadAndReplyStayBoundToExactAppThreadAndTarget() = runBlocking {
        val calls = mutableListOf<Pair<String, JSONObject>>()
        val store = PluginStore { kind, args ->
            calls += kind to args
            when (kind) {
                "plugin_history" -> JSONObject().put("messages", JSONArray().put(JSONObject()
                    .put("seq", 7).put("event_id", "event-7").put("sender", "Ada").put("text", "Hello")
                    .put("timestamp_ms", 100L).put("outgoing", false).put("status", "received")))
                    .put("more", false).put("can_reply", true).put("event_id", "event-7").put("title", "UI review")
                "plugin_reply" -> JSONObject().put("status", "queued")
                else -> JSONObject()
            }
        }
        val history = store.history("app", "thread")
        assertEquals(7L, history.messages.single().seq)
        store.read("app", "thread", 7)
        assertEquals("queued", store.reply("app", "thread", history.eventId, "Thanks"))
        val read = calls.single { it.first == "plugin_read" }.second
        val reply = calls.single { it.first == "plugin_reply" }.second
        assertEquals("app", read.getString("app_id"))
        assertEquals("thread", read.getString("thread_id"))
        assertEquals(7, read.getInt("seq"))
        assertEquals("event-7", reply.getString("event_id"))
        assertEquals(32, reply.getString("client_token").length)
        assertTrue("a\uD83D\uDE00b".takeCodePoints(2) == "a\uD83D\uDE00")
    }
}
