# Campfire for Android

A native Kotlin/Jetpack Compose client for Android 15 and newer (minSdk 35). Uses the server's mobile JSON API and Action Cable; requires the corresponding server changes in this repository.

## Build and run

Install JDK 17 or 21 and Android SDK platform 35. Set `ANDROID_HOME` or add `sdk.dir` to untracked `local.properties`.

```sh
./gradlew :app:assembleDebug
adb install -r app/build/outputs/apk/debug/app-debug.apk
```

Open Campfire and enter your server origin, email and password. Production connections require HTTPS and a valid system-trusted certificate. Server URLs must contain only an origin, without a path, user info, query or fragment. The app does not bypass TLS validation. For isolated development, debug builds permit only HTTP loopback origins `http://127.0.0.1:3000` or `http://localhost:3000`, with `adb reverse tcp:3000 tcp:3000` forwarding to a local server. Release builds reject all HTTP URLs.

`./gradlew :app:assembleRelease` enables R8 and resource shrinking. Release APKs are unsigned: configure your own signing credentials outside version control before distributing. Debug APKs use Android's development key and are suitable only for internal testing.

## GitHub updates

In a release build, open the three-dot menu beside the language globe and choose **Check for updates**. The dialog opens while Campfire reads public Android releases from
`64mb/campfire`, offers a newer version in a dialog and downloads it after approval. It checks
the SHA-256 digest and APK identity before handing the file to the Android installer, where the
user confirms installation. The Android setting for installing apps from Campfire must be enabled.

Set the Actions variable `ANDROID_RELEASE_SIGNING_ENABLED` to `true` after configuring signing.
Push a stable tag such as `android-v1.0.1` to run the Android release workflow. It publishes
`campfire-android.apk` and `campfire-android.apk.sha256`. Version codes use
`major × 1,000,000 + minor × 1,000 + patch`. Configure the following Actions secrets for
the project's persistent release signing key:

- `ANDROID_KEYSTORE_BASE64`
- `ANDROID_KEYSTORE_PASSWORD`
- `ANDROID_KEY_ALIAS`
- `ANDROID_KEY_PASSWORD`

Existing installations can receive updates signed with their existing signing key. An installation
using the local development key must migrate to the distribution signer before it can receive
official updates.

## Voice calls

