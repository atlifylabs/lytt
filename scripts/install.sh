#!/usr/bin/env bash
# Build the optimised Lytt desktop app, install to %LOCALAPPDATA%\Programs\Lytt,
# and add a "Lytt" entry to the Windows Start menu.
set -euo pipefail
cd "$(dirname "$0")/.."

scripts/dev.sh release no-run

EXE_WIN="$(wslpath -w "$(scripts/win-dir.sh)/lytt.exe")"
cd /mnt/c
powershell.exe -NoProfile -Command "
  \$link = Join-Path ([Environment]::GetFolderPath('Programs')) 'Lytt.lnk'
  \$shortcut = (New-Object -ComObject WScript.Shell).CreateShortcut(\$link)
  \$shortcut.TargetPath = '$EXE_WIN'
  \$shortcut.WorkingDirectory = Split-Path '$EXE_WIN'
  \$shortcut.Description = 'Music, podcasts, and synced audio for desktop and Mudita Kompakt'
  \$shortcut.Save()
  Write-Output \"Start menu shortcut: \$link\"
" | tr -d '\r'
