# AGENTS.md — `atlifylabs/lytt`

Inherits global rules from [`../standards/AGENTS.md`](../standards/AGENTS.md) and visual tokens from [`../standards/DESIGN.md`](../standards/DESIGN.md).

## Build & Test
- Rust workspace: `cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`.
- Android app: `cd apps/android && gradle testReleaseUnitTest assembleRelease` (requires sibling `../android` checkout for Gradle composite build).

## Repo Invariants
- Android package ID is `com.atlify.lytt` (installs side-by-side with legacy `com.kongeskog.ferry`).
- `MainActivity` must declare `Theme.Material.Light.NoActionBar`, `launchMode="singleTask"`, scrollable home content, and `onNewIntent` dark-mode override handling (`--ez dark true|false`).
- Desktop app (`lytt-desktop`) is a full listening client with Iroh playback queue, playlist, and position sync, not a link sender.