Open a room and tap **Voice** in its header. Grant microphone permission and tap **Join voice**.
Administrators can enable voice from the same dialog when the server is configured for WebRTC.
The call can continue while you navigate Campfire or switch apps. Use **Leave call** in Campfire
or the ongoing call notification to end it. Calls use the same rooms, WebRTC signaling and UDP
transport as the browser client. Leaving releases audio even when a join response is pending.
The client removes a late peer when its ID arrives. A new call in the same room waits for this
cleanup before opening the microphone. Other rooms can start independently. See [server setup](../README.md#browser-voice).

## Tests

Run the JVM unit tests with `./gradlew :app:testDebugUnitTest`. Build the instrumentation APK with `./gradlew :app:assembleIntegration :app:assembleIntegrationAndroidTest`.

With one unlocked Android 15+ device or emulator connected over ADB, run `./gradlew :app:connectedIntegrationAndroidTest`. The suite installs under `chat.campfire.integration` with its own preferences and Keystore. Its on-device HTTP and HTTPS fixtures need no backend credentials, internet connection, or ADB reverse forwarding.

The UI, background connection and voice teardown tests use TLS. Closing an idle HTTPS connection
can send a final TLS alert, so these tests also catch network writes on the main thread during
shutdown. Gradle generates a loopback certificate for the integration build. Only the test APK
contains its private key. The integration app trusts the certificate only for `127.0.0.1`.

To run just the HTTP and WebSocket scenarios, add
`-Pandroid.testInstrumentationRunnerArguments.class=chat.campfire.ApiIntegrationTest` to the connected test command.
The Compose scenarios exercise the foreground activity, document picker results, and actions from posted notifications. Keep the screen unlocked throughout the run.

The instrumentation suite covers session cookies and sign-out, room history and pagination, text send and retry, attachment upload and download, Action Cable events, background notification controls and navigation, voice signaling, and native audio-only SDP generation.

To exercise voice with release optimizations on a physical device, use a dedicated Rust test
server and account with an accessible voice-enabled room. The test joins and leaves twice by default
(`voiceCycles` accepts 2–20), checks mute, routing, stale notification actions, background operation,
rapid cancellation and switching off background messages during a call. It verifies that the
activity survives and the server removes the participant.
The integration APK uses a separate package from the installed app. The minified test build keeps
the library and application APIs used from the separate test APK. The production release uses
its own shrinker rules.

```sh
CAMPFIRE_TEST_MINIFIED=1 ./gradlew :app:connectedIntegrationAndroidTest \
  -Pandroid.testInstrumentationRunnerArguments.class=chat.campfire.VoicePeerIntegrationTest,chat.campfire.VoiceCallIntegrationTest \
  -Pandroid.testInstrumentationRunnerArguments.voiceServer="$VOICE_TEST_SERVER" \
  -Pandroid.testInstrumentationRunnerArguments.voiceEmail="$VOICE_TEST_EMAIL" \
  -Pandroid.testInstrumentationRunnerArguments.voicePassword="$VOICE_TEST_PASSWORD"
```

For a local test server, forward TCP signaling with ADB and advertise a UDP address the phone can reach.

Use the [automated feedback test](benchmarks/voice/README.md) to create the isolated server, run repeated calls and check for returned tones and latency in both directions. Only debug and integration builds accept HTTP loopback, including the minified integration variant.

If the app disappears, capture `adb shell dumpsys activity exit-info chat.campfire` and the relevant timestamps from `adb logcat -b crash -d` before reinstalling. The call service attaches a non-identifying phase (including `voice:ice`, `voice:join`, `voice:dispose-peer` and `voice:dispose-factory`) to Android's `ApplicationExitInfo` process state summary. No account, room, audio, SDP or token is included. Check the package and time: the integration runner intentionally stops `chat.campfire.integration` between runs.

## Behavior and limits

- Cookies are encrypted using an AES-GCM key held by Android Keystore. Passwords stay in memory only. Android backup is disabled. Signing out clears local credentials immediately and attempts to revoke the server session with a bounded request
- Requests carry Origin and Sec-Fetch-Site headers. Cookies and authenticated attachment requests stay on the configured origin. API redirects are rejected. Attachment downloads follow at most six redirects after validating the same origin at every step
- Rooms and message history load through the mobile JSON API. Older messages are paginated. WebSocket room events and reconnects refresh the latest history, reloading through the oldest loaded message to catch missed pages and reconcile edits/deletions
- Failed sends retain text, attachment and the same client-generated message ID for explicit retry. Editing the draft creates a new ID. Large attachments stream from the Storage Access Framework rather than loading into memory
- Raster photo attachments show an inline preview without a duplicate filename and open in an in-app dialog when tapped. Image downloads are limited to 20 MB, decoded dimensions to 1536 pixels, and their session bitmap cache to 16 MB. Animated formats show a still frame. Unsupported or failed previews retain the filename action
- Other attachments open through Android's chooser using temporary FileProvider read access. Downloads reside in private app cache, which Android may evict
- Your messages align to the right and other messages align to the left, using the authenticated user ID returned by the server
- Switching rooms cancels the previous foreground history request. A known change on the latest page refreshes that page and reuses the loaded prefix when the pages overlap. Reconnects, missing IDs, deleted messages and changes outside that page trigger reconciliation through the oldest loaded message
- Consecutive messages from the same user share one author header. Timestamps always use local 24-hour time, with a date for older messages
- Room cards show direct-chat participant avatars (up to four) and shared-room initials
- Authors use rounded square avatars with an initials fallback for missing or unsupported images (including SVG). Avatar downloads stay on the server origin, are limited to 2 MB, and decoded bitmaps share a 2 MB session cache
- The interface supports English and Russian and follows the system language by default. The globe menu on sign-in and room-list screens switches between System default, Русский and English using Android app locales, which the OS remembers
- The interface follows the system light/dark setting. Message text is selectable. Rich message HTML is displayed as plain text
- Background messages are opt-in from the room list and require Android notification permission. The app runs a special-use foreground service with a persistent notification and a Stop action, uses one authenticated WebSocket for all rooms, and posts incoming messages without Google services. Own messages and the currently visible room are suppressed. Sign-out immediately stops the service and cancels its authenticated requests
- The first activation establishes a per-server/account/room cursor without notifying old messages. Cursors survive process restarts. Catch-up examines up to eight history pages per room and posts the latest eligible message, so very large backlogs are summarized rather than replayed as a notification flood. Server history cursors use creation time and message ID to disambiguate equal timestamps
- This is a foreground connection, not push delivery. Doze, network restrictions, manufacturer battery policies, force-stop and Android Task Manager can suspend or stop it. There is no boot receiver or automatic background service restart. After the process is stopped, reopening the app resumes a previously enabled mode from the visible activity. The mode uses additional battery and a persistent notification; Google services are not required
- Drafts and pending uploads are not a durable outbox. Process death may discard a selected attachment or an in-flight message ID. Check room history before resending after process death
