package chat.campfire

import android.app.ActivityManager
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.media.AudioDeviceCallback
import android.media.AudioDeviceInfo
import android.media.AudioManager
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import androidx.core.content.ContextCompat
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.cancel
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.job
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import java.io.IOException

internal data class VoiceCall(
    val room: Room,
    val generation: Int,
    val connected: Boolean = false,
    val muted: Boolean = false,
    val participants: List<VoiceParticipant> = emptyList(),
    val output: VoiceOutputState? = null,
)

internal class VoiceCallService : Service() {
    private val scope = CoroutineScope(Dispatchers.Main)
    private var engine: VoicePeer? = null
    private var foreground = false
    private var serviceGeneration: Int? = null
    private val audio by lazy { getSystemService(AudioManager::class.java) }
    private var output: VoiceOutputController? = null
    private var routeTimeout: Job? = null
    private var observingOutputs = false
    private var observingRoute = false
    private val communicationDeviceListener = AudioManager.OnCommunicationDeviceChangedListener { output?.refresh() }
    private val outputDeviceCallback = object : AudioDeviceCallback() {
        override fun onAudioDevicesAdded(addedDevices: Array<out AudioDeviceInfo>) { output?.refresh() }
        override fun onAudioDevicesRemoved(removedDevices: Array<out AudioDeviceInfo>) { output?.refresh() }
    }

    private fun recordPhase(phase: String?) {
        // Android attaches this non-identifying marker to [ApplicationExitInfo] even on a native abort
        runCatching { getSystemService(ActivityManager::class.java).setProcessStateSummary(phase?.toByteArray()) }
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val call = mutableCall.value
        when {
            call == null -> stopSelf(startId)
            intent?.action == LEAVE && intent.getIntExtra(GENERATION, -1) != call.generation -> Unit
            intent?.action == LEAVE && foreground -> stopSelf()
            engine != null -> Unit
            else -> {
                serviceGeneration = call.generation
                val manager = getSystemService(NotificationManager::class.java)
                manager.createNotificationChannel(
                    NotificationChannel(CHANNEL, getString(R.string.voice_title), NotificationManager.IMPORTANCE_LOW)
                )
                try {
                    startForeground(NOTIFICATION, notification(call), ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE)
                    foreground = true
                    if (stopRequested || intent?.action == LEAVE) {
                        stopSelf()
                    } else {
                        val peer = VoicePeer(this, recordPhase = ::recordPhase)
                        engine = peer
                        scope.launch(start = CoroutineStart.UNDISPATCHED) { runCall(call, peer) }
                    }
                } catch (_: Exception) {
                    mutableError.value = R.string.voice_failed
                    mutableCall.value = null
                    stopSelf()
                }
            }
        }
        return START_NOT_STICKY
    }

    private suspend fun runCall(call: VoiceCall, peer: VoicePeer) {
        val store = SessionStore(this)
        var client: Api? = null
        var peerId: String? = null
        val owner = currentCoroutineContext().job
        var roomKey: Pair<String, Long>? = null
        try {
            val saved = withContext(Dispatchers.IO) { store.load() } ?: throw ApiFailure(R.string.error_session)
            client = Api(saved.first, store, saved.second, persistCookies = false)
            val roomId = call.room.id
            val status = client.voiceStatus(roomId)
            if (!status.available || !status.enabled) throw ApiFailure(R.string.voice_unavailable)
            // the server rejects duplicate users, so wait before opening the microphone again
            val key = client.origin to roomId
            roomOwners[key]?.join()
            currentCoroutineContext().ensureActive()
            roomKey = key
            roomOwners[key] = owner
            recordPhase("voice:offer")
            val offer = peer.offer(status.iceServers)
            startOutputRouting()
            recordPhase("voice:join")
            // keep the returned peer identifier for cleanup if the user leaves during signaling
            val joined = withContext(NonCancellable) {
                client.joinVoice(roomId, offer).also { peerId = it.id }
            }
            currentCoroutineContext().ensureActive()
            recordPhase("voice:answer")
            peer.answer(joined.sdp, joined.slot)
            val state = withTimeoutOrNull(20_000) {
                peer.state.first { it == VoicePeerState.Connected || it == VoicePeerState.Failed || it == VoicePeerState.Closed }
            }
            if (state != VoicePeerState.Connected) throw ApiFailure(R.string.voice_failed)
            recordPhase("voice:connected")
            mutableCall.value = mutableCall.value?.copy(connected = true)
            coroutineScope {
                launch {
                    peer.state.collectLatest { next ->
                        mutableCall.value = mutableCall.value?.copy(connected = next == VoicePeerState.Connected)
                        when (next) {
                            VoicePeerState.Failed, VoicePeerState.Closed -> throw ApiFailure(R.string.voice_failed)
                            VoicePeerState.Disconnected -> {
                                delay(15_000)
                                throw ApiFailure(R.string.voice_failed)
                            }
                            else -> Unit
                        }
                    }
                }
                var failures = 0
                while (true) {
                    val current = try {
                        client.voiceStatus(roomId, joined.id).also { failures = 0 }
                    } catch (failure: Exception) {
                        val retryable = failure is IOException || (failure as? ApiFailure)?.status in 500..599
                        if (!retryable || ++failures >= 3) throw failure
                        null
                    }
                    if (current != null && current.peerActive != true) throw ApiFailure(R.string.voice_unavailable)
                    mutableCall.value = mutableCall.value?.let {
                        it.copy(
                            participants = current?.participants ?: it.participants,
                        )
                    }
                    delay(5_000)
                }
            }
        } catch (failure: Exception) {
            currentCoroutineContext().ensureActive()
            mutableError.value = if (failure is ApiFailure && failure.resource == R.string.voice_unavailable) {
                R.string.voice_unavailable
            } else {
                R.string.voice_failed
            }
        } finally {
            try {
                closeMedia()
                if (mutableCall.value?.generation == call.generation) {
                    stopSelf()
                    mutableCall.value = null
                }
                withContext(NonCancellable) {
                    val id = peerId
                    if (client != null && id != null) runCatching { client.leaveVoice(call.room.id, id) }
                }
            } finally {
                roomKey?.let { roomOwners.remove(it, owner) }
                client?.deactivate()
            }
        }
    }

