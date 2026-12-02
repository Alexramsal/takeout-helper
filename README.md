# Takeout Helper

Takeout Helper organizes Google Photos Takeout into a local photo library. Use the desktop app to import one or more ZIP files, or use the Rust CLI with an extracted folder. Preview your library before copying, organize by capture date or album, and verify exported files with SHA-256.

No account, cloud service, or telemetry. The app does not modify the source ZIPs or media, and it does not overwrite existing destination files. A separate confirmation starts desktop export.

## Beta status

| Platform | Evidence |
| --- | --- |
| Linux | Native Tauri workflow verified with keyboard-only ZIP selection, preview, export confirmation, and SHA-256 verification. |
| macOS | Native desktop workflow and distribution not yet verified for this beta. |
| Windows | Native desktop workflow and distribution not yet verified for this beta. |

Older CI runs built and tested earlier revisions on all three platforms. They do not establish native GUI or packaging support for this beta. See [beta testing](docs/beta-testing.md) for what to test. No signed installer is provided.

## Quick start

1. Open Takeout Helper and choose the ZIP parts or an already extracted folder.
2. Select a separate library destination. For ZIPs, review the parts and available working space before starting extraction.
3. Review the date and album layout, then confirm **Copy and verify**. Keep the originals and review the result before relying on the new library.

