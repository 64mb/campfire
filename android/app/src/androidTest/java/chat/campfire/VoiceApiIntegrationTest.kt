package chat.campfire

import androidx.test.platform.app.InstrumentationRegistry
import kotlinx.coroutines.runBlocking
import okhttp3.Cookie
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test
import java.util.concurrent.TimeUnit

class VoiceApiIntegrationTest {
    @Test fun signalingUsesRoomRoutesAndTheExistingSession() = runBlocking {
        MockWebServer().use { server ->
            val origin = server.startLoopback()
            val instrumentation = InstrumentationRegistry.getInstrumentation()
            val store = SessionStore(instrumentation.targetContext)
            val cookie = Cookie.Builder().name("session").value("voice-session").hostOnlyDomain("127.0.0.1").build()
            val api = Api(origin, store, listOf(cookie))
            val peer = "ef874378-67c4-476d-b121-3c83c0c763f0"
            try {
                server.enqueue(MockResponse().setBody("""
                    {"available":true,"enabled":false,"can_manage":true,"peer_active":null,
                    "participants":[{"user_id":7,"name":"Player","slot":2}],
                    "ice_servers":[{"urls":"stun:voice.example"},{"urls":["turn:relay.example"],"username":"user","credential":"pass"}]}
                """.trimIndent()))
                val status = api.voiceStatus(42)
                assertTrue(status.available)
                assertFalse(status.enabled)
                assertTrue(status.canManage)
                assertEquals(VoiceParticipant(7, "Player", 2), status.participants.single())
                assertEquals(listOf("stun:voice.example"), status.iceServers[0].urls)
                assertNull(status.iceServers[0].credential)
                assertEquals(listOf("turn:relay.example"), status.iceServers[1].urls)
                assertEquals("user", status.iceServers[1].username)
                assertEquals("pass", status.iceServers[1].credential)
                assertNull(status.peerActive)

                server.enqueue(MockResponse().setBody("""{"enabled":true}"""))
                api.setRoomVoice(42, true)

                server.enqueue(MockResponse().setBody("""{"id":"$peer","sdp":"answer","slot":2}"""))
                val joined = api.joinVoice(42, "offer")
                assertEquals(peer, joined.id)
                assertEquals("answer", joined.sdp)
                assertEquals(2, joined.slot)

                server.enqueue(MockResponse().setBody("""
                    {"available":true,"enabled":true,"can_manage":true,"peer_active":false,"participants":[],"ice_servers":[]}
                """.trimIndent()))
                assertEquals(false, api.voiceStatus(42, peer).peerActive)

                server.enqueue(MockResponse().setResponseCode(204))
                api.leaveVoice(42, peer)

                server.enqueue(MockResponse().setResponseCode(409))
                val error = runCatching { api.joinVoice(42, "offer") }.exceptionOrNull() as ApiFailure
                assertEquals(409, error.status)

                val requests = List(6) { checkNotNull(server.takeRequest(5, TimeUnit.SECONDS)) }
                assertEquals(listOf("GET", "PATCH", "POST", "GET", "DELETE", "POST"), requests.map { it.method })
                assertEquals(listOf(
                    "/rooms/42/voice", "/rooms/42/voice", "/rooms/42/voice/join",
                    "/rooms/42/voice?peer_id=$peer", "/rooms/42/voice/peers/$peer", "/rooms/42/voice/join",
                ), requests.map { it.path })
                for (request in requests) {
                    assertEquals("session=voice-session", request.getHeader("Cookie"))
                    assertEquals(origin, request.getHeader("Origin"))
                    assertEquals("same-origin", request.getHeader("Sec-Fetch-Site"))
                }
                assertTrue(JSONObject(requests[1].body.readUtf8()).getBoolean("enabled"))
                assertEquals("offer", JSONObject(requests[2].body.readUtf8()).getString("sdp"))
            } finally {
                // [VoiceCallService] releases its signaling client on the main thread
                instrumentation.runOnMainSync { api.deactivate() }
            }
        }
    }
}
