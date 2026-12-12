package chat.campfire

import android.media.AudioFormat
import android.util.Log
import livekit.org.webrtc.audio.JavaAudioDeviceModule
import org.json.JSONObject
import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.sin

internal class VoiceToneProbe(private val run: String) {
    private var captureFrame = 0L
    private var receivingTone = false
    private var ownToneFrames = 0

    fun configure(builder: JavaAudioDeviceModule.Builder) {
        builder.setAudioBufferCallback { buffer, format, channels, rate, size, captureTime ->
            if (format == AudioFormat.ENCODING_PCM_16BIT) {
                val samples = buffer.duplicate().order(ByteOrder.nativeOrder()).apply { clear() }.asShortBuffer()
                val frames = minOf(size / (2 * channels), samples.capacity() / channels)
                val period = rate * 6L / 5
                val pulse = rate * 14L / 100
                val step = 2 * PI * OUTGOING_HZ / rate
                repeat(frames) { index ->
                    val offset = (captureFrame + index) % period
                    if (offset == 0L) marker("tx")
                    val value = if (offset < pulse) (9_000 * sin(step * offset)).toInt().toShort() else 0
                    repeat(channels) { channel -> samples.put(index * channels + channel, value) }
                }
                captureFrame += frames
            }
            captureTime
        }
        builder.setPlaybackSamplesReadyCallback { samples ->
            if (samples.audioFormat != AudioFormat.ENCODING_PCM_16BIT) return@setPlaybackSamplesReadyCallback
            val data = ByteBuffer.wrap(samples.data).order(ByteOrder.nativeOrder()).asShortBuffer()
            val n = data.remaining() / samples.channelCount
            val coefficient = 2 * cos(2 * PI * INCOMING_HZ / samples.sampleRate)
            val ownCoefficient = 2 * cos(2 * PI * OUTGOING_HZ / samples.sampleRate)
            var own = 0.0
            var ownPrevious = 0.0
            var power = 0.0
            var previous = 0.0
            var beforePrevious = 0.0
            repeat(n) { index ->
                val value = data.get(index * samples.channelCount).toDouble()
                power += value * value
                val next = value + coefficient * previous - beforePrevious
                beforePrevious = previous
                previous = next
                val ownNext = value + ownCoefficient * own - ownPrevious
                ownPrevious = own
                own = ownNext
            }
            val tonePower = previous * previous + beforePrevious * beforePrevious - coefficient * previous * beforePrevious
            val ratio = 2 * tonePower / (n * power)
            val detected = n > 0 && power / n > 90_000 && ratio > 0.55
            if (detected && !receivingTone) marker("rx")
            receivingTone = detected
            val ownPower = own * own + ownPrevious * ownPrevious - ownCoefficient * own * ownPrevious
            ownToneFrames = if (n > 0 && power / n > 90_000 && 2 * ownPower > 0.3 * n * power) ownToneFrames + 1 else 0
            if (ownToneFrames == 3) marker("self")
        }
    }

    private fun marker(direction: String) {
        Log.i("CampfireVoiceTone", JSONObject().put("run", run).put("direction", direction)
            .put("epochMs", System.currentTimeMillis()).toString())
    }

    private companion object {
        const val OUTGOING_HZ = 700
        const val INCOMING_HZ = 900
    }
}
