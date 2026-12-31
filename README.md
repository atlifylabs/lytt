# Lytt

**Offline-first music & podcast player for E-Ink phones and native desktops — synced peer-to-peer over Iroh 1.7.**

*Lytt* (*"listen"* in Norwegian) is the ground-up Iroh rewrite of Ferry under [Atlify Labs](https://atlify.com), replacing USB/ADB transfers with encrypted peer-to-peer library, playlist, playback-position, and content-addressed audio blob sync.

## Architecture

| Component | Stack | Role |
|---|---|---|
| `crates/lytt-proto` | Rust + Postcard | `/atlify/lytt/sync/1` wire types (tracks, playlists, playback cursors, BLAKE3 blob refs) |
| `crates/lytt-store` | Rust + `atlify-sync` + SQLite | Local catalog, playlists, and HLC-merged playback state |
| `crates/lytt-sync` | Rust + `atlify-net` + `atlify-identity` + Iroh 1.7 | Peer-to-peer catalog diff, `atlify1_` QR pairing, and encrypted QUIC sync |
| `crates/lytt-desktop` | Rust + `atlify-gpui` + `atlify-updater` | Native GPUI desktop library manager & player |
| `apps/android` | Kotlin 2.2 + Compose + `com.atlify:eink-ui` | Standalone E-Ink music & podcast player (`com.atlify.lytt`) |

## Build & Test

```bash
mbx test --workspace
cd apps/android && gradle testReleaseUnitTest
```

## License

Apache-2.0 — see [LICENSE](./LICENSE).
