# <picture><source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/atlifylabs/standards/main/assets/logos/lytt-dark.svg"><img src="https://raw.githubusercontent.com/atlifylabs/standards/main/assets/logos/lytt-light.svg" width="40" height="40" align="center" alt=""></picture> Lytt (Listen)

> An offline-first music and podcast player. Browse your library on your phone or computer, stream from a paired device and choose what to download for offline listening.

[atlify.com/lytt](https://atlify.com/lytt) · [Releases](https://github.com/atlifylabs/lytt/releases/latest) · [Relay Status](https://atlify.com/status) · `Apache-2.0`

---

## Install

For Linux x86_64 and Apple Silicon. [Review the installer](https://www.atlify.com/lytt.sh) or [download a release](https://github.com/atlifylabs/lytt/releases/latest).

```bash
curl -fsSL https://www.atlify.com/lytt.sh | bash
```

## Shared library preview

The installer above gets the published release. The screenshots and instructions below use matching development builds of Lytt for desktop and Android.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/library-dark.png">
  <img src="docs/library-light.png" alt="The Music section in Lytt on desktop with separate views for Podcasts, Audiobooks and Playlists. The phone is connected and shares a recording.">
</picture>

[Desktop light](docs/library-light.png) · [Desktop dark](docs/library-dark.png) · [Phone light](docs/phone-light.png) · [Phone dark](docs/phone-dark.png) · [Long press in light mode](docs/actions-light.png) · [Long press in dark mode](docs/actions-dark.png) · [Offline file model](https://github.com/atlifylabs/standards/blob/e3ac42dc1759c2d66cb4f6f025f11a53ed157707/rfcs/RFC-0005-offline-files.md)

### One library, separate downloads

1. **Add something you own.** On your computer choose **Music → Import files**. Lytt copies the audio and leaves the originals untouched. On Android, open Lytt and allow access to audio. Files in Music, Podcasts and Audiobooks can join the shared library. Either player works on its own.
2. **Pair once.** On desktop choose **Settings → Devices → Phone → Pair phone**. On the phone open **Settings → Computer → Scan desktop QR**. Keep both players open for the first refresh. Each can browse what the other has, including tracks it hasn’t downloaded. Pair only with a device you trust.
3. **Play or download.** Play streams a remote track on demand. On your phone, long-press the track or open **Now Playing** and choose **Download for offline** below the controls. On desktop, right-click the track or open **…** and choose **Download for offline**. The bar shows bytes received. Saving an existing track keeps its place in the list. A verified download stays on that device until you choose **Remove download**. Original phone files are separate. Closing a player can make its tracks unavailable until it reconnects.
4. **Discover on desktop.** Expand **Sources** below **Discover** to browse your feeds. Collapse it again to keep the sidebar short. Follow RSS feeds or use yt-dlp for audio you have permission to download. While paired, the phone shows followed podcasts even before download. Tap **Download on computer** on an available episode to bring it into the shared library. Open **Discover → Downloads** for jobs in progress. The sidebar has **Music**, **Artists**, **Podcasts**, **Audiobooks**, **Playlists** and direct links to your playlists. Choose **Offline** in a listening section or the phone’s filter menu to see what’s saved here. Directly paired players share the queue, shuffle, repeat and likes. Playlist files stay local. Automatic phone transfers and playlist file exports are off.

| What you see | What plays |
| --- | --- |
| On this device or Downloaded | The local file, even without a network. |
| Here + phone or Here + Heim | The local file. Another copy is known. |
| From phone or From computer | The paired player over Iroh. Both players need compatible builds. |
| From Heim | An approved backup, even if the original device is asleep. |
| Phone offline, Computer offline or Heim offline | The entry stays visible. Reconnect a source to play it. |

A seek requests the relevant part of the file. The player caches up to eight 512 KiB parts plus decoder buffers. Streaming doesn’t turn on automatic downloads. The catalog uses audio content to recognize the same file on two devices.

On Android, **Settings → Stream on cellular** is off by default. Wi-Fi and Ethernet work without enabling it. A change of network can stop streaming at the next uncached part. The player shows which device you’ll hear and where it gets the audio. On the seek bar, solid ink marks what you’ve played. Gray on desktop or hatching on the phone marks cached audio. Gaps can appear after a seek. The bar estimates time from byte ranges, so variable bitrate files can be less precise. Offline downloads have their own progress bar and file check.

### Desktop controls

The phone and Heim icons at the top left show connection status. Hover for details or select an icon to open its settings. A green dot means the connection is live.

- **Search** in the middle of the title bar or **Ctrl+K** opens the full library. Type words from a title, artist, show, description, filename or playlist. Matching words are highlighted as you type. Use **↑ / ↓** to select a result and **Enter** to play it or open the playlist or show. **Esc** returns to the current page. Straight and curly apostrophes match. Playing a result keeps your manual picks ahead of **Next from Search**.
- **Right-click a track or choose …** to like it, add it to a playlist, **Play next in queue**, **Play last in queue** or manage downloads. Open **Track details** to see the track’s sources. Click an artist’s name for their library page.
- **Set category** changes where a track appears without moving files. Pick Music, Podcasts or Audiobooks for one track or for the artist’s current and future tracks. A track choice takes priority. **Reset** removes a choice.
- **Queue** beside the volume control or **Ctrl+5** opens the right panel. Drag any row, including the current track, to reorder it. You can drop onto the first row. Hold near the top or bottom to scroll. **Next from** separates the rest of the list from your explicit choices. **Clear** keeps the current track and that list. Lytt remembers whether you left the queue open.
- **Space** pauses or resumes playback. Use the ten-second buttons on either side of Play or **← / →** to jump, the double arrows or **Shift+← / →** for 30 seconds, **Ctrl+← / →** to change tracks and **↑ / ↓** to adjust volume. Playback keys leave text entry alone. Press **F1** for all shortcuts.

| Desktop preview | Light | Dark |
| --- | --- | --- |
| Search | [Light](docs/search-light.png) | [Dark](docs/search-dark.png) |
| Track options | [Light](docs/menu-light.png) | [Dark](docs/menu-dark.png) |
| Queue | [Light](docs/queue-light.png) | [Dark](docs/queue-dark.png) |
| Artist | [Light](docs/artist-light.png) | [Dark](docs/artist-dark.png) |
| Categories | [Light](docs/category-light.png) | [Dark](docs/category-dark.png) |
| Heim | [Light](docs/heim-light.png) | [Dark](docs/heim-dark.png) |
| Discover | [Light](docs/discover-light.png) | [Dark](docs/discover-dark.png) |

### Storage on paired players

Open **Settings → Devices** on desktop or **Settings** on the phone. Choose the device whose downloads you want to manage. Each device owns its settings. When both players are connected directly, you can see both sets of choices. To let the other player edit them, enable **Allow computer changes** on the phone or **Allow phone changes** on the computer. Either permission can be turned off locally. Changes require a live connection. Heim does not forward storage commands.

**Download automatically** starts off. While Lytt is open, it can save available tracks up to a limit you choose. The phone starts at 1 GB and counts Lytt downloads. It uses Wi-Fi or Ethernet for automatic downloads. Desktop starts at 4 GB and counts local library files. Choose a decimal MB or GB limit from the menu. Existing limits keep their original byte counts. Lowering a limit keeps existing files. You can still download a track manually. The player switches to a verified local copy without restarting the track.

To free space, open **…** on desktop. Lytt offers the computer or phone when another copy is available. Removing a phone download requires **Allow computer changes**. Removing both downloads requires a confirmed Heim backup. These actions leave original files and the Heim backup in place. Automatic downloads skip removed tracks until you download them again.

**Remove from queue** and **Remove from playlist** keep the audio. For a download with no other known copy, **Delete download…** asks before deleting the file in Lytt’s library. This may be the last copy. Switch away from the current track before deleting it. Imported originals stay in their original folders.

### One player, two remotes

Start on either device. Once the pair is connected and playing, choosing another track on either screen changes what plays on the current speaker. Pause, seek, skip, reorder the queue or switch on shuffle from either screen. To move the sound at the current position, select **Play here** in **Now Playing** on the phone or click the phone status under the track title on desktop.

Fresh plays start music at zero. Podcasts and audiobooks resume where you left off. Heim can keep those positions and audio backups while a device sleeps. Live controls use the direct connection between Lytt players.

See [paired listening](docs/paired-listening.md) for reconnect rules, limits and design references.

| On the phone | Light | Dark |
| --- | --- | --- |
| Streaming from Heim | [Light](docs/heim-stream-light.png) | [Dark](docs/heim-stream-dark.png) |
| Now Playing | [Light](docs/player-light.png) | [Dark](docs/player-dark.png) |
| Shared queue | [Light](docs/phone-queue-light.png) | [Dark](docs/phone-queue-dark.png) |
| Devices | [Light](docs/phone-settings-light.png) | [Dark](docs/phone-settings-dark.png) |
| Heim | [Light](docs/phone-heim-light.png) | [Dark](docs/phone-heim-dark.png) |
| Followed podcast | [Light](docs/available-light.png) | [Dark](docs/available-dark.png) |

## Heim (Home) preview

| Choose in Heim | What it allows |
| --- | --- |
| Lytt progress (`lytt`) | Save where you stopped listening to podcasts and audiobooks. No access to audio files. |
| Lytt audio (`lytt-media`) | Back up, stream and download audio. No access to listening history. |

These permissions are independent. Choose either or both. You can request both at once in Heim for Windows. The phone manages them separately.

### Lytt audio

[Heim](https://github.com/atlifylabs/heim/tree/main/clients) is optional. On Android, open **Settings → Heim → Connect audio** in Lytt and review the request in Heim. On Windows, select **Lytt audio** in **Heim → Connect apps** and approve on Android. Turn on **Audio access** in Lytt under **Settings → Heim** on Android or **Settings → Devices → Heim** on desktop. An approved player can stream existing backups even while the original device sleeps.

Check free space in Heim, then enable **Back up this computer** or **Back up this phone** once per device. Lytt automatically includes local audio, future imports and new downloads with their embedded tags and artwork. The phone shows an estimate and backs up on Wi-Fi or Ethernet. Turning the switch off keeps existing backups. Existing automatic backup preferences are preserved.

The count shows confirmed audio files in the last known Heim catalog. A second count on desktop shows how many local tracks have a confirmed copy. Identical audio can be shared by multiple players. Check Heim itself for disk usage.

Files are limited to 8 GiB each. Old versions and interrupted uploads count against the home’s quota. Removing a local copy leaves Heim’s copy in place. The preview has no storage reclamation. Keep independent backups.

### Listening progress

The phone saves podcast and audiobook progress, including listened status, last playback time and explicit resets. Outside a live handoff, songs start from the beginning. The desktop matches streamed and offline library tracks by audio ID. For files in Music, Podcasts or Audiobooks it also recognizes the same relative path. These progress records exclude audio, file paths, artwork, queues and playlists. Moving a path-only track changes its identity.

Heim is optional and starts off. Use matching development builds and a test profile for the [Atlify Home preview](https://github.com/atlifylabs/heim/tree/5bded9aa0fb352b098383c85baee8fd59f188466#atlify-home-preview). The public release installer above doesn’t include this flow.

Set up your home in [Heim on Android](https://github.com/atlifylabs/heim/blob/5bded9aa0fb352b098383c85baee8fd59f188466/clients/README.md). On this phone, open **Settings → Heim → Connect to Heim** in Lytt and approve its request in Heim. On Windows, open **Heim → Connect apps** and select **Lytt progress**. Check the permissions and verification code in **Heim → Add computer** on Android. You can also request just this app from its Windows settings. Either side can join first.

Enable sync separately on each side. Manage access and save a recovery kit in Heim on Android. Windows Heim can check storage and revoke other approvals. Both managers can close between changes. Keep separate backups.

Lytt checks when it opens and shortly after playback changes. The direct connection to the computer can stay off. If the phone is offline or the app stops before uploading, the next check can still publish the saved position. The desktop needs a matching audio ID or relative track path in its own library. Use **Sync now** before leaving the network if necessary.

### Older v1 nodes

Import the same private file in **Settings → Heim → Import setup file** on both devices, authorize the two displayed IDs individually on your home, then enable sync. Pause keeps pending changes on this device. A successful upload confirms storage on Heim. Another device still needs to check in.

Create a separate setup file for each app on a trusted computer with the [SDK preview](https://github.com/atlifylabs/sdk/pull/3). Supply a fresh pairing ticket from a verified test home and a direct UDP address reachable by both clients.

```sh
umask 077
atlify-heim invite --app lytt --address "$HEIM_ADDRESS" --out lytt.heim < ticket
```

Treat the file as a key. Transfer it privately and remove it after import. Keep copies of membership off the server. This preview has no automatic key rotation or history pruning.

Run the two-client test with `HEIM_TEST_BIN="$(command -v heim)" mbx test --locked -p lytt-sync --lib paired_apps_resume_through_home -- --ignored`. It uses a temporary local home.

## Architecture

| Component | Stack | Responsibility |
|---|---|---|
| `crates/lytt-proto` | Rust + Postcard | `/atlify/lytt/sync/1` wire protocol (tracks, playlists, Up-Next queue, playback handoff, BLAKE3 blob refs) |
| `crates/lytt-store` | Rust + `atlify-sync` + SQLite | Local catalog, playlists, Up-Next queue and playback state |
| `crates/lytt-sync` | Rust + `atlify-net` + `atlify-identity` | Paged paired catalogs, range reads, Android offline storage, `atlify1_` QR pairing, and encrypted QUIC sync |
| `crates/lytt-desktop` | Rust + `gpui-kit` + `atlify-updater` | Native GPUI library, Rodio player, local queue, playlists, discovery, Iroh range reads and independently approved audio backup |
| `apps/android` | Kotlin 2.2 + Compose + `com.atlify:eink-ui` | Standalone player with streaming and independent offline downloads (`com.atlify.lytt`) |

## Direct-only sync

In direct-only mode, Lytt uses local mDNS and cached direct addresses to reach paired
devices. It disables Iroh relays and public address publishing and lookup, including
relay hints from pairing tickets. This setting applies to device sync. Feed refreshes,
media downloads and update checks have their own network requests.

## Quickstart

Linux desktop builds need the GPUI development libraries, including XKB for X11 and ALSA for playback (`libxkbcommon-x11-dev` and `libasound2-dev` on Ubuntu). Both X11 and Wayland are supported.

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

Set `LYTT_DATA_DIR` to a temporary directory to keep experiments separate from your library. This disables automatic ADB discovery for the temporary profile. Set `LYTT_ADB` to a specific executable or `LYTT_REAL_PHONE=1` to enable discovery for that profile. Existing `FERRY_*` settings remain supported for older profiles. An invalid explicit ADB path disables USB discovery.

## Technical Notes

- **Resume** uses a newer phone checkpoint if available. Desktop progress stays on this computer.
- **Device builds** require the Android Rust targets and NDK 27.1.12297006. Run `boltffi pack android --release` from `crates/lytt-ffi` to include native libraries before assembling an APK.
- **Audio round trip** runs against a temporary scoped daemon with `HEIM_TEST_BIN="$(command -v heim)" mbx test --locked -p lytt-desktop import_backup_stream_keep_and_reopen_offline -- --ignored`.
- **Downloads** are on GitHub Releases with `SHA256SUMS.txt`. Version 0.1.0 has no signed self-update manifest. Install the first signed build manually. In later desktop builds, choose **Settings → About → Check for updates**. Lytt verifies both the manifest and the installer using [its public key](release/minisign.pub) and checks the version before installation. Checks run on request. Debug builds and builds without `self-update` link to the releases page.
- **Local SDK linking:** Run `../standards/scripts/link-local.sh on` to develop against a sibling `../sdk` checkout (`off` before committing).

## License

Apache-2.0. See [LICENSE](./LICENSE).
