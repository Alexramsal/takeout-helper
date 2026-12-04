# Build and verify desktop releases

Users download the package for their operating system. They do not need Rust, Node.js, or the source repository.

## Download

| Platform | Download | Runtime and trust |
| --- | --- | --- |
| Ubuntu x64 | `Takeout-Helper-Ubuntu-x64.AppImage` | Uses compatible WebKitGTK 4.1 and FUSE on the host. Mark executable once if needed. |
| Windows x64 | `Takeout-Helper-Windows-x64.exe` | Uses the system Microsoft Edge WebView2 Runtime. An unsigned build may trigger SmartScreen. |
| macOS Intel and Apple Silicon | `Takeout-Helper-macOS-universal.zip` | Extract and open `Takeout Helper.app`. The ad-hoc signature is not Developer ID signing or notarization; Gatekeeper can block downloaded builds. |

## Verify downloads

GitHub automatically scans release files for malware. After download, verify integrity with:

```bash
# Linux/macOS
sha256sum -c Takeout-Helper-Ubuntu-x64.AppImage.sha256
shasum -a 256 -c Takeout-Helper-Windows-x64.exe.sha256
shasum -a 256 -c Takeout-Helper-macOS-universal.zip.sha256

# Windows PowerShell
Get-FileHash Takeout-Helper-Windows-x64.exe -Algorithm SHA256
```

Or verify with GPG signatures (when provided):

```bash
gpg --verify Takeout-Helper-Ubuntu-x64.AppImage.asc Takeout-Helper-Ubuntu-x64.AppImage
```

## Build candidates

Run **Desktop release candidates** on GitHub Actions for the intended public source revision. It builds and uploads Ubuntu, macOS, and Windows candidates without creating a release. The Ubuntu job downloads the AppImage from `v0.1.0-beta.2` and checks its pinned SHA-256 before executing it to read the runtime offset. The new package reuses only the runtime bytes, not the previous application's payload. The macOS package verifies both architectures and its local ad-hoc signature.

On an Ubuntu x64 build host with Rust 1.97, Tauri build prerequisites, `squashfs-tools`, and `desktop-file-utils` installed:

```bash
cargo test --locked --manifest-path desktop/Cargo.toml
cargo build --release --locked --manifest-path desktop/Cargo.toml
bash desktop/tests/appimage-launcher.sh
mkdir -p dist
bash desktop/appimage/package.sh "$TRUSTED_APPIMAGE" \
  desktop/target/release/takeout-helper-desktop dist/Takeout-Helper-Ubuntu-x64.AppImage
(cd dist && sha256sum Takeout-Helper-Ubuntu-x64.AppImage > Takeout-Helper-Ubuntu-x64.AppImage.sha256)
```

`TRUSTED_APPIMAGE` must be a verified, executable x86-64 type-2 AppImage. The packaging script executes it to identify its runtime offset and reuses only the runtime bytes, not its application payload. Use an owned, previously verified local artifact.

## Next beta: desktop actions at 1000 × 760

Release note: The primary actions for preparing a Takeout and reviewing the export plan stay visible at the bottom of the window while you scroll. Text size is unchanged.

The native CI workflow exercises this layout in WebKitGTK on Ubuntu. To run the same check locally with GTK 3, PyGObject, WebKitGTK 4.1 introspection, and a display:

```bash
/usr/bin/python3 desktop/tests/layout.py
```

Once native CI is green, run **Desktop release candidates** on the exact commit intended for publication. Keep the release in draft until the three candidate packages and their checksums pass the checks below. Do not reuse the previous beta's packages or replace its tag.

## Publish only after verification

- Build from the same public source snapshot on all platforms. Do not copy private Git history, local logs, account paths, or unreviewed files into the public repository.
- Check SHA-256 and launch each downloaded candidate on its target platform. With synthetic media, run a ZIP import, review the plan, and verify an export. On Ubuntu, also check the launcher icon in GNOME's menu and dock. Record observed results in the release notes.
- For a frictionless public release, sign Windows builds and use Developer ID signing and notarization on macOS. If distributing a test release without those, disclose the warnings and possible launch blocks prominently.
- Upload the verified artifacts and SHA-256 files to a draft in the separate public repository. After publication is confirmed, replace the initial-beta link in the README with the latest release link and note supported platforms.
