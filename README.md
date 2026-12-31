# Lytt

A cross-device offline-first music and podcast player for native desktops, E-Ink phones, and standard Android devices.

- **Website:** [atlify.com/lytt](https://atlify.com/lytt)
- **License:** Apache-2.0

*Lytt* means "listen" in Norwegian.

## What it does

- **Listen on desktop, pick up on your phone:** Both desktop and mobile are full listening players. Pause an album or podcast at your desk and resume at the exact timestamp on your Kompakt or Android phone.
- **Everything in sync over Iroh 1.7:** Libraries, playlists, playback queues, play/pause handoff sessions, playback speed, and content-addressed audio blobs sync directly peer-to-peer over `/atlify/lytt/sync/1`.
- **Optional Heim home node:** Pair your devices with [Heim](https://github.com/atlifylabs/heim) so audio files and queue changes keep syncing even when your laptop is asleep.
- **No accounts, no subscriptions:** All audio stays on your own hardware, with an optional Local / Direct only toggle.

## Architecture

| Component | Stack | Role |
|---|---|---|
| `crates/lytt-proto` | Rust + Postcard | `/atlify/lytt/sync/1` wire protocol (tracks, playlists, queues, playback handoff, BLAKE3 blob refs) |
| `crates/lytt-store` | Rust + `atlify-sync` + SQLite | Local catalog, synced playlists, Up-Next queue, and cross-device handoff state |
| `crates/lytt-sync` | Rust + `atlify-net` + `atlify-identity` + Iroh 1.7 | Peer-to-peer catalog diff, `atlify1_` QR pairing, and encrypted QUIC sync |
| `crates/lytt-desktop` | Rust + `atlify-gpui` + `atlify-updater` | Native GPUI desktop listening player with transport bar and synced queue drawer |
| `apps/android` | Kotlin 2.2 + Compose + `com.atlify:eink-ui` | Standalone E-Ink and Android audio player (`com.atlify.lytt`) |

## Build & Test

```bash
mbx test --workspace
cd apps/android && gradle testReleaseUnitTest
```

## License

Apache-2.0. See [LICENSE](./LICENSE).
