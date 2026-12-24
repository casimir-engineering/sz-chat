package org.telegram.friends

import kotlinx.coroutines.runBlocking
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Test

class PluginModelTest {
    @Test fun appsDecode() = runBlocking {
        val store = PluginStore { kind, _ ->
            when (kind) {
                "plugin_apps" -> JSONObject().put("apps", JSONArray().put(JSONObject()
                    .put("app_id", "opaque").put("peer_id", "peer").put("source", "example.chat")
                    .put("name", "Example").put("linked", false).put("unread", 2).put("thread_count", 3)))
                else -> JSONObject()
            }
        }
        store.load()
        val app = store.apps.single()
        assertEquals("opaque", app.id)
        assertFalse(app.linked)
        assertEquals(2, app.unread)
    }
}
