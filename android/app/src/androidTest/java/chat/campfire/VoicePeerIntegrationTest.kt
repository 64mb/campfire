package chat.campfire

import android.Manifest
import android.content.Context
import android.content.ContextWrapper
import android.content.pm.PackageManager
import android.media.AudioManager
import androidx.test.core.app.ActivityScenario
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.rule.GrantPermissionRule
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout
import okhttp3.Cookie
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

class VoicePeerIntegrationTest {
    @get:Rule
    val microphonePermission: GrantPermissionRule = GrantPermissionRule.grant(Manifest.permission.RECORD_AUDIO)

    @Test fun missingNetworkStatePermissionFailsBeforeNativeStartup() = runBlocking {
        val target = InstrumentationRegistry.getInstrumentation().targetContext
        assertEquals(PackageManager.PERMISSION_GRANTED, target.checkSelfPermission(Manifest.permission.ACCESS_NETWORK_STATE))
        val denied = object : ContextWrapper(target) {
            override fun getApplicationContext(): Context = this
            override fun checkSelfPermission(permission: String): Int =
                if (permission == Manifest.permission.ACCESS_NETWORK_STATE) PackageManager.PERMISSION_DENIED
                else super.checkSelfPermission(permission)
        }
        withContext(Dispatchers.Main) {
            val peer = VoicePeer(denied)
            try {
                val failure = runCatching { peer.offer(emptyList()) }.exceptionOrNull()
                assertEquals(R.string.voice_unavailable, (failure as? ApiFailure)?.resource)
            } finally {
                peer.close()
            }
        }
    }

    @Test fun leavingWhileForegroundServiceStartsDoesNotOpenMicrophone() {
        ActivityScenario.launch(MainActivity::class.java).use { scenario ->
            scenario.onActivity { activity ->
                VoiceCallService.join(activity, Room(1L, "Test", emptyList()))
                VoiceCallService.stop(activity)
                assertNotNull(VoiceCallService.call.value)
            }
            runBlocking { withTimeout(10_000) { VoiceCallService.call.first { it == null } } }
            assertNull(VoiceCallService.error.value)
        }
    }

