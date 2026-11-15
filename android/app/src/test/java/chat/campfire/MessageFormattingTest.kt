package chat.campfire

import org.junit.Assert.assertEquals
import org.junit.Test
import java.time.LocalDate
import java.time.ZoneId
import java.util.Locale

class MessageFormattingTest {
    private fun message(id: Long, author: Long) = Message(id, author, "Same name", null, "Hello", "", null)

    @Test fun groupsByIdentityAndRecomputesAfterPagination() {
        val page = listOf(message(3, 7), message(4, 7), message(5, 8), message(6, 7))
        assertEquals(setOf(3L, 5L, 6L), messageGroupStarts(page))
        val older = listOf(message(1, 9), message(2, 7))
        assertEquals(setOf(1L, 2L, 5L, 6L), messageGroupStarts(older + page))
        assertEquals(emptySet<Long>(), messageGroupStarts(emptyList()))
    }

    @Test fun alwaysFormatsLocalTimeWith24Hours() {
        val zone = ZoneId.of("Europe/Moscow")
        val today = LocalDate.of(2026, 11, 15)
        assertEquals("16:05", messageTimestamp("2026-11-15T13:05:00Z", zone, today, Locale.US))
        assertEquals("14 Nov, 03:05", messageTimestamp("2026-11-14T00:05:00Z", zone, today, Locale.US))
        assertEquals("", messageTimestamp("invalid", zone, today, Locale.US))
    }
}
