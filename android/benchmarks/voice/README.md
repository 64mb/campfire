# Campfire voice latency

## Automated device feedback test

On macOS or Linux, connect one unlocked Android 15+ device with ADB. Use a private LAN.
The host needs the server build prerequisites, JDK 21, the Android SDK, Python 3, Node and Chromium.
The following commands use only the integration package and a temporary installation with two random-password accounts.
HTTP stays on loopback via ADB reverse. The phone must reach the host's LAN IP over UDP.

```sh
npm --prefix web ci && npm --prefix web run build
npm --prefix parity ci && (cd parity && npx playwright install chromium)
CAMPFIRE_WEB_DIST="$PWD/web/dist" cargo build -p campfire
(cd android && CAMPFIRE_TEST_MINIFIED=1 ./gradlew :app:assembleIntegration :app:assembleIntegrationAndroidTest)
adb install -r android/app/build/outputs/apk/integration/app-integration.apk
adb install -r android/app/build/outputs/apk/androidTest/integration/app-integration-androidTest.apk
python3 -B android/benchmarks/voice/run.py "$LAN_IP" tmp/bench/device-run --cycles 20
```

Use a new output directory per run. `--lifecycle-only` skips Chromium and tone sampling.
The lifecycle test uses the real microphone, exercises speaker and earpiece routing where available,
background/foreground, stale notification actions, double stop and cancellation during startup.
The separate measurement replaces microphone input with tones. No audio files are saved.
Read `summary.json` for delay distributions, packet loss, concealment, jitter buffers and
self-tone detections. The run fails on a returned sustained own tone, fewer than ten matches,
less than 90% pulse delivery in either direction, or median latency outside 0–250 ms
(`--max-median-ms` overrides the upper bound). This is a LAN regression check, not a WAN SLA.

On a Xiaomi M2002J9G with Android 15, the pre-change medians were 170 ms web → phone and
85 ms phone → web. Three post-change runs ranged from 108–169 ms and 81–87 ms respectively,
with all eligible pulses matched. The two runs with self-tone detection reported no own tones.
Android reported `VOICE_COMMUNICATION` and enabled hardware AEC. Its measured receive jitter
buffer averaged 91–114 ms across the three runs. The spread does not establish a consistent
latency improvement. Neither synthetic tones nor the AEC enable flag establish acoustic suppression.

## Manual experiments

Use an isolated Rust Campfire server, a voice-enabled room and separate test accounts
for the physical Android phone and browser. Keep the hardware audio routes fixed between
runs. For a local server, forward HTTP with `adb reverse` and advertise a UDP address the
phone can reach directly.

1. Open the test room in Chromium or Orca and evaluate [browser.js](browser.js) in the page
   before joining. It substitutes a 900 Hz pulse for the browser microphone and detects
   700 Hz pulses from Android. Join voice. Reload the page before changing configurations.
2. Run `python3 clock.py > clock.json` on the browser host with the phone connected to ADB.
   It estimates the phone's clock offset and saves the command round-trip times.
3. From the `android` directory, run the measurement using credentials for the isolated instance.

   ```sh
   ./gradlew :app:connectedIntegrationAndroidTest \
     -Pandroid.testInstrumentationRunnerArguments.class=chat.campfire.VoiceLatencyIntegrationTest \
     -Pandroid.testInstrumentationRunnerArguments.voiceServer="$VOICE_TEST_SERVER" \
     -Pandroid.testInstrumentationRunnerArguments.voiceEmail="$VOICE_TEST_EMAIL" \
     -Pandroid.testInstrumentationRunnerArguments.voicePassword="$VOICE_TEST_PASSWORD" \
     -Pandroid.testInstrumentationRunnerArguments.voiceMeasureRoomId="$VOICE_TEST_ROOM" \
     -Pandroid.testInstrumentationRunnerArguments.voiceMeasureSeconds=22 \
     -Pandroid.testInstrumentationRunnerArguments.voiceMeasureTones=true
   ```