    private fun startOutputRouting() {
        val controller = VoiceOutputController(AndroidVoiceOutputDevices(audio)) { state ->
            mutableCall.value = mutableCall.value?.copy(output = state)
        }
        output = controller
        if (runCatching { audio.registerAudioDeviceCallback(outputDeviceCallback, Handler(Looper.getMainLooper())) }.isSuccess) {
            observingOutputs = true
        }
        if (runCatching { audio.addOnCommunicationDeviceChangedListener(mainExecutor, communicationDeviceListener) }.isSuccess) {
            observingRoute = true
        }
        controller.refresh()
    }

    private fun stopOutputRouting() {
        val controller = output ?: return
        output = null
        routeTimeout?.cancel()
        routeTimeout = null
        if (observingOutputs) runCatching { audio.unregisterAudioDeviceCallback(outputDeviceCallback) }
        if (observingRoute) runCatching { audio.removeOnCommunicationDeviceChangedListener(communicationDeviceListener) }
        observingOutputs = false
        observingRoute = false
        runCatching { controller.close() }
        mutableCall.value = mutableCall.value?.copy(output = null)
    }

    private fun setOutput(id: Int?): Boolean {
        val controller = output ?: return false
        if (!controller.select(id)) return false
        routeTimeout?.cancel()
        routeTimeout = id?.let { requested ->
            scope.launch {
                delay(8_000)
                if (controller.expire(requested)) mutableError.value = R.string.voice_output_failed
            }
        }
        return true
    }

    private fun notification(call: VoiceCall): Notification {
        val show = Intent(this, MainActivity::class.java)
            .putExtra(BackgroundMessagingService.ROOM_ID, call.room.id)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP)
        val leave = Intent(this, VoiceCallService::class.java).setAction(LEAVE).putExtra(GENERATION, call.generation)
        val flags = PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
        return Notification.Builder(this, CHANNEL)
            .setSmallIcon(R.drawable.ic_notification)
            .setContentTitle(getString(R.string.voice_title))
            .setContentText(call.room.name)
            .setContentIntent(PendingIntent.getActivity(this, NOTIFICATION, show, flags))
            .addAction(Notification.Action.Builder(null, getString(R.string.voice_leave), PendingIntent.getService(this, call.generation, leave, flags)).build())
            .setCategory(Notification.CATEGORY_CALL)
            .setOngoing(true)
            .build()
    }

    private fun closeMedia() {
        val peer = engine ?: return
        engine = null
        recordPhase("voice:dispose")
        stopOutputRouting()
        runCatching { peer.close() }
        recordPhase(null)
    }

    override fun onDestroy() {
        activeService = null
        scope.cancel()
        closeMedia()
        if (serviceGeneration != null && serviceGeneration == mutableCall.value?.generation) mutableCall.value = null
        stopForeground(STOP_FOREGROUND_REMOVE)
        super.onDestroy()
    }

    override fun onCreate() {
        super.onCreate()
        activeService = this
    }

    companion object {
        private const val CHANNEL = "voice_calls"
        private const val NOTIFICATION = 4100
        private const val LEAVE = "chat.campfire.voice.LEAVE"
        private const val GENERATION = "chat.campfire.voice.GENERATION"
        private var generation = android.os.SystemClock.elapsedRealtime().toInt()
        // main thread only, a stopped service can still be cleaning up a late join
        private val roomOwners = mutableMapOf<Pair<String, Long>, Job>()
        private var activeService: VoiceCallService? = null
        private var stopRequested = false
        private val mutableCall = MutableStateFlow<VoiceCall?>(null)
        val call = mutableCall.asStateFlow()
        private val mutableError = MutableStateFlow<Int?>(null)
        val error = mutableError.asStateFlow()

        fun join(context: Context, room: Room) {
            if (mutableCall.value != null) return
            stopRequested = false
            mutableCall.value = VoiceCall(room, ++generation)
            mutableError.value = null
            try {
                ContextCompat.startForegroundService(context, Intent(context, VoiceCallService::class.java))
            } catch (_: Exception) {
                mutableCall.value = null
                mutableError.value = R.string.voice_failed
            }
        }

        fun mute() {
            val call = mutableCall.value ?: return
            val peer = activeService?.engine ?: return
            peer.mute(!call.muted)
            mutableCall.value = call.copy(muted = !call.muted)
        }

        fun selectOutput(id: Int?): Boolean = activeService?.setOutput(id) == true

        fun stop(context: Context) {
            if (mutableCall.value == null) return
            // a pending start must reach [startForeground] before Android allows stopping it
            stopRequested = true
            if (activeService?.foreground == true) {
                context.stopService(Intent(context, VoiceCallService::class.java))
            }
        }

        fun dismissError() { mutableError.value = null }
    }
}
