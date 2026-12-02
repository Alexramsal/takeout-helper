# Desktop ZIP import and interface
Branch: `feature/takeout-helper-core` · Baseline: `5614d4d` · Delivery: stacked-to-main, local only
Checks: locked offline Rust suites, desktop Node fixture, rendered interface checks

## Specs

- S1: “Implement the new English-language Takeout Helper desktop interface based on the approved Pencil designs.”
- S2: “Let users select multiple Google Photos Takeout ZIP files, review the selected parts and estimated extraction space, and extract them into a local working folder before opening the existing library preview. Keep the existing extracted-folder workflow available.”
- S3: “Carry the new design through Prepare, Review, and Export: show analysis and extraction states, a dual-pane library preview with layout and space estimates, separate copying and SHA-256 verification phases, and clear success and error states.”
- S4: “Preserve keyboard access, visible focus, and reduced-motion support. Keep the original ZIPs and source files unchanged, and require separate native confirmation before writing to the final library.”

## Tasks

- [x] T1 S1/S3/S4: Restyle existing folder workflow and cover phase rendering; inline; `dde7a82`.
- [x] T2 S2/S4: Safe multipart ZIP inspection/extraction, desktop integration and regression tests; inline; RED L2, GREEN L3, independent check L6; `c679e07`. Risk: items 2 and 5 (untrusted filesystem paths, desktop dependency).
- [x] T3 S1–S4: Integrate ZIP screens and verify the full desktop flow; inline; RED L2, GREEN L3–L4, independent check L6; `c679e07`. Native Windows and macOS checks deferred.

## Log

L1: Implement the new English-language Takeout Helper desktop interface based on the approved Pencil designs. Let users select multiple Google Photos Takeout ZIP files, review the selected parts and estimated extraction space, and extract them into a local working folder before opening the existing library preview. Keep the existing extracted-folder workflow available.

Carry the new design through Prepare, Review, and Export: show analysis and extraction states, a dual-pane library preview with layout and space estimates, separate copying and SHA-256 verification phases, and clear success and error states. Preserve keyboard access, visible focus, and reduced-motion support. Keep the original ZIPs and source files unchanged, and require separate native confirmation before writing to the final library.

L2: T1 RED: Node fixture rejected missing workflow markup. GREEN: `node desktop/tests/ui.cjs` passed. Chrome checked 320 and 880 CSS px, one/two review columns, no horizontal overflow, keyboard focus, and reduced-motion override. `git diff --check` passed. RDD is globally off. T2 RED: ZIP regression fixtures failed to compile because `ArchiveSet` did not exist. T3 RED: the ZIP UI fixture rejected missing archive picker markup.

L3: Candidate checks passed locally: 18 desktop Rust tests and 33 core Rust tests (`--locked --offline`), both Node UI fixtures, and Chrome layout checks at 320 and 880 CSS px. Multipart fixture exercises DEFLATE, photo/sidecar pairing across parts, unchanged original ZIPs, empty destination after declining export, and SHA-256 verification after accepting. Independent verification pending (session `ses_dc9222f45ffe1F6Hv4qgLq7ZYQ`). No publishing; Pencil artifacts left untouched.

L4: Native Linux Tauri goal verified with `cargo-1.97 build --locked --offline --manifest-path desktop/Cargo.toml` (Rust 1.97). In an isolated X11 window, keyboard-only navigation selected both synthetic ZIPs via the native chooser. Preflight listed both parts (216 and 245 bytes; 69 bytes estimated for extraction). The scratch working folder contained `IMG.jpg` and its JSON sidecar. The dual-pane preview showed 1 photo, 1 JSON sidecar, 0 analysis errors, January 2020, and a 24-byte destination estimate. The destination was empty after preview and after Escape dismissed native `Confirm export`; the UI said `Export declined. No files were written.` Accepting via the dialog's Yes mnemonic produced `Library verified`: copied 1, reused 0, verified 1. A separate CLI `verify` reported `ok: 1`, with `changed`, `missing`, `pending`, and `unreadable` all zero. The photo matched the fixture byte for byte and by SHA-256 (`e931e1143316f1668b90dcee56edc00baafd14d30541a67ba6719361b7057e94`); both ZIPs passed `sha256sum -c`. Keyboard selection of `Use extracted folder` also reached preview with identical inventory. A Tauri screenshot after tabbing showed the amber focus outline. A separate WebKitGTK probe with the same UI assets reported `true:none` (reduced motion, no animation) with GTK animations disabled and `false:sweep` with them enabled. This does not claim Windows/macOS GUI or screen reader proof. Independent verifier produced no verdict before restart. No publishing.

L5: User: “continua entonces windows y mac no se pueden probar aún”. Native Windows and macOS checks are deferred; Linux evidence stands. Independent local verification relaunched as `ses_dc8b459d2ffeHthzcGHltGG5jE`, with a source-only scratch copy to exclude build outputs.

L6: Independent verifier met S1–S4 for local scope. Both candidate Node fixtures and baseline folder-workflow fixture passed. The isolated desktop Rust suite passed 18 tests with `--locked --offline` after pointing `CARGO_HOME` at the existing cache. No candidate-caused blocker reproduced. The parent reran `node desktop/tests/zip-ui.cjs` and `git diff --check`; both passed. Verifier scratch removed. Windows and macOS native GUI remain deferred. The accumulated feature exceeds the advisory 400 authored lines (generated lockfile excluded); the remaining commit waits for the `ask-on-risk` chain choice, with no push or PR authorized.

L7: User chose stacked-to-main. Local review boundaries: `5614d4d..dde7a82` (folder redesign, 170 changed lines) and `dde7a82..c679e07` (complete multipart ZIP workflow, 492 authored changed lines plus 120 generated lockfile lines). The ZIP slice keeps the extractor, desktop integration, tests, and docs together; splitting it would leave an incomplete workflow or separate its tests. Recommend a size exception if published later. RDD was globally off; no native review started. No push or PR.
