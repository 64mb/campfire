package chat.campfire

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.media.AudioManager
import android.os.Looper
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.withTimeout
import kotlinx.coroutines.withTimeoutOrNull
import livekit.org.webrtc.AudioSource
import livekit.org.webrtc.AudioTrack
import livekit.org.webrtc.DataChannel
import livekit.org.webrtc.IceCandidate
import livekit.org.webrtc.MediaConstraints
import livekit.org.webrtc.MediaStream
import livekit.org.webrtc.MediaStreamTrack
import livekit.org.webrtc.PeerConnection
import livekit.org.webrtc.PeerConnectionFactory
import livekit.org.webrtc.RTCStatsReport
import livekit.org.webrtc.RtpTransceiver.RtpTransceiverDirection
import livekit.org.webrtc.RtpTransceiver.RtpTransceiverInit
import livekit.org.webrtc.SdpObserver
import livekit.org.webrtc.SessionDescription
import livekit.org.webrtc.audio.JavaAudioDeviceModule

internal enum class VoicePeerState { Connecting, Connected, Disconnected, Failed, Closed }

internal class VoicePeer(
    context: Context,
    private val fastJitterCatchup: Boolean = false,
    private val netEqResampleIntervalMs: Int? = null,
    private val recordPhase: (String) -> Unit = {},
    private val configureAudioDevice: (JavaAudioDeviceModule.Builder.() -> Unit)? = null,
) {
    private val appContext = context.applicationContext
    private val audioManager = appContext.getSystemService(AudioManager::class.java)
    private var previousAudioMode: Int? = null
    private var factory: PeerConnectionFactory? = null
    private var peer: PeerConnection? = null
    private var source: AudioSource? = null
    private var microphone: AudioTrack? = null
    @Volatile private var closed = false
    private var pendingSdp: CompletableDeferred<*>? = null
    private val firstCandidate = CompletableDeferred<Unit>()
    private val reflexiveCandidate = CompletableDeferred<Unit>()
    private val relayCandidate = CompletableDeferred<Unit>()
    private val connectionState = MutableStateFlow(VoicePeerState.Connecting)
    val state: StateFlow<VoicePeerState> = connectionState.asStateFlow()

    suspend fun offer(iceServers: List<VoiceIceServer>): String {
        checkMainThread()
        check(factory == null && state.value == VoicePeerState.Connecting)
        // [NetworkMonitor.startMonitoring] aborts the native WebRTC thread on a permission error
        if (appContext.checkSelfPermission(Manifest.permission.ACCESS_NETWORK_STATE) != PackageManager.PERMISSION_GRANTED) {
            throw ApiFailure(R.string.voice_unavailable)
        }
        if (!initialized) {
            PeerConnectionFactory.initialize(
                PeerConnectionFactory.InitializationOptions.builder(appContext).createInitializationOptions()
            )
            initialized = true
        }
        try {
            previousAudioMode = audioManager.mode
            audioManager.mode = AudioManager.MODE_IN_COMMUNICATION
            val factoryBuilder = PeerConnectionFactory.builder()
            netEqResampleIntervalMs?.let {
                factoryBuilder.setFieldTrials("WebRTC-Audio-NetEqDelayManagerConfig/resample_interval_ms:$it/")
            }
            val audioDevice = JavaAudioDeviceModule.builder(appContext)
                .apply { configureAudioDevice?.invoke(this) }
                .createAudioDeviceModule()
            val rtcFactory = try {
                factoryBuilder.setAudioDeviceModule(audioDevice).createPeerConnectionFactory().also { factory = it }
            } finally {
                // release the Java-owned native reference, including on the default audio path
                audioDevice.release()
            }
            val configuration = PeerConnection.RTCConfiguration(iceServers.map { server ->
                PeerConnection.IceServer.builder(server.urls)
                    .setUsername(server.username.orEmpty())
                    .setPassword(server.credential.orEmpty())
                    .createIceServer()
            }).apply {
                sdpSemantics = PeerConnection.SdpSemantics.UNIFIED_PLAN
                bundlePolicy = PeerConnection.BundlePolicy.MAXBUNDLE
                audioJitterBufferFastAccelerate = fastJitterCatchup
                // android can report initial gathering complete before its wifi adapter appears
                continualGatheringPolicy = PeerConnection.ContinualGatheringPolicy.GATHER_CONTINUALLY
            }
            val connection = checkNotNull(rtcFactory.createPeerConnection(configuration, observer)).also { peer = it }
            connection.setAudioPlayout(false)
            val audioSource = rtcFactory.createAudioSource(MediaConstraints()).also { source = it }
            val track = rtcFactory.createAudioTrack("microphone", audioSource).also { microphone = it }

            // campfire expects one outgoing audio section followed by one receive section per slot
            checkNotNull(connection.addTransceiver(
                track,
                RtpTransceiverInit(RtpTransceiverDirection.SEND_ONLY, listOf("campfire"))
            ))
            repeat(VOICE_SLOT_COUNT) {
                checkNotNull(connection.addTransceiver(
                    MediaStreamTrack.MediaType.MEDIA_TYPE_AUDIO,
                    RtpTransceiverInit(RtpTransceiverDirection.RECV_ONLY)
                ))
            }
            recordPhase("voice:local-sdp")
            val offer = createOffer(connection)
            setDescription { connection.setLocalDescription(it, offer) }
            recordPhase("voice:ice")
            withTimeoutOrNull(ICE_TIMEOUT_MS) {
                firstCandidate.await()
                val usesTurn = iceServers.any { server ->
                    server.urls.any { url -> url.substringBefore(':').lowercase() in setOf("turn", "turns") }
                }
                if (usesTurn) relayCandidate.await()
                else if (iceServers.isNotEmpty()) reflexiveCandidate.await()
            }
            checkOpen()
            val sdp = checkNotNull(connection.localDescription).description
            check(sdp.lineSequence().any { it.startsWith("a=candidate:") }) { "No voice ICE candidates" }
            return sdp
        } catch (error: Throwable) {
            close()
            throw error
        }
    }

    suspend fun answer(sdp: String, ownSlot: Int) {
        checkMainThread()
        require(ownSlot in 0 until VOICE_SLOT_COUNT)
        checkOpen()
        val connection = checkNotNull(peer)
        setDescription { connection.setRemoteDescription(it, SessionDescription(SessionDescription.Type.ANSWER, sdp)) }
        // the offer has one microphone section followed by the four downlinks
        val ownTrack = connection.transceivers[ownSlot + 1].receiver.track() as AudioTrack
        // set the receiver gain before playout instead of posting a track-enabled change
        ownTrack.setVolume(0.0)
        connection.setAudioPlayout(true)
    }

    fun getStats(callback: (RTCStatsReport) -> Unit) {
        checkMainThread()
        checkNotNull(peer).getStats { callback(it) }
    }

    fun mute(muted: Boolean) {
        checkMainThread()
        microphone?.setEnabled(!muted)
    }

    fun close() {
        checkMainThread()
        if (closed) return
        closed = true
        // [dispose] can synchronously report a failed offer to the observer
        pendingSdp?.cancel()
        try {
            recordPhase("voice:dispose-peer")
            peer?.dispose()
            peer = null
            recordPhase("voice:dispose-audio")
            microphone?.dispose()
            microphone = null
            source?.dispose()
            source = null
            recordPhase("voice:dispose-factory")
            factory?.dispose()
            factory = null
        } finally {
            connectionState.value = VoicePeerState.Closed
            firstCandidate.cancel()
            reflexiveCandidate.cancel()
            relayCandidate.cancel()
            previousAudioMode?.let { mode ->
                if (audioManager.mode == AudioManager.MODE_IN_COMMUNICATION) audioManager.mode = mode
            }
            previousAudioMode = null
        }
    }

    private val observer = object : PeerConnection.Observer {
        override fun onConnectionChange(newState: PeerConnection.PeerConnectionState) {
            val mapped = when (newState) {
                PeerConnection.PeerConnectionState.NEW, PeerConnection.PeerConnectionState.CONNECTING ->
                    VoicePeerState.Connecting
                PeerConnection.PeerConnectionState.CONNECTED -> VoicePeerState.Connected
                PeerConnection.PeerConnectionState.DISCONNECTED -> VoicePeerState.Disconnected
                PeerConnection.PeerConnectionState.FAILED -> VoicePeerState.Failed
                PeerConnection.PeerConnectionState.CLOSED -> VoicePeerState.Closed
            }
            connectionState.update { if (closed || it == VoicePeerState.Closed) it else mapped }
        }

        override fun onIceGatheringChange(newState: PeerConnection.IceGatheringState) = Unit

        override fun onSignalingChange(newState: PeerConnection.SignalingState) = Unit
        override fun onIceConnectionChange(newState: PeerConnection.IceConnectionState) = Unit
        override fun onIceConnectionReceivingChange(receiving: Boolean) = Unit
        override fun onIceCandidate(candidate: IceCandidate) {
            firstCandidate.complete(Unit)
            if (" typ srflx" in candidate.sdp) reflexiveCandidate.complete(Unit)
            if (" typ relay" in candidate.sdp) relayCandidate.complete(Unit)
        }
        override fun onIceCandidatesRemoved(candidates: Array<out IceCandidate>) = Unit
        override fun onAddStream(stream: MediaStream) = Unit
        override fun onRemoveStream(stream: MediaStream) = Unit
        override fun onDataChannel(channel: DataChannel) = Unit
        override fun onRenegotiationNeeded() = Unit
    }

    private suspend fun createOffer(connection: PeerConnection): SessionDescription = awaitSdp { result ->
        connection.createOffer(object : DescriptionObserver() {
            override fun onCreateSuccess(sdp: SessionDescription) {
                result.complete(sdp)
            }

            override fun onCreateFailure(reason: String) {
                result.completeExceptionally(IllegalStateException(reason))
            }
        }, MediaConstraints())
    }

    private suspend fun setDescription(set: (SdpObserver) -> Unit): Unit = awaitSdp { result ->
        set(object : DescriptionObserver() {
            override fun onSetSuccess() {
                result.complete(Unit)
            }

            override fun onSetFailure(reason: String) {
                result.completeExceptionally(IllegalStateException(reason))
            }
        })
    }

    private suspend fun <T> awaitSdp(start: (CompletableDeferred<T>) -> Unit): T {
        checkOpen()
        check(pendingSdp == null)
        val result = CompletableDeferred<T>()
        pendingSdp = result
        try {
            start(result)
            return withTimeout(SDP_TIMEOUT_MS) { result.await() }.also { checkOpen() }
        } catch (failure: Exception) {
            // a failure may already be queued on the main thread when the user leaves
            checkOpen()
            throw failure
        } finally {
            pendingSdp = null
        }
    }

    private fun checkOpen() {
        if (closed) throw CancellationException("Voice peer closed")
    }

    private open class DescriptionObserver : SdpObserver {
        override fun onCreateSuccess(sdp: SessionDescription) = Unit
        override fun onSetSuccess() = Unit
        override fun onCreateFailure(reason: String) = Unit
        override fun onSetFailure(reason: String) = Unit
    }

    private fun checkMainThread() {
        check(Looper.myLooper() == Looper.getMainLooper())
    }

    private companion object {
        const val VOICE_SLOT_COUNT = 4
        const val ICE_TIMEOUT_MS = 10_000L
        const val SDP_TIMEOUT_MS = 10_000L
        var initialized = false
    }
}