To build locally, see [desktop setup](#desktop-planner-tauri-2). To contribute, see [CONTRIBUTING.md](CONTRIBUTING.md). Licensed under [Apache 2.0](LICENSE).

## Read-only plan

Point `plan` at an extracted Takeout folder. It inventories supported photo and video filenames, matches adjacent `<file>.json` or `<file>.supplemental-metadata.json` sidecars, and groups byte-identical media by SHA-256. `media_bytes` is the total before deduplication. For a matching sidecar, the report reads `photoTakenTime.timestamp` as Unix seconds. Missing, unreadable, oversized and invalid data produce a `null` timestamp and an explanatory `capture_status`. Other date sources can supply a fallback.

Each `proposed_destination` is relative to the selected output directory. With a resolved capture timestamp, the format is `YYYY/MM/YYYY-MM-DD_HH-MM-SS_<filename>` in UTC. Otherwise it is `date-unknown/<filename>`. `proposed_album_destination` previews `Albums/<album>/<filename>` from the first folder under `Google Photos/` (or under the selected folder if it is already the photos root). Loose files and recognized annual buckets (`Photos from YYYY`, `Fotos de YYYY`, `YYYY`) have no album destination.

`plan` chooses the first valid date: Takeout JSON, embedded EXIF `DateTimeOriginal`, standard JPEG XMP (`exif:DateTimeOriginal` or `xmp:CreateDate`), filename, then file modification time. EXIF is read from JPEG or TIFF headers; metadata reads are bounded to the first MiB. Filename dates use `YYYYMMDD_HHMMSS` or `YYYYMMDD-HHMMSS`, optionally preceded by `IMG_`, `VID_`, `PXL_`, or `DSC_`. Dates without a timezone are treated as UTC; explicit offsets are normalized to UTC. Modification time is a last-resort estimate; epoch or earlier values are treated as unknown. `capture_status` identifies the selected source or the JSON issue when no date is usable.

New chronological copies use the same date priority as `plan`. On resume, `run --copy` retains registered chronological paths even if a better date becomes available. It reserves those paths before naming new copies and still checks their hashes. The preview does not read the destination manifest, so it may propose a different path for an already registered file.

Within each layout, planned paths are compared case-insensitively. A later collision receives the first eight SHA-256 characters before the extension, plus a counter if needed. The plan does not check existing files in the destination or create directories or copies.

```bash
cargo run -- plan --input Takeout --output Fotos
cargo run -- plan --input Takeout --output Fotos > takeout-report.json
cargo test --locked
```

The CLI prints the report to stdout and does not create or alter files in either folder. The shell redirection in the second example saves it in your current directory; run it outside the input folder.

## Copy and verify

```bash
cargo run -- run --copy --input Takeout --output Fotos
```

This scans again and copies media to the chronological paths. Input and output directories must not overlap. Each copy is written into the destination filesystem, checked against the plan's SHA-256, then published without replacing an existing entry. Publication uses a hard link to the staged file or an atomic no-replace rename when hard links are unavailable. It never hard-links to the original. If neither operation is supported, it stops without publishing a partial file. Use a destination you control and do not modify it while copying.

The command stops on the first error; previously published copies remain. Successful runs write the same JSON to stdout and to `takeout-report.json` in the output folder. If that path already exists, the report uses the first available numbered name (`takeout-report-2.json`, `takeout-report-3.json`, etc.). No existing report is replaced. If saving the report fails, verified copies remain and the command exits with an error; rerun to reuse them. Sidecars remain in the source; embedded metadata is not edited by default. Run the same command with the same input and output to resume. `takeout-manifest.sqlite` records the source path, destination, source SHA-256, output SHA-256 when different, and verification state for each copy. Matching registered files are rehashed and reused; unexpected or changed destination files are rejected. The JSON summary distinguishes `copied` and `reused`. An abrupt termination can leave a hidden `.takeout-*.partial` file; it is not reused.

### Optional JPEG capture dates

```bash
cargo run -- run --copy --write-capture-date --input Takeout --output Fotos
```

Adds the resolved UTC capture date to missing EXIF and XMP blocks in new `.jpg` and `.jpeg` copies. Existing blocks are preserved byte for byte, even when they lack a date; other formats and JPEGs with unrecognized or oversized headers are copied unchanged. The option works with all layouts. Combined exports use the representative copy’s date for its album links.

The original hash is checked before editing a temporary copy. `verify` checks the final published bytes. Existing registered copies are never retroactively edited; interrupted copies retain their originally reserved bytes and date. The manifest upgrades from version 1 on `run --copy`; this release can still verify version 1 without writing, but older binaries cannot open version 2 manifests.

## Export albums

```bash
cargo run -- run --copy --layout albums --input Takeout --output Fotos
```

The default is `--layout chronological`. Album mode copies to the `proposed_album_destination` paths shown by `plan`. Files without an album are left in the source and counted as `skipped_without_album` in the report. Repeat the command with the same layout to resume. Album copies use the same SQLite integrity checks and no-replace rules as chronological copies.

## Export chronologically and by album

```bash
cargo run -- run --copy --layout both --input Takeout --output Fotos
```

This mode keeps one chronological copy per distinct SHA-256, preferring a source entry with a known capture date when available. It uses the album paths from `plan` and prefers hard links to the verified chronological copy, never to the Takeout originals. If hard links are unavailable, it stages and verifies an independent copy of the chronological file, preserving any metadata added during export. The manifest's `album_memberships` table records each album path and its chronological destination. `verify` checks both types of entry. The combined report lists the actual `chronological_copy` for each source and counts new and reused album entries as `linked` and `reused_album_entries`.

Use the same input and destination to resume; start with a new destination when switching from an album-only export. The report includes `copied_album_entries` when new album copies were needed. Allow extra disk space for those copies; the combined preview assumes hard links. Occupied paths are never replaced. Editing an exported hard link edits the shared exported file, so keep the exported media unchanged if you want `verify` to pass.

## Verify an existing library

```bash
cargo run -- verify --output Fotos
```

Stop any active copy before verifying. The command opens the existing manifest in read-only mode and hashes each registered destination. JSON on stdout lists `ok`, `missing`, `changed`, `pending`, and `unreadable` results, with expected and actual SHA-256 where available. Exit code `0` means all entries are verified and match; `1` means the report contains issues; `2` means verification could not produce a report. It does not repair files, update the manifest, or inspect unregistered files. WAL-mode manifests are refused to avoid shared-memory writes.

## Desktop planner (Tauri 2)

The first screen offers **Choose ZIP files** for one or more Google Photos Takeout ZIP files or **Use extracted folder** for the original folder workflow. Choose an existing library destination in either case. Use Tab to move between controls and Enter or Space to activate them. **Analyze folders** uses the same Rust planner as the CLI. It checks access without creating a test file and compares the media bytes with the destination filesystem's available bytes. This is an estimate, not a guarantee of space for an export. The screen does not copy files.


ZIP preflight lists the selected parts and compares the uncompressed Google Photos data with available working space. Gaps in recognizable numbering are warnings, not proof of completeness. **Extract and analyze** combines Google Photos files and metadata in a private local working folder, rejecting unsafe paths and conflicting entries. It does not modify the ZIPs or write to the library destination. Cancelled or failed extraction does not produce a preview. The reviewed working files remain available for copy, pause, and resume while the app stays open; reopening the app does not restore a ZIP import.

Analysis shows an indeterminate discovery phase, then the number of files checked. **Cancel analysis** stops the scan cooperatively, including between read chunks while hashing. An in-flight filesystem call must return first. After cancellation, analyze the same folders again to start fresh. The discovery animation is suppressed when reduced motion is enabled.

The read-only chronological preview groups media by UTC year and month, using the same proposed destinations as the CLI planner. It counts duplicate entries and lists the number of files without a resolved date separately.

The analysis summary counts photos, videos and recoverable metadata errors separately. A broken or unreadable matched JSON sidecar counts even if another date source works; absent metadata is not an error. A fatal scan failure still stops the plan and displays its error.

The export options preview chronological, album-only, or combined output, including estimated media bytes and the effect of adding missing capture-date metadata to new JPEG copies. Changing an option does not rescan or write files. Estimates do not account for existing copies or filesystem overhead; changing options does not start a copy.

**Copy and verify** opens a native confirmation showing the source, destination, layout, and metadata policy. Selecting No or closing the dialog does not write anything. After confirmation, the app uses the CLI copy engine and checks all registered destination entries against their SHA-256 hashes. The Prepare, Review, and Export steps highlight the current stage. Review places the dated inventory beside the destination options when space allows. The two export tracks distinguish copying from SHA-256 verification without estimating a percentage. Their animation is disabled when reduced motion is enabled. Success appears only after verification passes. A failed operation may leave completed copies and SQLite progress in place; nothing is rolled back. **Pause copy** stops before the next file or album link once the current operation finishes. It may wait for the initial scan or current file. **Resume and verify** asks for confirmation again and reuses completed copies through the SQLite manifest. Verification itself cannot be paused.

After verification succeeds, **Open destination** opens that export's library folder and **Export report** saves its JSON report to a folder you choose. Occupied report names get a numeric suffix; existing files are never replaced. Exporting a report inside the Takeout source is not allowed.

The desktop crate has a separate lockfile; the CLI still builds with its existing Rust toolchain. On Linux, install the [Tauri build prerequisites](https://v2.tauri.app/start/prerequisites/) and use Rust 1.97.1 or later. For the versioned Ubuntu toolchain:

```bash
RUSTC=rustc-1.97 cargo-1.97 build --manifest-path desktop/Cargo.toml --locked
./desktop/target/debug/takeout-helper-desktop
```

Once dependencies are cached, add `--offline` to build without network access. The executable does not need Rust at runtime, but it does need the platform’s WebView runtime. Installers are not included.
