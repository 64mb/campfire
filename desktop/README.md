# Campfire Desktop

Native Rust and [CPUI](https://github.com/deeix-ai/cpui) client for Campfire. Enter your server's HTTPS origin on the sign-in screen. It uses the same JSON API as the Android app. The client has sign-in, rooms, recent messages and older pages, text messages, and attachment uploads and downloads. Action Cable refreshes the active timeline on updates, with a periodic refresh as a fallback.

The app remembers the server address and email. With **Stay signed in**, it stores only the session token in macOS Keychain, Windows Credential Manager, or the Linux Secret Service. Passwords are never saved. On Linux, an unlocked Secret Service provider such as GNOME Keyring or KWallet is required to remember a session; sign-in for the current run works without one.

**Check for updates** checks official GitHub releases on demand. The desktop app does not contact GitHub for updates on startup. Choose **Download** to save the matching installer and verify its SHA-256 digest. Close Campfire and install the verified package to finish the update; the app never silently runs an installer.

Use **Join voice** in a voice-enabled room. The microphone opens only after the WebRTC connection is established. Mute and leave controls are available during the call. Voice currently uses direct IPv4 UDP, without a TURN relay or acoustic echo cancellation. Use headphones to avoid echo.

```sh
cargo run --manifest-path desktop/Cargo.toml --locked
cargo test --manifest-path desktop/Cargo.toml --locked
```

Building voice requires a C toolchain and CMake. Linux also requires ALSA and D-Bus development headers (`libasound2-dev` and `libdbus-1-dev` on Debian or Ubuntu).

With the Campfire server binary built (`cargo build -p campfire`), run `python3 desktop/smoke.py` from the repository root. It creates a disposable loopback installation, checks message delivery over Action Cable and attachment download, and verifies that two clients exchange synthetic Opus audio and leave the room. It does not record from the system microphone or touch production data.

The **Desktop packages** workflow builds the app on all three platforms. Artifacts are unsigned by a publisher and are not notarized. The Linux packages are built on Ubuntu 24.04 and require glibc 2.39 or newer.

| Target | Package | Build after `cargo build --locked --release` in `desktop/` |
| --- | --- | --- |
| macOS arm64 | `.dmg` | `bash package-mac.sh` |
| Debian amd64 and Arch x86_64 | `.deb`, `.pkg.tar.zst` | `bash package-linux.sh` (requires Docker) |
| Windows x64 | `.exe` | `mkdir dist`, then `makensis /DVERSION=0.1.2 installer.nsi` |
