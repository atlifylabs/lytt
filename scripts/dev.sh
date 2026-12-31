#!/usr/bin/env bash
# Cross-compile Lytt Desktop for Windows from WSL2 via cargo xwin, copy to Windows, and optionally launch.
#   scripts/dev.sh [debug|release] [run|no-run]
set -euo pipefail
cd "$(dirname "$0")/.."

PROFILE="${1:-debug}"
RUN="${2:-run}"
TARGET=x86_64-pc-windows-msvc

export PATH="/usr/lib/llvm-18/bin:$HOME/.local/bin:$HOME/.cargo/bin:$PATH"
export RUSTFLAGS="--remap-path-prefix=$HOME=/build"
export CFLAGS="-ffile-prefix-map=$HOME=/build"
export CXXFLAGS="-ffile-prefix-map=$HOME=/build"

if [ "$PROFILE" = release ]; then
  cargo xwin build --release --target "$TARGET" -p lytt-desktop
else
  cargo xwin build --target "$TARGET" -p lytt-desktop
fi

DEST="$(scripts/win-dir.sh)"
mkdir -p "$DEST"

taskkill.exe /IM lytt.exe /F >/dev/null 2>&1 || true
sleep 0.3
cp "target/$TARGET/$PROFILE/lytt-desktop.exe" "$DEST/lytt.exe"
echo "Installed to $DEST/lytt.exe"

if [ "$RUN" = run ]; then
  cd "$DEST"
  exec ./lytt.exe
fi
