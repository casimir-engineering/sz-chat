package org.telegram.friends

import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class NativeProfileTest {
    @Test fun squareMatchesPortraitLandscapeAndPannedEdges() {
        assertEquals(ProfileCrop(0, 150, 600), profileCrop(600, 900, 1f, 300f, 450f))
        assertEquals(ProfileCrop(150, 0, 600), profileCrop(900, 600, 1f, 450f, 300f))
        assertEquals(ProfileCrop(0, 451, 150), profileCrop(900, 601, 4f, -8f, 900f))
        assertEquals(ProfileCrop(450, 0, 150), profileCrop(600, 901, 5f, 800f, -100f))
        assertEquals(ProfileCrop(0, 0, 1), profileCrop(1, 1, 4f, .5f, .5f))
    }

    @Test fun revokeRequiresTheActionForThatExactDownload() {
        val id = "EBESExQVFhcYGRobHB0eHw"
        val other = "IiMkJSYnKCkqKywtLi8wMQ"
        val action = JSONObject().put("action", "revoke_link").put("link_id", id)
        val row = JSONObject().put("link_id", id)
        assertNull(profileDownloadId(row))
        assertEquals(id, profileDownloadId(row.put("revoke", action)))
        assertNull(profileDownloadId(row.put("link_id", other)))
        action.put("link_id", other).put("action", "reset_friend_link")
        assertNull(profileDownloadId(row))
        action.put("link_id", "").put("action", "revoke_link")
        assertNull(profileDownloadId(row.put("link_id", "")))
    }
}
