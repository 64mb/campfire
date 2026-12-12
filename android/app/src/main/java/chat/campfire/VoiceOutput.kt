package chat.campfire

import android.media.AudioDeviceInfo
import android.media.AudioManager

internal enum class VoiceOutputKind { Speaker, Earpiece, Bluetooth, Wired }

internal data class VoiceOutput(val id: Int, val kind: VoiceOutputKind, val name: String = "")

internal data class VoiceOutputState(val devices: List<VoiceOutput>, val selectedId: Int?, val activeId: Int? = null)

internal interface VoiceOutputDevices {
    fun available(): List<VoiceOutput>
    fun active(): Int?
    fun select(id: Int): Boolean
    fun clear()
}

internal class VoiceOutputController(
    private val devices: VoiceOutputDevices,
    private val publish: (VoiceOutputState) -> Unit,
) {
    private var selectedId: Int? = null
    private var closed = false

    fun refresh() {
        if (!closed) reconcile(devices.available())
    }

    fun select(id: Int?): Boolean {
        if (closed) return false
        val available = devices.available()
        val accepted = when {
            id == null -> {
                reset()
                true
            }
            available.none { it.id == id } -> false
            id == selectedId && id == devices.active() -> true
            devices.select(id) -> {
                selectedId = id
                true
            }
            else -> false
        }
        refresh()
        return accepted
    }

    fun expire(id: Int): Boolean {
        if (closed || selectedId != id || devices.active() == id) return false
        reset()
        refresh()
        return true
    }

    fun close() {
        if (closed) return
        closed = true
        reset()
    }

    private fun reconcile(available: List<VoiceOutput>) {
        if (selectedId != null && available.none { it.id == selectedId }) reset()
        publish(VoiceOutputState(available, selectedId, devices.active()))
    }

    private fun reset() {
        if (selectedId == null) return
        selectedId = null
        devices.clear()
    }
}

internal fun voiceOutputKind(type: Int): VoiceOutputKind? = when (type) {
    AudioDeviceInfo.TYPE_BUILTIN_SPEAKER, AudioDeviceInfo.TYPE_BUILTIN_SPEAKER_SAFE -> VoiceOutputKind.Speaker
    AudioDeviceInfo.TYPE_BUILTIN_EARPIECE -> VoiceOutputKind.Earpiece
    // [TYPE_BLUETOOTH_A2DP] is a media profile, not a communication route
    AudioDeviceInfo.TYPE_BLUETOOTH_SCO, AudioDeviceInfo.TYPE_BLE_HEADSET, AudioDeviceInfo.TYPE_BLE_SPEAKER,
    AudioDeviceInfo.TYPE_HEARING_AID -> VoiceOutputKind.Bluetooth
    AudioDeviceInfo.TYPE_WIRED_HEADSET, AudioDeviceInfo.TYPE_WIRED_HEADPHONES, AudioDeviceInfo.TYPE_USB_HEADSET,
    AudioDeviceInfo.TYPE_USB_DEVICE, AudioDeviceInfo.TYPE_USB_ACCESSORY, AudioDeviceInfo.TYPE_LINE_ANALOG,
    AudioDeviceInfo.TYPE_LINE_DIGITAL -> VoiceOutputKind.Wired
    else -> null
}

internal class AndroidVoiceOutputDevices(private val audio: AudioManager) : VoiceOutputDevices {
    override fun available(): List<VoiceOutput> = audio.availableCommunicationDevices.mapNotNull { device ->
        val kind = voiceOutputKind(device.type) ?: return@mapNotNull null
        val name = if (kind == VoiceOutputKind.Bluetooth || kind == VoiceOutputKind.Wired) device.productName.toString() else ""
        VoiceOutput(device.id, kind, name)
    }.sortedBy { it.kind }

    override fun active() = audio.communicationDevice?.id

    override fun select(id: Int): Boolean {
        val device = audio.availableCommunicationDevices.firstOrNull { it.id == id && voiceOutputKind(it.type) != null }
            ?: return false
        return try {
            audio.setCommunicationDevice(device)
        } catch (_: IllegalArgumentException) {
            // the device can disappear between enumeration and selection
            false
        }
    }

    override fun clear() = audio.clearCommunicationDevice()
}