    @Test fun rejoinWaitsForLatePeerDeletionWithAudioReleased() = runBlocking {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val store = SessionStore(context)
        val audio = context.getSystemService(AudioManager::class.java)
        val originalMode = audio.mode
        val room = Room(42, "Test", emptyList())
        val joins = AtomicInteger()
        val joinStarted = CountDownLatch(1)
        val allowJoin = CountDownLatch(1)
        val deleteStarted = CountDownLatch(1)
        val allowDelete = CountDownLatch(1)
        val rejoining = CountDownLatch(1)
        val secondJoin = CountDownLatch(1)
        val allowSecondJoin = CountDownLatch(1)
        val secondDelete = CountDownLatch(1)
        store.clear()
        MockWebServer().use { server ->
            server.dispatcher = object : Dispatcher() {
                override fun dispatch(request: RecordedRequest): MockResponse {
                    return when (request.method to request.path) {
                        "GET" to "/rooms/42/voice" -> {
                            if (joins.get() > 0) rejoining.countDown()
                            MockResponse().setBody("""
                                {"available":true,"enabled":true,"can_manage":false,"participants":[],"ice_servers":[]}
                            """.trimIndent())
                        }
                        "POST" to "/rooms/42/voice/join" -> {
                            val id = joins.incrementAndGet()
                            if (id == 1) {
                                joinStarted.countDown()
                                allowJoin.await(8, TimeUnit.SECONDS)
                            } else {
                                secondJoin.countDown()
                                allowSecondJoin.await(8, TimeUnit.SECONDS)
                            }
                            MockResponse().setBody("""{"id":"peer$id","sdp":"unused","slot":0}""")
                        }
                        "DELETE" to "/rooms/42/voice/peers/peer1" -> {
                            deleteStarted.countDown()
                            allowDelete.await(8, TimeUnit.SECONDS)
                            MockResponse().setResponseCode(204)
                        }
                        "DELETE" to "/rooms/42/voice/peers/peer2" -> {
                            secondDelete.countDown()
                            MockResponse().setResponseCode(204)
                        }
                        else -> MockResponse().setResponseCode(404)
                    }
                }
            }
            val base = server.url("/")
            ActivityScenario.launch(MainActivity::class.java).use { scenario ->
                try {
                    store.save(base.toString().removeSuffix("/"), listOf(
                        Cookie.Builder().name("session").value("voice").hostOnlyDomain(base.host).build()
                    ))
                    scenario.onActivity { VoiceCallService.join(it, room) }
                    assertTrue(joinStarted.await(15, TimeUnit.SECONDS))
                    scenario.onActivity { VoiceCallService.stop(it) }
                    withTimeout(2_000) {
                        VoiceCallService.call.first { it == null }
                        while (audio.mode != originalMode) delay(50)
                    }
                    scenario.onActivity { VoiceCallService.join(it, room) }
                    val next = checkNotNull(VoiceCallService.call.value).generation
                    assertTrue(rejoining.await(3, TimeUnit.SECONDS))
                    allowJoin.countDown()
                    assertTrue(deleteStarted.await(3, TimeUnit.SECONDS))
                    assertEquals(1, joins.get())
                    assertEquals(originalMode, audio.mode)
                    allowDelete.countDown()
                    assertTrue(secondJoin.await(15, TimeUnit.SECONDS))
                    assertEquals(next, VoiceCallService.call.value?.generation)
                    scenario.onActivity { VoiceCallService.stop(it) }
                    withTimeout(2_000) { VoiceCallService.call.first { it == null } }
                    allowSecondJoin.countDown()
                    assertTrue(secondDelete.await(3, TimeUnit.SECONDS))
                    assertNull(VoiceCallService.error.value)
                } finally {
                    scenario.onActivity {
                        VoiceCallService.stop(it)
                        VoiceCallService.dismissError()
                    }
                    allowJoin.countDown()
                    allowDelete.countDown()
                    allowSecondJoin.countDown()
                    store.clear()
                }
            }
        }
    }

    @Test fun closingDuringOfferCancelsItAndRestoresAudioMode() = runBlocking {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        withContext(Dispatchers.Main) {
            val audio = context.getSystemService(AudioManager::class.java)
            val previousMode = audio.mode
            val peer = VoicePeer(context)
            val offer = async(start = CoroutineStart.UNDISPATCHED) {
                peer.offer(emptyList())
            }
            peer.close()
            withTimeout(2_000) { offer.join() }
            assertTrue(offer.isCancelled)
            assertEquals(VoicePeerState.Closed, peer.state.value)
            assertEquals(previousMode, audio.mode)
            try {
                peer.answer("", 0)
                throw AssertionError("Closed voice peer accepted an answer")
            } catch (_: CancellationException) {
                // reject the answer before touching the disposed connection
            }
        }
    }

    @Test fun nativeVoicePeerCreatesAudioOnlyOfferAndCloses() = runBlocking {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        withContext(Dispatchers.Main) {
            val peer = VoicePeer(context)
            try {
                // gather host candidates without a configured STUN or TURN server
                val offer = withTimeout(35_000) { peer.offer(emptyList()) }
                val media = offer.split(Regex("(?m)(?=^m=)")).drop(1)
                assertEquals(5, media.size)
                assertTrue(media.all { it.startsWith("m=audio ") })
                assertEquals(
                    listOf("a=sendonly", "a=recvonly", "a=recvonly", "a=recvonly", "a=recvonly"),
                    media.map { section ->
                        section.lineSequence().single { it in setOf("a=sendonly", "a=recvonly", "a=sendrecv", "a=inactive") }
                    },
                )
                assertTrue(offer.lineSequence().any { it.startsWith("a=candidate:") && " typ host" in it })
                assertEquals(VoicePeerState.Connecting, peer.state.value)

                peer.mute(true)
                peer.mute(false)
            } finally {
                peer.close()
            }
            assertEquals(VoicePeerState.Closed, peer.state.value)
            peer.close()
        }
    }
}
