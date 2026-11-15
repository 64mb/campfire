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

## Behavior and limits

- Cookies are encrypted using an AES-GCM key held by Android Keystore. Passwords stay in memory only. Android backup is disabled. Signing out revokes the server session and clears local credentials even when the server session has expired or the server is unreachable
- Requests carry Origin and Sec-Fetch-Site headers. Cookies and authenticated attachment requests stay on the configured origin. API redirects are rejected. Attachment downloads follow at most six redirects after validating the same origin at every step
- Rooms and message history load through the mobile JSON API. Older messages are paginated. WebSocket room events and reconnects refresh the latest history, reloading through the oldest loaded message to catch missed pages and reconcile edits/deletions
- Failed sends retain text, attachment and the same client-generated message ID for explicit retry. Editing the draft creates a new ID. Large attachments stream from the Storage Access Framework rather than loading into memory
- Raster photo attachments show an inline preview without a duplicate filename and open in an in-app dialog when tapped. Image downloads are limited to 20 MB, decoded dimensions to 1536 pixels, and their session bitmap cache to 16 MB. Animated formats show a still frame. Unsupported or failed previews retain the filename action
- Other attachments open through Android's chooser using temporary FileProvider read access. Downloads reside in private app cache, which Android may evict
- Your messages align to the right and other messages align to the left, using the authenticated user ID returned by the server
- Consecutive messages from the same user share one author header. Timestamps always use local 24-hour time, with a date for older messages
- Room cards show direct-chat participant avatars (up to four) and shared-room initials
- Authors use rounded square avatars with an initials fallback for missing or unsupported images (including SVG). Avatar downloads stay on the server origin, are limited to 2 MB, and decoded bitmaps share a 2 MB session cache
- The interface supports English and Russian and follows the system language by default. The globe menu on sign-in and room-list screens switches between System default, Русский and English using Android app locales, which the OS remembers
- The interface follows the system light/dark setting. Message text is selectable. Rich message HTML is displayed as plain text
- Background messages are opt-in from the room list and require Android notification permission. The app runs a special-use foreground service with a persistent notification and a Stop action, uses one authenticated WebSocket for all rooms, and posts incoming messages without Google services. Own messages and the currently visible room are suppressed. Sign-out immediately stops the service and cancels its authenticated requests
- The first activation establishes a per-server/account/room cursor without notifying old messages. Cursors survive process restarts. Catch-up examines up to eight history pages per room and posts the latest eligible message, so very large backlogs are summarized rather than replayed as a notification flood. Existing server history cursors compare timestamps, so identical timestamp boundaries retain the server API limitation
- This is a foreground connection, not push delivery. Doze, network restrictions, manufacturer battery policies, force-stop and Android Task Manager can suspend or stop it. There is no boot receiver or automatic background service restart. After the process is stopped, reopening the app resumes a previously enabled mode from the visible activity. The mode uses additional battery and a persistent notification; Google services are not required
- Drafts and pending uploads are not a durable outbox. Process death may discard a selected attachment or an in-flight message ID. Check room history before resending after process death