4. Save `JSON.stringify(campfireLatency.capture())` from the browser as `browser.json`.
   Save Android stats with
   `adb logcat -d -v brief -s CampfireVoiceStats:I CampfireVoiceTone:I > android.log`.
   Run `python3 summarize.py clock.json browser.json android.log`.

The synthetic path runs from audio generation to the decoded audio callback. Android's callback
fires after an AudioTrack write. The remaining hardware playback and capture latencies require
an acoustic measurement. The script also reports transport RTT, the average WebRTC jitter
buffer delay, packet loss and samples reconstructed to fill gaps. Compare several runs and
the number of detected pulses to distinguish a latency reduction from dropped audio.

For comparison runs, pass one of these extra instrumentation arguments. Leave all of them
unset to use the normal shipping audio configuration.

- `voiceLowLatencyPlayout=true`: request Android's fast audio output
- `voiceFastJitterCatchup=true`: enable faster NetEq acceleration
- `voiceNetEqResampleIntervalMs=100`: change NetEq's delay sampling interval

## Xiaomi Android 15 and Orca Chromium, December 2026

The 48 kHz browser graph and local network were held fixed. The loss run dropped every
73rd outbound browser RTP packet before the SFU. Each row summarizes approximately
20 seconds after warm-up.

| Scenario | Web → Android median | Android → web median | Android jitter buffer | Android concealed samples |
| --- | ---: | ---: | ---: | ---: |
| Clean connection, shipping settings | 128 ms | 64 ms | 91 ms | 0 |
| Upstream loss, previous Rust behavior | 355 ms | 75 ms | 274 ms | 12,250 |
| Upstream loss, Rust 60 ms reorder deadline | 146 ms | 86 ms | 90 ms | 8,237 |

All 16 and 17 eligible web-to-Android markers matched in the two loss runs. The
60 ms limit only affects frames held behind an upstream gap. Android's low-latency
output shortened the mixer track buffer on this device but caused excessive receiver queue
growth in the synthetic tests. Android playback defaults were retained.

## Faster NetEq acceleration on the same Xiaomi

A direct LAN run used baseline → `voiceFastJitterCatchup=true` → baseline. Each run matched all
16 eligible tone pulses in each direction and observed a 4–5 ms transport RTT.

| Configuration | Web → Android median | Android → web median | Android jitter buffer |
| --- | ---: | ---: | ---: |
| Baseline 1 | 141 ms | 93 ms | 78 ms |
| Faster NetEq acceleration | 137 ms | 92 ms | 93 ms |
| Baseline 2 | 115 ms | 113 ms | 61 ms |

The faster setting did not show a consistent latency improvement compared with the spread across
baseline runs, so it remains off by default. These synthetic tests bypass normal microphone
processing and do not measure acoustic echo, noise reduction, or TURN performance.

## Troubleshooting

The summary uses the latest Android sampling start and requires a matching finish for the same
PID, stats and a window beyond the two-second warm-up. Keep both markers in manual captures.
A complete window can still contain gaps if logcat dropped individual samples.

On instrumentation failure or timeout, the runner requests exit history for
`chat.campfire.integration` only and saves it as `<test class>-exit-info.txt` in the output
directory. The request times out after ten seconds. History may be unavailable, empty or
include earlier runs. A timeout does not imply the device process exited. Keep these files
local and review them before sharing.

If the runner reports a process crash, the script also runs `VoiceExitHistoryTest` to
read the phase attached to native exits from the last 32 records for the integration
package. The optional `<test class>-native-exits.txt` lists the timestamp, PID, exit
status and phase. A timeout alone does not start another instrumentation process.
Correlate the timestamp and PID with the native stack and its library build ID before
drawing conclusions about a specific run.

Run the offline harness tests from the repository root with
`python3 -B -m unittest discover -s android/benchmarks/voice`
