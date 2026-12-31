# Lytt

> **Listen** (*lytt*) · Cross-device offline-first music and podcast player for native desktops, E-Ink phones, and Android with synced queues, playlists, and playback handoff over Iroh 1.7.

[atlify.com/lytt](https://atlify.com/lytt) · [Releases](https://github.com/atlifylabs/lytt/releases/latest) · [Relay Status](https://atlify.com/status) · `Apache-2.0`

---

## Architecture

| Component | Stack | Responsibility |
|---|---|---|
| `crates/lytt-proto` | Rust + Postcard | `/atlify/lytt/sync/1` wire protocol (tracks, playlists, Up-Next queue, playback handoff, BLAKE3 blob refs) |
| `crates/lytt-store` | Rust + `atlify-sync` + SQLite | Local catalog, synced playlists, Up-Next queue, and LWW cross-device playback handoff |
| `crates/lytt-sync` | Rust + `atlify-net` + `atlify-identity` | Peer-to-peer catalog diff, `atlify1_` QR pairing, and encrypted QUIC sync |
| `crates/lytt-desktop` | Rust + `atlify-gpui` + `atlify-updater` | Native GPUI desktop listening player with transport bar and synced queue drawer |
| `apps/android` | Kotlin 2.2 + Compose + `com.atlify:eink-ui` | Standalone E-Ink and Android audio player (`com.atlify.lytt`) |

## Quickstart

```bash
# Rust workspace tests and lint
mbx test --workspace
mbx clippy --workspace --all-targets -- -D warnings

# Run desktop player
mbx run -p lytt-desktop

# Android unit tests (auto-links sibling ../android composite build when CI is unset)
(cd apps/android && gradle testReleaseUnitTest)
```

## Technical Notes

- **Cross-device continuity:** Pause a track or podcast at your desk and resume at the exact timestamp on your Kompakt or Android phone.
- **Optional home node:** Pair with [Heim](https://github.com/atlifylabs/heim) so audio blobs and queue updates replicate even while your laptop sleeps.
- **Local SDK linking:** Run `../standards/scripts/link-local.sh on` to develop against a sibling `../sdk` checkout (`off` before committing).

## License

Apache-2.0. See [LICENSE](./LICENSE).
