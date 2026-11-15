# Android and web verification

Verified on 15 November 2026 using a physical Android 15 device (API 35), connected through ADB
over Wi-Fi, and an isolated local Campfire database with synthetic accounts. No production account
credentials were used.

## Android

- Kotlin and Jetpack Compose, minSdk 35, HTTPS-only release configuration
- `assembleDebug`, `assembleRelease`, `testDebugUnitTest`, `testReleaseUnitTest` and `lintDebug`
- Eleven unit tests per build variant cover URL origin validation, Unicode avatar initials,
  consecutive-author grouping, forced local 24-hour time formatting, login error classification,
  raster-image preview MIME handling and background notification filtering
- Physical-device checks: login, restored session, room list, paginated message interface,
  outgoing messages, incoming WebSocket events, uploaded file and byte-identical download
- A temporarily suspended local server produced the reconnecting state; resuming the same server
  restored the connection. The history also reconciled a message missed during a failed HTTP refresh
- Separate test participants verify own messages on the right and others on the left, shared
  background, author grouping, image avatars and initials fallback
- Physical-device language switching checked English, Russian and the system default through
  Android LocaleManager, without additional localization libraries
- Physical-device follow-up checks verified inline JPEG preview and in-app modal open/close,
  foreground-service startup and incoming notifications while the app is backgrounded,
  notification-to-room navigation followed by a successful send and incoming WebSocket message,
  visible-room notification suppression and the notification stop action
- Screenshots checked the adaptive launcher icon, rounded square avatars, room avatars, compact
  inline composer, file row and long room
  names. Downloads use the Android chooser rather than opening untrusted content inside a WebView

The optimized release APK is approximately 2.43 MB including an internal-test signature. This is APK file size, not installed
size or Play download size. The device test build uses the development key. Production signing
credentials are not committed. Optional foreground-service reception is implemented without Google services. It requires
notification permission, keeps an ongoing notification and remains subject to Android power management. See [Android behavior and limits](../android/README.md) and
[notification decisions](android-notifications.md).

## Server

- `cargo fmt --all --check`
- `cargo clippy --workspace --exclude html5ever --all-targets -- -D warnings`
- `cargo test --workspace --exclude html5ever` exits successfully, with libtest reporting
  799 passed and 11 ignored across 38 suites
- Five new API integration tests use checked-in fixtures without Docker seeds. They exercise
  authentication, hostile Origin rejection, JSON history, author/room-scoped retry deduplication,
  attachment metadata, revoked membership, malformed/empty attachments, corrupt media and
  direct-room avatar participant filtering
- A real WebSocket regression exercises invalidations for shared create, edit and delete paths

Existing tests that require generated parity seeds skip their work because Docker is unavailable.
Media byte comparisons tied to the reference's libvips/ffmpeg versions are also skipped on this
machine's newer media libraries. The reported test count must not be read as a complete Docker
parity run. Production deployment and login against a user's server are not covered by these tests.

## Web

- Browser screenshots inspected at desktop and phone widths, in light and dark themes
- Long room names truncate without pushing header actions into each other; phone document width
  remains within the viewport and composer buttons retain 44 px touch targets
- User avatars are square with rounded corners, chat has more usable width, composer and sidebar
  controls share a consistent visual style, keyboard focus remains visible
- A message sent using the real Lexxy editor reaches the server; timestamps show `HH:mm` even
  with an English browser locale
- `npm test` in `parity/`: 22 passed; `npm run typecheck`: passed
- The reference overlay mirrors only deliberate owned styles, current-room markers and clock
  formatting. Rust captures remain unmodified; pixel comparison is not disabled

Independent reviews by separate agents using gpt-6.1-sol with medium reasoning found issues in
post-save attachment delivery, empty upload validation and Android action concurrency. These were
fixed, regression-tested where applicable, and reviewed again. Final UI follow-ups were also reviewed. Device testing exposed a Compose-disposal API lifetime
bug during notification navigation; UI API ownership moved to the Activity and the complete
notification-open/send/receive scenario passed again without errors.

## Scope decisions

PostgreSQL is deferred. Voice is researched and specified, not implemented in this change: Rust,
one server, str0m and voice enabled in existing text rooms, without global push-to-talk. See
[voice research](voice-research.md).
