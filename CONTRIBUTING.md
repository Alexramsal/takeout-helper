# Contributing to Takeout Helper

Start with a small, reproducible change. Use synthetic photos and metadata in reports, screenshots, and tests. Do not upload personal archives, paths, or export manifests.

## Project layout

- `src/`: Rust planning, copying, verification, and CLI.
- `desktop/src/`: Tauri commands, native dialogs, and multipart ZIP import.
- `desktop/ui/`: HTML, CSS, and JavaScript. No frontend build step.
- `tests/` and `desktop/tests/`: CLI and desktop regression coverage.

## Run the checks

Use Rust 1.97 and Node.js. Install the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) for your platform, then from the repository root run:

```sh
cargo test --locked
cargo test --locked --manifest-path desktop/Cargo.toml
node desktop/tests/ui.cjs
node desktop/tests/zip-ui.cjs
```

The core and desktop crates have separate lockfiles. After fetching dependencies, add `--offline` to the Cargo commands to check without network access.

For user-visible changes, add a regression test when possible. Keep fixes focused and describe how you verified them. Headless checks do not replace native dialog, focus, and accessibility testing; see the [beta checklist](docs/beta-testing.md).

## Package a release

See the [desktop release guide](docs/releases.md) for native builds, checksums, and publication checks.

## Report an issue

Include the version or commit, operating system and architecture, source mode (ZIP or extracted folder), and exact steps. Include expected and actual behavior and whether the destination stayed unchanged. Use a minimal synthetic reproduction whenever possible. Do not post credentials, private paths, or personal media.
