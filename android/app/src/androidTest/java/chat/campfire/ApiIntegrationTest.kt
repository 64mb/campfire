package chat.campfire

import androidx.test.platform.app.InstrumentationRegistry
import java.io.File
import java.util.concurrent.LinkedBlockingQueue
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class ApiIntegrationTest {
    private val context = InstrumentationRegistry.getInstrumentation().targetContext

    @Test fun sessionRoomsHistoryAndDownloadsUseTheSameAuthenticatedOrigin() {
        TestCampfireServer().use { server ->
            val store = SessionStore(context)
            store.clear()
            val client = Api(server.origin, store)
            val file = File.createTempFile("download-", ".txt", context.cacheDir)
            try {
                assertEquals(R.string.error_session, assertThrows(ApiFailure::class.java) {
                    client.request("/api/v1/me")
                }.resource)
                assertEquals(R.string.error_credentials, assertThrows(ApiFailure::class.java) {
                    client.json("/api/v1/session", credentials("wrong password"))
                }.resource)

                client.json("/api/v1/session", credentials())
                val (origin, cookies) = checkNotNull(store.load())
                assertEquals(server.origin, origin)
                assertEquals(server.sessionCookie, "session=${cookies.single().value}")

                val resumed = Api(origin, store, cookies)
                try {
                    assertEquals(1, JSONObject(resumed.request("/api/v1/me")).getJSONObject("user").getInt("id"))
                    val rooms = JSONObject(resumed.request("/api/v1/rooms")).getJSONArray("rooms")
                    assertEquals("Projects", rooms.getJSONObject(1).getString("name"))
                    val latest = JSONObject(resumed.request("/api/v1/rooms/1/messages"))
                    val older = JSONObject(resumed.request("/api/v1/rooms/1/messages?before=${latest.getLong("before")}"))
                    assertEquals(9, older.getJSONArray("messages").getJSONObject(0).getInt("id"))
                    assertTrue(older.isNull("before"))

                    resumed.download("/files/agenda.txt", file)
                    assertEquals("Agenda contents", file.readText())
                    assertEquals(server.sessionCookie, server.downloadedFiles.awaitItem().getHeader("Cookie"))
                    assertEquals(R.string.error_origin, assertThrows(ApiFailure::class.java) {
                        resumed.download("/files/cross-origin", file)
                    }.resource)
                    assertTrue(server.downloadedFiles.isEmpty())

                    resumed.request("/api/v1/session", method = "DELETE")
                    assertEquals("DELETE", server.signOuts.awaitItem().method)
                    assertTrue(checkNotNull(store.load()).second.isEmpty())
                    val replay = Api(origin, store, cookies)
                    try {
                        assertEquals(R.string.error_session, assertThrows(ApiFailure::class.java) {
                            replay.request("/api/v1/me")
                        }.resource)
                    } finally {
                        replay.deactivate()
                    }
                } finally {
                    resumed.clearSession()
                }
                assertNull(store.load())
            } finally {
                file.delete()
                client.clearSession()
            }
        }
    }

    @Test fun actionCableSubscribesToBothRoomsAndRoutesMessageEvents() {
        TestCampfireServer().use { server ->
            val store = SessionStore(context)
            val client = Api(server.origin, store)
            try {
                client.json("/api/v1/session", credentials())
                val changed = LinkedBlockingQueue<Long>()
                val connection = client.socketRooms(listOf(1, 2), { changed.add(it) }, {})
                try {
                    val first = server.subscriptions.awaitItem()
                    val second = server.subscriptions.awaitItem()
                    assertEquals("actioncable-v1-json", first.request.getHeader("Sec-WebSocket-Protocol"))
                    assertEquals(server.sessionCookie, first.request.getHeader("Cookie"))
                    assertEquals(setOf(1L, 2L), listOf(first, second).map {
                        assertEquals("subscribe", it.command)
                        assertEquals("MobileRoomChannel", it.identifier.getString("channel"))
                        it.identifier.getLong("room_id")
                    }.toSet())
                    assertEquals(setOf(1L, 2L), setOf(changed.awaitItem(), changed.awaitItem()))

                    assertTrue(first.socket.send("""{"message":{"type":"messages_changed","room_id":2}}"""))
                    assertEquals(2L, changed.awaitItem())
                } finally {
                    connection.cancel()
                }
            } finally {
                client.clearSession()
            }
        }
    }

    private fun credentials(password: String = "password"): JSONObject =
        JSONObject().put("email_address", "reader@example.test").put("password", password)
}
