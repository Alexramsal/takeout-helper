#!/usr/bin/env bash
set -eu
root=$(cd -- "$(dirname -- "$0")/.." && pwd)
appdir=$(mktemp -d "${TMPDIR:-/tmp}/takeout-launcher.XXXXXX")
trap 'rm -rf -- "$appdir"' EXIT
export HOME="$appdir/home" XDG_DATA_HOME="$appdir/data" LC_ALL=C
export APPIMAGE="$appdir/Takeout 100%= \$local.AppImage" PROBE="$appdir/started"
mkdir -p "$HOME" "$appdir/usr/bin"
cp "$root/icons/icon.png" "$appdir/org.takeouthelper.desktop.png"
printf '#!/bin/sh\nprintf "%%s\\n" "$1" > "$PROBE"\n' > "$appdir/usr/bin/Takeout-Helper"
chmod +x "$appdir/usr/bin/Takeout-Helper"
# A launch through the desktop entry must round-trip spaces, percent and dollar signs.
printf '#!/bin/sh\nprintf "launched\\n" > "$PROBE"\n' > "$APPIMAGE"
chmod +x "$APPIMAGE"
cp "$root/appimage/AppRun" "$appdir/AppRun"
entry="$XDG_DATA_HOME/applications/org.takeouthelper.desktop.desktop"
/bin/bash "$appdir/AppRun" --probe
[[ $(cat "$PROBE") == --probe ]]
desktop-file-validate "$entry"
cmp "$root/icons/icon.png" "$XDG_DATA_HOME/icons/hicolor/256x256/apps/org.takeouthelper.desktop.png"
grep -Fx 'StartupWMClass=Org.takeouthelper.desktop' "$entry"
rm "$PROBE"
gio launch "$entry"
for _ in {1..30}; do [[ -s "$PROBE" ]] && break; sleep .1; done
[[ $(cat "$PROBE") == launched ]]
printf 'Existing launcher\n' > "$entry"
/bin/bash "$appdir/AppRun" --probe
[[ $(cat "$entry") == 'Existing launcher' ]]
printf 'AppImage launcher registration, launch and no-overwrite checks passed\n'
