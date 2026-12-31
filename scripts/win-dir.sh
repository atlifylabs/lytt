#!/usr/bin/env bash
# Print the Windows per-user install folder for Lytt as a WSL path.
set -euo pipefail
LOCALAPPDATA_WIN="$(cd /mnt/c && cmd.exe /c "echo %LOCALAPPDATA%" 2>/dev/null | tr -d '\r\n')"
printf '%s/Programs/Lytt\n' "$(wslpath -u "$LOCALAPPDATA_WIN")"
