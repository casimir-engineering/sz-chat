package org.telegram.friends

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class ScannedFriendsIdTest {
    @Test fun canonicalQrRoundTripsEveryV1Word() {
        val words = requireNotNull(javaClass.getResourceAsStream("/friends-id-words-v1.txt"))
            .bufferedReader().useLines { lines -> lines.dropWhile { it.startsWith('#') }.toList() }
        assertEquals(2048, words.size)
        for (word in words) assertEquals("$word-$word", scannedFriendsId("$word-$word"))
        assertEquals("zoology-abruptly-acclaim", scannedFriendsId("zoology-abruptly-acclaim"))
    }

    @Test fun friendsCodecNormalization() {
        for (separator in listOf("-", " ", ".", "_", "—", "–", "−", "。", "　", " ", "\t", "・", "--__..", "‑", "‐")) {
            assertEquals("abacus-ability", scannedFriendsId("  ABACUS${separator}Ability  \n"))
        }
        assertEquals("abacus-ability", scannedFriendsId("ａｂａｃｕｓ ａｂｉｌｉｔｙ"))
        assertEquals("abacus-ability-zoology", scannedFriendsId("abacus.ability_zoology"))
        assertEquals("abacus-ability", scannedFriendsId(" ".repeat(242) + "abacus-ability"))
        assertNull(scannedFriendsId(" ".repeat(243) + "abacus-ability"))
        for (bad in listOf("", "   ", "abacus", "abacus-notaword", "abacus-ability-zoology-laundry",
                "abacus-ability!", "abacus+ability")) assertNull(bad, scannedFriendsId(bad))
    }

    @Test fun extractsOnlyOneDistinctIdFromProfileText() {
        val profile = """
            Your profile and ID
            Name friends see
            Raph
            Your ID
            cottage‑violet
            Copy
            Add someone by ID
            Their ID
            Send request
            Two words, like amber‑falcon.
        """.trimIndent()
        assertEquals("cottage-violet", scannedFriendsId(profile))
        assertEquals("cottage-violet", scannedFriendsId("SZ Chat\nYour ID: Cottage — Violet\nCopy"))
        assertEquals("cottage-violet", scannedFriendsId("Friends ID\r\ncottage violet\r\nSend request"))
        assertEquals("cottage-violet", scannedFriendsId("cottage-violet\nCOTTAGE_VIOLET"))
        assertNull(scannedFriendsId("cottage-violet\namber-falcon"))
        assertNull(scannedFriendsId("Friends ID: cottage-violet\nYour ID: amber falcon"))
        assertNull(scannedFriendsId("Send request"))
        assertNull(scannedFriendsId("Settings\nSend request\nCamera Gallery"))
        assertEquals("send-request", scannedFriendsId("send-request"))
    }

    @Test fun completeStandaloneHandleOnly() {
        assertEquals("falcon-amber", scannedFriendsId("  @falcon-amber\n"))
        assertEquals("abacus-ability-zoology", scannedFriendsId("@abacus-ability-zoology"))
        for (bad in listOf("@example", "@alice-bob", "@fa1con-amber", "@falcon-amber.com",
            "contact @falcon-amber", "@falcon-amber\ncottage-violet", "@@falcon-amber", "me@falcon-amber")) {
            assertNull(bad, scannedFriendsId(bad))
        }
    }

    @Test fun lineBreaksDoNotTruncateThreeWordId() {
        assertEquals("abacus-ability-zoology", scannedFriendsId("abacus‑\nability-zoology"))
        assertEquals("abacus-ability-zoology", scannedFriendsId("abacus-ability-\r\nzoology"))
        assertEquals("abacus-ability", scannedFriendsId("abacus\nability"))
        assertNull(scannedFriendsId("Send\nrequest"))
    }

    @Test fun limitedUniqueOpticalSubstitutions() {
        assertEquals("amber-falcon", scannedFriendsId("Friends lD: arnber-fa1c0n"))
        assertEquals("amber-falcon", scannedFriendsId("AMBER‑faIcon"))
        assertEquals("silver-fox", scannedFriendsId("silver-fox"))
        assertEquals("sliver-fox", scannedFriendsId("sliver-fox"))
        // Both silver and sliver fit this scan.
        assertNull(scannedFriendsId("s1lver-fox"))
        assertNull(scannedFriendsId("s1lver-fox\namber-falcon"))
        assertNull(scannedFriendsId("amber-falcun"))
        assertNull(scannedFriendsId("аmber-falcon")) // Cyrillic a
    }

    @Test fun ignoresLinksKeysCommandsAndMalformedInput() {
        for (input in listOf(
            "https://example.com/amber-falcon", "szfriends:add?id=amber-falcon&key=abc",
            "szfriends:add?id=amber-falcon", "intent://add\namber-falcon", "tel:123\namber-falcon",
            "BEGIN:VCARD\namber-falcon\nEND:VCARD", "{\"id\":\"amber-falcon\"}", "amber-falcon@example.net",
            "amber-\u202efalcon", "amber\u200b-falcon", "amber-falcon\u0000", "amber-falcon\n" + "x".repeat(4096)
        )) assertNull(input, scannedFriendsId(input))
    }
}
