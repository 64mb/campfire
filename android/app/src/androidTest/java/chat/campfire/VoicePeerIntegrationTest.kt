package chat.campfire

import android.Manifest
import android.media.AudioManager
import androidx.test.core.app.ActivityScenario
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.rule.GrantPermissionRule
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test

class VoicePeerIntegrationTest {
    @get:Rule
    val microphonePermission: GrantPermissionRule = GrantPermissionRule.grant(Manifest.permission.RECORD_AUDIO)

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
