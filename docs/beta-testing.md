# Takeout Helper 0.1.0 beta testing

This beta introduces an English desktop workflow for multipart Google Photos Takeout ZIPs. It lists selected parts and estimated extraction space, extracts to a local working folder, and opens a dual-pane library preview. The extracted-folder route and explicit confirmation before export remain available.

**Verified on Linux:** Native Tauri, keyboard-only selection of two synthetic ZIPs, photo/sidecar pairing across parts, empty destination after declining the dialog, then a successful SHA-256 verification after accepting. Both source ZIP hashes remained unchanged. The extracted-folder route and visible keyboard focus were checked natively; reduced motion was checked separately in WebKitGTK.

**Not verified on Windows or macOS:** The following checks are open on both platforms. Report OS version, architecture, WebView version if available, and the exact build tested. Use disposable fixtures and a fresh destination.

| Test | Expected outcome |
| --- | --- |
| Launch a release build | Window opens using WebView2 on Windows or the system WebKit on macOS. Record any runtime prerequisite or launch error. |
| Select two ZIPs using only the keyboard | Native picker accepts both parts; focus remains visible. Preflight separates working space from library space. |
| Extract and review | A photo and its JSON in separate parts pair correctly; the library stays empty until confirmation. Try cancellation and an unreadable ZIP. |
| Decline, then accept the native dialog | Declining writes nothing. Accepting copies and verifies; both source ZIP hashes stay unchanged. |
| Use an already extracted folder | The original workflow still reaches the preview and verified result. |
| Test narrow windows and accessibility | No horizontal overflow; keyboard focus is visible; reduced motion is respected. Check announcements with Narrator or VoiceOver. |
| Validate distribution | Check launch, signing and OS prompts when an installer is available. Do not bypass system security checks. |

## Known limitations

- Windows and macOS binaries and installers are not certified by these checks. No code signing or notarization is provided.
- ZIP parts must fit in the local working location as well as the final library destination. Estimated media size is not a storage guarantee.
- ZIP import does not resume across application restarts. A numbering gap is only a warning; missing parts cannot always be detected.
- Use a backup of your Takeout and a separate destination. Keep the originals even after successful verification.

## Draft GitHub prerelease

- **Title:** Takeout Helper 0.1.0 Beta 1
- **Proposed tag:** `v0.1.0-beta.1`
- **Release type:** Prerelease, not latest stable.
- **Suggested repository description:** Offline Google Photos Takeout organizer. Import ZIPs, preview by date or album, and verify your photo library with SHA-256.
- **Artifacts:** Publish only platform builds that have actually been produced and smoke-tested. Attach `SHA256SUMS` with the artifacts. Do not label untested builds as supported or publish debug binaries as release artifacts.
