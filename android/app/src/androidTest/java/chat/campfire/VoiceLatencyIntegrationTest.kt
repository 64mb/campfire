package chat.campfire

import android.Manifest
import android.util.Log
import android.view.WindowManager
import androidx.test.core.app.ActivityScenario
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.rule.GrantPermissionRule
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout
import livekit.org.webrtc.RTCStatsReport
import org.json.JSONObject
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Rule
import org.junit.Test

class VoiceLatencyIntegrationTest {
    @get:Rule
    val microphonePermission: GrantPermissionRule = GrantPermissionRule.grant(Manifest.permission.RECORD_AUDIO)

    @Test fun sampleAndroidReceiverAndTransportDuringBrowserCall() = runBlocking<Unit> {
        val arguments = InstrumentationRegistry.getArguments()
        val measurementSeconds = arguments.getString("voiceMeasureSeconds")?.toIntOrNull()
        assumeTrue("Set voiceMeasureSeconds for an isolated, two-participant measurement", measurementSeconds != null)
        val seconds = checkNotNull(measurementSeconds)
        require(seconds in 5..120)

        val server = requireNotNull(arguments.getString("voiceServer"))
        val email = requireNotNull(arguments.getString("voiceEmail"))
        val password = requireNotNull(arguments.getString("voicePassword"))
        val useLowLatencyPlayout = arguments.getString("voiceLowLatencyPlayout") == "true"
        val fastJitterCatchup = arguments.getString("voiceFastJitterCatchup") == "true"
        val netEqResampleIntervalMs = arguments.getString("voiceNetEqResampleIntervalMs")?.toIntOrNull()
        val runLabel = when {
            useLowLatencyPlayout && fastJitterCatchup -> "low-latency-fast-jitter"
            useLowLatencyPlayout -> "low-latency"
            fastJitterCatchup -> "fast-jitter"
            netEqResampleIntervalMs != null -> "neteq-${netEqResampleIntervalMs}ms"
            else -> "baseline"
        }
        val tone = if (arguments.getString("voiceMeasureTones") == "true") VoiceToneProbe(runLabel) else null
        val roomId = requireNotNull(arguments.getString("voiceMeasureRoomId")?.toLongOrNull())
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val api = Api(server, SessionStore(context))
        try {
            api.json("/api/v1/session", JSONObject().put("email_address", email).put("password", password))
            val userId = JSONObject(api.request("/api/v1/me")).getJSONObject("user").getLong("id")
            val room = api.voiceStatus(roomId)
            check(room.available && room.enabled) { "Voice must be enabled in the measurement room" }

            ActivityScenario.launch(MainActivity::class.java).use { scenario ->
                scenario.onActivity { it.window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON) }
                withContext(Dispatchers.Main) {
                    val peer = VoicePeer(context, fastJitterCatchup, netEqResampleIntervalMs) {
                        setUseLowLatency(useLowLatencyPlayout)
                        tone?.configure(this)
                    }
                    var peerId: String? = null
                    try {
                        val joined = api.joinVoice(roomId, peer.offer(room.iceServers))
                        peerId = joined.id
                        peer.answer(joined.sdp, joined.slot)
                        withTimeout(30_000) { peer.state.first { it == VoicePeerState.Connected } }
                        Log.i(TAG, "waiting-for-browser")
                        withTimeout(90_000) {
                            while (api.voiceStatus(roomId).participants.none { it.userId != userId }) delay(250)
                        }

                        Log.i(TAG, "sampling-start mode=$runLabel")
                        var firstPackets: Pair<Long, Long>? = null
                        var lastPackets: Pair<Long, Long>? = null
                        repeat(seconds + 1) { sequence ->
                            if (sequence > 0) delay(1000)
                            check(peer.state.value == VoicePeerState.Connected)
                            val report = CompletableDeferred<RTCStatsReport>()
                            peer.getStats { report.complete(it) }
                            val packets = logReport(sequence, withTimeout(5_000) { report.await() })
                            if (firstPackets == null) firstPackets = packets
                            lastPackets = packets
                        }
                        val first = checkNotNull(firstPackets)
                        val last = checkNotNull(lastPackets)
                        assertTrue("Android did not receive browser audio packets", last.first > first.first)
                        assertTrue("Android did not send audio packets", last.second > first.second)
                        Log.i(TAG, "sampling-finished")
                    } finally {
                        peer.close()
                        peerId?.let { api.leaveVoice(roomId, it) }
                    }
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

    private fun logReport(sequence: Int, report: RTCStatsReport): Pair<Long, Long> {
        val stats = report.statsMap.values
        val pairIds = stats.filter { it.type == "transport" }.mapNotNull { it.members["selectedCandidatePairId"] }
        val wallTimeMillis = System.currentTimeMillis()
        var received = 0L
        var sent = 0L
        for (row in stats) {
            val fields = when (row.type) {
                "inbound-rtp", "outbound-rtp", "remote-inbound-rtp", "media-source" -> {
                    if (row.members["kind"] != "audio") continue
                    AUDIO_FIELDS
                }
                "media-playout" -> PLAYOUT_FIELDS
                "candidate-pair" -> {
                    if (row.id !in pairIds && !(pairIds.isEmpty() && row.members["nominated"] == true &&
                        row.members["state"] == "succeeded")) continue
                    RTT_FIELDS
                }
                else -> continue
            }
            if (row.type == "inbound-rtp") received += (row.members["packetsReceived"] as? Number)?.toLong() ?: 0L
            if (row.type == "outbound-rtp") sent += (row.members["packetsSent"] as? Number)?.toLong() ?: 0L
            val data = JSONObject().put("sequence", sequence).put("wallTimeMs", wallTimeMillis)
                .put("statsTimeUs", row.timestampUs).put("id", row.id).put("type", row.type)
            for (key in fields) {
                when (val value = row.members[key]) {
                    is Number -> if (value.toDouble().isFinite()) data.put(key, value)
                    is String -> data.put(key, value)
                }
            }
            Log.i(TAG, data.toString())
        }
        return received to sent
    }

    private companion object {
        const val TAG = "CampfireVoiceStats"
        val AUDIO_FIELDS = listOf(
            "mid", "playoutId", "ssrc", "packetsReceived", "packetsSent", "packetsLost", "packetsDiscarded",
            "jitter", "jitterBufferDelay", "jitterBufferTargetDelay", "jitterBufferMinimumDelay",
            "jitterBufferEmittedCount", "totalSamplesReceived", "concealedSamples", "silentConcealedSamples",
            "concealmentEvents", "insertedSamplesForDeceleration", "removedSamplesForAcceleration",
            "totalProcessingDelay", "totalAudioEnergy", "totalSamplesDuration", "audioLevel",
            "roundTripTime", "totalRoundTripTime", "roundTripTimeMeasurements",
        )
        val PLAYOUT_FIELDS = listOf(
            "totalSamplesCount", "totalSamplesDuration", "totalPlayoutDelay", "synthesizedSamplesDuration",
            "synthesizedSamplesEvents",
        )
        val RTT_FIELDS = listOf("currentRoundTripTime", "totalRoundTripTime", "responsesReceived", "packetsSent", "packetsReceived")
    }
}
