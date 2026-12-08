# Campfire Desktop

Native Rust and [CPUI](https://github.com/deeix-ai/cpui) client for `https://campfire.64mb.ru`. It uses the same JSON API as the Android app. The initial desktop client supports sign-in, room lists, recent messages and older pages, text messages, and attachment uploads and downloads. It refreshes recent messages every five seconds; native WebSocket subscriptions and voice calls are not implemented yet.

The desktop session stays in memory. Closing the app discards it. Passwords and cookies are not written to disk by the client.

```sh
cargo run --manifest-path desktop/Cargo.toml --locked
cargo test --manifest-path desktop/Cargo.toml --locked
```

The **Desktop packages** workflow builds the app on all three platforms. Artifacts are unsigned by a publisher and are not notarized. The Linux packages are built on Ubuntu 24.04 and require glibc 2.39 or newer.

| Target | Package | Build after `cargo build --locked --release` in `desktop/` |
| --- | --- | --- |
| macOS arm64 | `.dmg` | `bash package-mac.sh` |
| Debian amd64 and Arch x86_64 | `.deb`, `.pkg.tar.zst` | `bash package-linux.sh` (requires Docker) |
| Windows x64 | `.exe` | `mkdir dist`, then `makensis /DVERSION=0.1.0 installer.nsi` |
