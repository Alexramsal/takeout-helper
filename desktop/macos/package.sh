#!/usr/bin/env bash
set -euo pipefail

cd -- "$(dirname -- "$0")/../.."
arm=aarch64-apple-darwin
intel=x86_64-apple-darwin
export CARGO_TARGET_DIR="$PWD/desktop/target"
for target in "$arm" "$intel"; do
    cargo build --release --locked --manifest-path desktop/Cargo.toml --target "$target"
done

work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
app="$work/Takeout Helper.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$work/Icon.iconset" dist
exe="$app/Contents/MacOS/Takeout Helper"
lipo -create "$CARGO_TARGET_DIR/$arm/release/takeout-helper-desktop" \
    "$CARGO_TARGET_DIR/$intel/release/takeout-helper-desktop" -output "$exe"
lipo -verify_arch arm64 x86_64 "$exe"
for size in 16 32 128 256 512; do
    sips -z "$size" "$size" desktop/icons/icon.png --out "$work/Icon.iconset/icon_${size}x${size}.png" >/dev/null
    double=$((size * 2))
    sips -z "$double" "$double" desktop/icons/icon.png --out "$work/Icon.iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$work/Icon.iconset" -o "$app/Contents/Resources/Icon.icns"
version=$(sed -n 's/^version = "\([0-9][0-9.]*\)"$/\1/p' desktop/Cargo.toml)
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
cat > "$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
    <key>CFBundleExecutable</key><string>Takeout Helper</string>
    <key>CFBundleIdentifier</key><string>org.takeouthelper.desktop</string>
    <key>CFBundleIconFile</key><string>Icon</string>
    <key>CFBundleName</key><string>Takeout Helper</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>$version</string>
    <key>CFBundleVersion</key><string>$version</string>
    <key>NSHighResolutionCapable</key><true/>
</dict></plist>
EOF
plutil -lint "$app/Contents/Info.plist"
codesign --force --sign - "$app"
codesign --verify --strict "$app"
asset=Takeout-Helper-macOS-universal.zip
ditto -c -k --keepParent "$app" "$work/$asset"
cp "$work/$asset" "dist/$asset"
(cd dist; shasum -a 256 "$asset" > "$asset.sha256")
