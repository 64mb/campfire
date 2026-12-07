package chat.campfire

import android.Manifest
import android.view.WindowManager
import androidx.lifecycle.Lifecycle
import androidx.test.core.app.ActivityScenario
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.rule.GrantPermissionRule
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Assume.assumeTrue
import org.junit.Rule
import org.junit.Test

class VoiceCallIntegrationTest {
    @get:Rule
    val permissions: GrantPermissionRule = GrantPermissionRule.grant(
        Manifest.permission.RECORD_AUDIO,
        Manifest.permission.POST_NOTIFICATIONS,
    )

    @Test fun cancelPendingCallThenJoinLeaveAndRejoinWhileBackgrounded() = runBlocking {
        val arguments = InstrumentationRegistry.getArguments()
        val server = arguments.getString("voiceServer")
        val email = arguments.getString("voiceEmail")
        val password = arguments.getString("voicePassword")
        assumeTrue(
            "Supply voiceServer, voiceEmail and voicePassword for a dedicated Rust test backend",
            !server.isNullOrBlank() && !email.isNullOrBlank() && !password.isNullOrBlank(),
        )

        val instrumentation = InstrumentationRegistry.getInstrumentation()
        val context = instrumentation.targetContext
        val session = SessionStore(context)
        val api = Api(checkNotNull(server), session)
        try {
            api.json("/api/v1/session", JSONObject().put("email_address", email).put("password", password))
            val userId = JSONObject(api.request("/api/v1/me")).getJSONObject("user").getLong("id")
            val rooms = JSONObject(api.request("/api/v1/rooms")).getJSONArray("rooms")
            val room = (0 until rooms.length()).asSequence().map { index ->
                val json = rooms.getJSONObject(index)
                Room(json.getLong("id"), json.getString("name"), emptyList())
            }.firstOrNull { candidate ->
                try {
                    api.voiceStatus(candidate.id).let { it.enabled && it.available }
                } catch (failure: ApiFailure) {
                    if (failure.status != 404) throw failure
                    false
                }
            } ?: error("Enable voice in a room that the test account can join")

            ActivityScenario.launch(MainActivity::class.java).use { scenario ->
                try {
                    scenario.onActivity { activity ->
                        activity.window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
                        VoiceCallService.join(activity, room)
                        checkNotNull(VoiceCallService.call.value)
                        VoiceCallService.stop(activity)
                    }
                    awaitCallStopped()
                    assertNull(VoiceCallService.error.value)
                    awaitParticipant(api, room, userId, present = false)

                    repeat(2) {
                        scenario.onActivity { VoiceCallService.join(it, room) }
                        val joined = withTimeout(60_000) {
                            combine(VoiceCallService.call, VoiceCallService.error) { call, error ->
                                if (error != null) fail(context.getString(error))
                                call
                            }.first { it?.connected == true }
                        }
                        assertEquals(room.id, joined?.room?.id)
                        assertFalse(checkNotNull(joined).muted)
                        awaitParticipant(api, room, userId, present = true)

                        scenario.onActivity { VoiceCallService.mute() }
                        assertTrue(checkNotNull(VoiceCallService.call.value).muted)
                        scenario.moveToState(Lifecycle.State.CREATED)
                        // allow a voice status poll while the activity is stopped
                        delay(5_500)
                        assertTrue(checkNotNull(VoiceCallService.call.value).connected)
                        assertTrue(checkNotNull(VoiceCallService.call.value).muted)
                        awaitParticipant(api, room, userId, present = true)

                        scenario.moveToState(Lifecycle.State.RESUMED)
                        scenario.onActivity { activity ->
                            VoiceCallService.mute()
                            assertFalse(checkNotNull(VoiceCallService.call.value).muted)
                            VoiceCallService.stop(activity)
                        }
                        awaitCallStopped()
                        assertNull(VoiceCallService.error.value)
                        awaitParticipant(api, room, userId, present = false)
                    }
                } finally {
                    instrumentation.runOnMainSync {
                        VoiceCallService.stop(context)
                        VoiceCallService.dismissError()
                    }
                    awaitCallStopped()
                }
            }
        } finally {
            try {
                runCatching { api.request("/api/v1/session", method = "DELETE", callTimeoutMillis = 3_000) }
            } finally {
                api.clearSession()
            }
        }
    }

    private suspend fun awaitCallStopped() {
        withTimeout(15_000) { VoiceCallService.call.first { it == null } }
    }

    private suspend fun awaitParticipant(api: Api, room: Room, userId: Long, present: Boolean) {
        withTimeout(15_000) {
            while (api.voiceStatus(room.id).participants.any { it.userId == userId } != present) delay(250)
        }
    }
}
