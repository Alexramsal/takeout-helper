#!/usr/bin/env bash
set -euo pipefail

if [[ $# != 3 ]]; then
    printf 'Usage: bash %s BASE.AppImage DESKTOP_BINARY OUTPUT.AppImage\n' "$0" >&2
    exit 2
fi
root=$(cd -- "$(dirname -- "$0")/.." && pwd)
base=$(realpath -- "$1")
binary=$(realpath -- "$2")
output=$(realpath -m -- "$3")
[[ -x $base && -x $binary && ! -e $output && ! -L $output ]]
work=$(mktemp -d -- "$(dirname -- "$output")/.takeout-package.XXXXXX")
trap 'rm -rf -- "$work"' EXIT
id=org.takeouthelper.desktop

offset=$("$base" --appimage-offset)
[[ $offset =~ ^[0-9]+$ && $offset -gt 0 ]]
mkdir -p "$work/AppDir/usr/bin"
install -m 755 "$binary" "$work/AppDir/usr/bin/Takeout-Helper"
install -m 755 "$root/appimage/AppRun" "$work/AppDir/AppRun"
install -m 644 "$root/icons/icon.png" "$work/AppDir/$id.png"
ln -s -- "$id.png" "$work/AppDir/.DirIcon"
cat > "$work/AppDir/$id.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Takeout Helper
Exec=Takeout-Helper
Icon=$id
StartupWMClass=Org.takeouthelper.desktop
Categories=Graphics;
Terminal=false
EOF
desktop-file-validate "$work/AppDir/$id.desktop"
mksquashfs "$work/AppDir" "$work/payload" -noappend -all-root -comp gzip -processors 2 -no-progress >/dev/null
head -c "$offset" -- "$base" > "$work/package"
cat "$work/payload" >> "$work/package"
chmod +x "$work/package"
(cd "$work"; ./package --appimage-extract >/dev/null)
cmp "$binary" "$work/squashfs-root/usr/bin/Takeout-Helper"
cmp "$root/icons/icon.png" "$work/squashfs-root/.DirIcon"
cmp "$root/appimage/AppRun" "$work/squashfs-root/AppRun"
ln -- "$work/package" "$output"
