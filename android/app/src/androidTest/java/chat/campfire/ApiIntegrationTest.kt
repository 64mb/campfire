package chat.campfire

import androidx.test.platform.app.InstrumentationRegistry
import java.io.File
import java.io.IOException
import java.util.concurrent.CountDownLatch
import java.util.concurrent.LinkedBlockingQueue
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import java.util.concurrent.TimeUnit
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class ApiIntegrationTest {
    private val context = InstrumentationRegistry.getInstrumentation().targetContext

    @Test fun repeatedDeactivationCancelsAnInFlightHttpsRequest() = runBlocking {
        TestCampfireServer(tls = true).use { server ->
            val client = Api(server.origin, SessionStore(context))
            val releaseResponse = CountDownLatch(1)
            server.olderResponseGate = releaseResponse
            try {
                client.json("/api/v1/session", credentials())
                val pending = async(Dispatchers.IO) {
                    runCatching { client.request("/api/v1/rooms/1/messages?before=10") }
                }
                server.olderRequests.awaitItem()
                InstrumentationRegistry.getInstrumentation().runOnMainSync {
                    client.deactivate()
                    assertFalse(client.isActive)
                    client.deactivate()
                }
                assertTrue(withTimeout(2_000) { pending.await() }.exceptionOrNull() is IOException)
            } finally {
                releaseResponse.countDown()
                client.clearSession()
            }
        }
    }

    @Test fun cancellingASlowRoomReleasesTheNextSelection() = runBlocking {
        MockWebServer().use { server ->
            server.enqueue(MockResponse().setHeadersDelay(4, TimeUnit.SECONDS).setBody("{}"))
            server.enqueue(MockResponse().setBody("""{"messages":[]}"""))
            val client = Api(server.url("/").toString().removeSuffix("/"), SessionStore(context))
            try {
                val pending = launch(Dispatchers.IO) { client.messagePage(1) }
                val request = withContext(Dispatchers.IO) { server.takeRequest(5, TimeUnit.SECONDS) }
                assertEquals("/api/v1/rooms/1/messages", request?.path)
                withTimeout(2_000) {
                    pending.cancelAndJoin()
                    assertEquals(0, client.messagePage(2).getJSONArray("messages").length())
                }
            } finally {
                client.deactivate()
            }
        }
    }

    @Test fun historyReusesOnlyPagesUnaffectedByKnownChanges() = runBlocking {
        var requests = 0
        val ids = (1L..241L).toMutableList()
        var edited: Long? = null
        fun fetch(cursor: Long?): JSONObject {
            requests++
            val end = if (cursor == null) ids.size else ids.indexOf(cursor)
            val page = ids.subList(maxOf(end - 40, 0), end)
            val rows = page.map { id ->
                JSONObject().put("id", id).put("created_at", "2026-04-15T12:00:00.000Z")
                    .put("creator", JSONObject().put("id", 1).put("name", "Reader"))
                    .put("body", JSONObject().put("plain_text", if (id == edited) "edited" else "message $id"))
            }
            return JSONObject().put("messages", org.json.JSONArray(rows)).put("before", if (end > 40) page.first() else JSONObject.NULL)
        }

        val initial = MessageHistory((41L..240L).map { Message(it, 1, "Reader", null, "message $it", "2026-04-15T12:00:00.000Z", null) }, 41)
        val full = initial.refresh(null, ::fetch)
        assertEquals(6, requests)
        requests = 0
        val current = initial.refresh(setOf(241), ::fetch)
        assertEquals(1, requests)
        assertEquals(41L, current.before)
        assertEquals(full.messages.filter { it.id >= 41 }, current.messages)

        edited = 210
        requests = 0
        val updated = current.refresh(setOf(210, 241), ::fetch)
        assertEquals(1, requests)
        assertEquals("edited", updated.messages.single { it.id == 210L }.text)
        edited = 81
        ids.remove(41L)
        val older = updated.refresh(setOf(41, 81, 241), ::fetch)
        assertEquals("edited", older.messages.single { it.id == 81L }.text)
        assertEquals(ids, older.messages.map { it.id })
        assertNull(older.before)

        ids.remove(101L)
        edited = 71
        val resumed = older.refresh(null, ::fetch)
        assertEquals(ids, resumed.messages.map { it.id })
        assertEquals("edited", resumed.messages.single { it.id == 71L }.text)
        ids.addAll(242L..290L)
        assertEquals(ids, resumed.refresh(setOf(290), ::fetch).messages.map { it.id })
    }

    @Test fun changesIncludeConfirmationAndEveryMessageInABurst() = runBlocking {
        val events = HistoryEvents()
        events.changed(null)
        events.changed(12)
        assertTrue(events.awaitChange())
        assertNull(events.takeChanges())
        events.changed(13)
        assertTrue(events.awaitChange())
        events.changed(15)
        assertEquals(setOf(13L, 15L), events.takeChanges())
        repeat(41) { events.changed(it + 1L) }
        assertTrue(events.awaitChange())
        assertNull(events.takeChanges())
        events.close()
        assertFalse(events.awaitChange())
    }

    @Test fun foregroundSubscriptionDistinguishesChangesFromReconnections() {
        TestCampfireServer().use { server ->
            val client = Api(server.origin, SessionStore(context))
            try {
                client.json("/api/v1/session", credentials())
                val events = LinkedBlockingQueue<Long>()
                val connection = client.socket(1, { events.add(it ?: 0) }, {})
                try {
                    val socket = server.subscriptions.awaitItem().socket
                    assertEquals(0L, events.awaitItem())
                    assertTrue(socket.send("""{"message":{"type":"messages_changed","room_id":1,"message_id":12}}"""))
                    assertEquals(12L, events.awaitItem())
                    assertTrue(socket.send("""{"message":{"type":"messages_changed","room_id":1}}"""))
                    assertEquals(0L, events.awaitItem())
                } finally {
                    connection.cancel()
                }
            } finally {
                client.clearSession()
            }
        }
    }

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
                val disconnected = LinkedBlockingQueue<Unit>()
                val connection = client.socketRooms(listOf(1, 2), { changed.add(it) }, { disconnected.add(Unit) })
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

                    assertTrue(first.socket.close(1001, "going away"))
                    disconnected.awaitItem()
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
