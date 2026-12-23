package chat.campfire

import android.Manifest
import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.media.AudioManager
import android.view.WindowManager
import android.view.accessibility.AccessibilityNodeInfo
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

                    val cycles = arguments.getString("voiceCycles")?.toInt() ?: 2
                    require(cycles in 2..20)
                    val audio = context.getSystemService(AudioManager::class.java)
                    val manager = context.getSystemService(NotificationManager::class.java)
                    val originalMode = audio.mode
                    var previousLeave: PendingIntent? = null
                    repeat(cycles) { attempt ->
                        scenario.onActivity { VoiceCallService.join(it, room) }
                        val joined = withTimeout(60_000) {
                            combine(VoiceCallService.call, VoiceCallService.error) { call, error ->
                                if (error != null) fail(context.getString(error))
                                call
                            }.first { it?.connected == true }
                        }
                        assertEquals(room.id, joined?.room?.id)
                        assertFalse(checkNotNull(joined).muted)
                        previousLeave?.send()
                        instrumentation.waitForIdleSync()
                        assertEquals(joined.generation, VoiceCallService.call.value?.generation)
                        awaitParticipant(api, room, userId, present = true)
                        if (attempt == 0) checkBackgroundStopDuringCall(scenario, manager)
                        val outputs = checkNotNull(joined.output).devices
                        val speaker = outputs.firstOrNull { it.kind == VoiceOutputKind.Speaker }
                        val earpiece = outputs.firstOrNull { it.kind == VoiceOutputKind.Earpiece }
                        if (speaker != null && earpiece != null) {
                            for (device in listOf(speaker, earpiece)) {
                                scenario.onActivity { assertTrue(VoiceCallService.selectOutput(device.id)) }
                                withTimeout(5_000) {
                                    VoiceCallService.call.first { it?.output?.activeId == device.id }
                                }
                            }
                            scenario.onActivity { assertTrue(VoiceCallService.selectOutput(null)) }
                            assertNull(checkNotNull(VoiceCallService.call.value?.output).selectedId)
                        }

                        scenario.onActivity { VoiceCallService.mute() }
                        assertTrue(checkNotNull(VoiceCallService.call.value).muted)
                        scenario.moveToState(Lifecycle.State.CREATED)
                        // allow a voice status poll while the activity is stopped
                        delay(if (attempt < 2) 5_500 else 250)
                        assertTrue(checkNotNull(VoiceCallService.call.value).connected)
                        assertTrue(checkNotNull(VoiceCallService.call.value).muted)
                        awaitParticipant(api, room, userId, present = true)

                        scenario.moveToState(Lifecycle.State.RESUMED)
                        scenario.onActivity {
                            VoiceCallService.mute()
                            assertFalse(checkNotNull(VoiceCallService.call.value).muted)
                        }
                        val notification = manager.activeNotifications.single { it.notification.category == Notification.CATEGORY_CALL }
                        val leaveAction = notification.notification.actions.single()
                        previousLeave = leaveAction.actionIntent
                        if (attempt % 2 == 0) {
                            withTimeout(10_000) {
                                while (!clickLabel(instrumentation.uiAutomation.rootInActiveWindow, leaveAction.title.toString())) delay(100)
                            }
                        } else {
                            leaveAction.actionIntent.send()
                        }
                        awaitCallStopped()
                        withTimeout(5_000) { while (audio.mode != originalMode) delay(50) }
                        assertEquals(Lifecycle.State.RESUMED, scenario.state)
                        scenario.onActivity { assertFalse(it.isFinishing || it.isDestroyed) }
                        assertNull(VoiceCallService.error.value)
                        awaitParticipant(api, room, userId, present = false)
                    }
                    for (waitMs in listOf(10L, 50L, 150L, 350L)) {
                        scenario.onActivity { VoiceCallService.join(it, room) }
                        delay(waitMs)
                        scenario.onActivity {
                            VoiceCallService.stop(it)
                            VoiceCallService.stop(it)
                        }
                        awaitCallStopped()
                        awaitParticipant(api, room, userId, present = false)
                        assertNull(VoiceCallService.error.value)
                        assertEquals(Lifecycle.State.RESUMED, scenario.state)
                    }
                } finally {
                    instrumentation.runOnMainSync {
                        BackgroundMode.disable(context)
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

    private suspend fun checkBackgroundStopDuringCall(scenario: ActivityScenario<MainActivity>, manager: NotificationManager) {
        fun backgroundNotification() = manager.activeNotifications.firstOrNull {
            it.notification.category == Notification.CATEGORY_SERVICE
        }?.notification
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val connected = context.getString(R.string.background_connected)
        scenario.onActivity { BackgroundMode.enable(it) }
        withTimeout(15_000) {
            while (backgroundNotification()?.extras?.getCharSequence(Notification.EXTRA_TEXT)?.toString() != connected) delay(100)
        }
        scenario.onActivity { BackgroundMode.disable(it) }
        withTimeout(5_000) { while (backgroundNotification() != null) delay(50) }
        assertTrue(checkNotNull(VoiceCallService.call.value).connected)
        assertTrue(manager.activeNotifications.any { it.notification.category == Notification.CATEGORY_CALL })
    }

    private fun clickLabel(node: AccessibilityNodeInfo?, label: String): Boolean {
        if (node == null) return false
        if (node.text?.toString() == label || node.contentDescription?.toString() == label) {
            var target: AccessibilityNodeInfo? = node
            while (target != null && !target.isClickable) target = target.parent
            return target?.performAction(AccessibilityNodeInfo.ACTION_CLICK) == true
        }
        return (0 until node.childCount).any { clickLabel(node.getChild(it), label) }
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
