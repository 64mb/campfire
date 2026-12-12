package chat.campfire

import android.media.AudioDeviceInfo
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class VoiceOutputTest {
    private val speaker = VoiceOutput(1, VoiceOutputKind.Speaker)
    private val earpiece = VoiceOutput(2, VoiceOutputKind.Earpiece)
    private val headset = VoiceOutput(3, VoiceOutputKind.Bluetooth, "Headset")
    private val wired = VoiceOutput(4, VoiceOutputKind.Wired, "USB headset")
    private val devices = FakeDevices(listOf(speaker, earpiece, headset, wired))
    private lateinit var state: VoiceOutputState
    private val controller = VoiceOutputController(devices) { state = it }

    @Test
    fun defaultsToSystemAndCanReturnToItAfterSwitching() {
        controller.refresh()
        assertEquals(VoiceOutputState(devices.outputs, null), state)
        assertTrue(devices.selections.isEmpty())
        assertEquals(0, devices.clears)
        for (device in devices.outputs) {
            assertTrue(controller.select(device.id))
            assertEquals(device.id, state.selectedId)
            assertEquals(device.id, state.activeId)
        }
        assertEquals(listOf(1, 2, 3, 4), devices.selections)
        assertTrue(controller.select(null))
        assertNull(state.selectedId)
        assertEquals(1, devices.clears)
    }

    @Test
    fun disconnectFallsBackWithoutReapplyingOverrideOnReconnect() {
        assertTrue(controller.select(headset.id))
        devices.outputs = listOf(speaker)
        controller.refresh()
        assertEquals(VoiceOutputState(listOf(speaker), null), state)
        assertEquals(1, devices.clears)
        assertFalse(controller.select(headset.id))
        devices.outputs = listOf(speaker, headset)
        controller.refresh()
        assertEquals(VoiceOutputState(devices.outputs, null), state)
        assertEquals(listOf(headset.id), devices.selections)
    }

    @Test
    fun rejectedSwitchKeepsPreviousSelectionIfStillAvailable() {
        assertTrue(controller.select(speaker.id))
        devices.accept = false
        assertFalse(controller.select(wired.id))
        assertEquals(speaker.id, state.selectedId)
        assertEquals(0, devices.clears)
    }

    @Test
    fun pendingRouteDoesNotReplaceActualRouteAndCanBeRetried() {
        assertTrue(controller.select(speaker.id))
        devices.applyImmediately = false
        assertTrue(controller.select(headset.id))
        assertEquals(headset.id, state.selectedId)
        assertEquals(speaker.id, state.activeId)
        assertTrue(controller.select(headset.id))
        assertEquals(listOf(speaker.id, headset.id, headset.id), devices.selections)
        devices.activeId = headset.id
        controller.refresh()
        assertEquals(headset.id, state.activeId)
    }

    @Test
    fun bluetoothMediaProfileIsNotACallOutput() {
        assertNull(voiceOutputKind(AudioDeviceInfo.TYPE_BLUETOOTH_A2DP))
        assertEquals(VoiceOutputKind.Bluetooth, voiceOutputKind(AudioDeviceInfo.TYPE_BLUETOOTH_SCO))
        assertEquals(VoiceOutputKind.Bluetooth, voiceOutputKind(AudioDeviceInfo.TYPE_BLE_HEADSET))
    }

    @Test
    fun expiredPendingRouteClearsOverrideButAnActiveRouteDoesNot() {
        devices.applyImmediately = false
        assertTrue(controller.select(headset.id))
        assertFalse(controller.expire(speaker.id))
        assertTrue(controller.expire(headset.id))
        assertNull(state.selectedId)
        assertEquals(1, devices.clears)
        devices.applyImmediately = true
        assertTrue(controller.select(headset.id))
        assertFalse(controller.expire(headset.id))
        assertEquals(headset.id, state.activeId)
        assertEquals(1, devices.clears)
    }

    @Test
    fun closingClearsOverrideOnceAndIgnoresLaterEvents() {
        assertTrue(controller.select(earpiece.id))
        controller.close()
        controller.close()
        devices.outputs = emptyList()
        controller.refresh()
        assertFalse(controller.select(speaker.id))
        assertEquals(listOf(earpiece.id), devices.selections)
        assertEquals(1, devices.clears)
    }

    @Test
    fun leavingWithoutAnOverrideDoesNotTouchSystemRouting() {
        devices.outputs = emptyList()
        controller.refresh()
        assertEquals(VoiceOutputState(emptyList(), null), state)
        controller.close()
        assertTrue(devices.selections.isEmpty())
        assertEquals(0, devices.clears)
    }

    private class FakeDevices(var outputs: List<VoiceOutput>) : VoiceOutputDevices {
        val selections = mutableListOf<Int>()
        var clears = 0
        var accept = true
        var applyImmediately = true
        var activeId: Int? = null

        override fun available() = outputs
        override fun active() = activeId

        override fun select(id: Int): Boolean {
            selections += id
            if (accept && applyImmediately) activeId = id
            return accept
        }

        override fun clear() { clears++; activeId = null }
    }
}
