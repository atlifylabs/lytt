# <picture><source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/atlifylabs/standards/main/assets/logos/lytt-dark.svg"><img src="https://raw.githubusercontent.com/atlifylabs/standards/main/assets/logos/lytt-light.svg" width="40" height="40" align="center" alt=""></picture> Lytt

> **Listen** (*lytt*) · Cross-device offline-first music and podcast player for native desktops, E-Ink phones, and Android with synced queues, playlists, and playback handoff over Iroh 1.7.

[atlify.com/lytt](https://atlify.com/lytt) · [Releases](https://github.com/atlifylabs/lytt/releases/latest) · [Relay Status](https://atlify.com/status) · `Apache-2.0`

---

## Install

For Linux x86_64 and Apple Silicon. [Review the installer](https://www.atlify.com/lytt.sh) or [download a release](https://github.com/atlifylabs/lytt/releases/latest).

```bash
curl -fsSL https://www.atlify.com/lytt.sh | bash
```

## Architecture

| Component | Stack | Responsibility |
|---|---|---|
| `crates/lytt-proto` | Rust + Postcard | `/atlify/lytt/sync/1` wire protocol (tracks, playlists, Up-Next queue, playback handoff, BLAKE3 blob refs) |
| `crates/lytt-store` | Rust + `atlify-sync` + SQLite | Local catalog, synced playlists, Up-Next queue, and LWW cross-device playback handoff |
| `crates/lytt-sync` | Rust + `atlify-net` + `atlify-identity` | Peer-to-peer catalog diff, `atlify1_` QR pairing, and encrypted QUIC sync |
| `crates/lytt-desktop` | Rust + `gpui-kit` + `atlify-updater` | Native GPUI desktop listening player with transport bar and synced queue drawer |
| `apps/android` | Kotlin 2.2 + Compose + `com.atlify:eink-ui` | Standalone E-Ink and Android audio player (`com.atlify.lytt`) |

## Direct-only sync

In direct-only mode, Lytt uses local mDNS and cached direct addresses to reach paired
devices. It disables Iroh relays and public address publishing and lookup, including
relay hints from pairing tickets. This setting applies to device sync. Feed refreshes,
media downloads and update checks have their own network requests.

## Quickstart

For Android, check out [atlifylabs/android](https://github.com/atlifylabs/android) alongside `lytt` locally and in CI. Use JDK 17, Android platform 35, build tools 34.0.0 and `boltffi_cli` 0.32.1.

```bash
# Rust workspace tests and lint
mbx test --workspace
mbx clippy --workspace --all-targets -- -D warnings

# Run desktop player
mbx run -p lytt-desktop

# Generate Kotlin bindings before Gradle runs in a clean checkout
(cd crates/lytt-ffi && boltffi generate kotlin)
(cd apps/android && gradle testReleaseUnitTest)
```

## Testing with an isolated library

Set `LYTT_DATA_DIR` to a temporary directory to keep experiments separate from your library. This disables automatic ADB discovery for the temporary profile. Set `LYTT_ADB` to a specific executable or `LYTT_REAL_PHONE=1` to enable discovery for that profile. Existing `FERRY_*` settings remain supported for older profiles. An invalid explicit ADB path leaves device transfer disabled.

## Technical Notes

- **Cross-device continuity:** Pause a track or podcast at your desk and resume at the exact timestamp on your Kompakt or Android phone.
- **Device builds** require the Android Rust targets and NDK 27.1.12297006. Run `boltffi pack android --release` from `crates/lytt-ffi` to include native libraries before assembling an APK.
- **Sync scope** covers paired Lytt peers. [Heim](https://github.com/atlifylabs/heim) uses a separate replica protocol and cannot currently serve the Lytt queue or audio library.
- **Downloads** are on GitHub Releases with `SHA256SUMS.txt`. Version 0.1.0 has no signed self-update manifest. Install the first signed build manually. In later desktop builds, choose **Settings → About → Check for updates**. Lytt verifies both the manifest and the installer using [its public key](release/minisign.pub) and checks the version before installation. Checks run on request. Debug builds and builds without `self-update` link to the releases page.
- **Local SDK linking:** Run `../standards/scripts/link-local.sh on` to develop against a sibling `../sdk` checkout (`off` before committing).

## License

Apache-2.0. See [LICENSE](./LICENSE).
