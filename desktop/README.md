# Campfire Desktop

Native Rust and [CPUI](https://github.com/deeix-ai/cpui) client for Campfire. Enter your server's HTTPS origin on the sign-in screen. It uses the same JSON API as the Android app. The client has sign-in, rooms, recent messages and older pages, text messages, and attachment uploads and downloads. Action Cable refreshes the active timeline on updates, with a periodic refresh as a fallback.

The app remembers the server address and email. With **Stay signed in**, it stores only the session token in macOS Keychain, Windows Credential Manager, or the Linux Secret Service. Passwords are never saved. On Linux, an unlocked Secret Service provider such as GNOME Keyring or KWallet is required to remember a session; sign-in for the current run works without one.

**Check for updates** checks official GitHub releases on demand. The desktop app does not contact GitHub for updates on startup. Choose **Download** to save the matching installer and verify its SHA-256 digest. Close Campfire and install the verified package to finish the update; the app never silently runs an installer.

Use **Join voice muted** in a voice-enabled room. The microphone opens only after the WebRTC connection is established. You send silence until you click **Unmute**. A transport disconnect releases the audio streams and clears the mixer before reconnection. Voice tries direct IPv4 UDP first. If ICE is still disconnected after 500 ms, the client tries the first authenticated UDP TURN endpoint with a numeric IPv4 address from the server. Configure [Campfire TURN](../README.md#browser-voice) on the server. Networks blocking all UDP still prevent a call. After a 12-second connection timeout the client leaves the room.

Acoustic echo cancellation is experimental. Set `CAMPFIRE_VOICE_AEC=1` before launching the client to enable AEC3. The playback reference includes silence and reflects the samples actually written to the output buffer. The filter resets across microphone state changes. A synthetic delayed, reflected signal showed 68.9 dB echo reduction after convergence. With a second, independent signal, output level was 2.7 dB below the local signal and delay-aligned correlation was 0.82. These figures describe a simulated acoustic path. Use headphones until you have checked your speaker and microphone setup.

Room selection starts up to two concurrent loads and keeps only the last waiting selection. A short 16 ms delay on the second worker lets rapid switches settle. The periodic refresh completes independently. See the [audit measurements](../plans/audit-20261223.md) for request counts and the latency trade-off.

```sh
cargo run --manifest-path desktop/Cargo.toml --locked
cargo test --manifest-path desktop/Cargo.toml --locked
```

Building voice requires a C toolchain and CMake. Linux also requires ALSA and D-Bus development headers (`libasound2-dev` and `libdbus-1-dev` on Debian or Ubuntu).

With the Campfire server binary built (`cargo build -p campfire`), run `python3 desktop/smoke.py` from the repository root. It creates a disposable loopback installation, checks message delivery over Action Cable and attachment download, and verifies that two clients exchange synthetic Opus audio and leave the room. The test covers direct UDP, a blocked direct route with TURN, and two silent routes. In the first two cases each endpoint must detect at least 25 frames of the other endpoint's tone and reject its own tone, including when mixed with remote audio. It does not record from the system microphone or touch production data.

With synthetic 20 ms frames, the first complete frame now plays on the first mixer tick rather than the second. After a 60 ms burst, the 44.1 kHz stereo output test leaves 20 ms queued after a 20 ms callback instead of 40 ms. A single longer Opus packet is not treated as a burst. The RTP gap window is now 3 packets or 40 ms instead of 15 packets or 1 s. These limits trade tolerance of late packets for shorter queues; they are not end-to-end delay measurements. A reconnect starts muted again.

The **Desktop packages** workflow builds the app on all three platforms. Artifacts are unsigned by a publisher and are not notarized. The Linux packages are built on Ubuntu 24.04 and require glibc 2.39 or newer.

| Target | Package | Build after `cargo build --locked --release` in `desktop/` |
| --- | --- | --- |
| macOS arm64 | `.dmg` | `bash package-mac.sh` |
| Debian amd64 and Arch x86_64 | `.deb`, `.pkg.tar.zst` | `bash package-linux.sh` (requires Docker) |
| Windows x64 | `.exe` | `mkdir dist`, then `makensis /DVERSION=0.1.3 installer.nsi` |
