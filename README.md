# Takeout Helper

Goal: Cross-platform Rust tool that transforms Google Photos Takeout archives into an organized photo library while preserving metadata, detecting duplicates, and resuming safely.

Safety: Plan-only by default. Copy is explicit. Never overwrite or move source files without explicit confirmation.

## Read-only plan

Point `plan` at an extracted Takeout folder. It inventories supported photo and video filenames, matches adjacent `<file>.json` or `<file>.supplemental-metadata.json` sidecars, and groups byte-identical media by SHA-256. `media_bytes` is the total before deduplication. For a matching sidecar, the report reads `photoTakenTime.timestamp` as Unix seconds. Missing, unreadable, oversized and invalid data produce a `null` timestamp and an explanatory `capture_status`. Other date sources are not yet used.

Each `proposed_destination` is relative to the selected output directory. With a valid capture timestamp, the format is `YYYY/MM/YYYY-MM-DD_HH-MM-SS_<filename>` in UTC. Otherwise it is `date-unknown/<filename>`. These are previews: `plan` does not create directories, copy files or resolve destination collisions.

```bash
cargo run -- plan --input Takeout --output Fotos
cargo run -- plan --input Takeout --output Fotos > takeout-report.json
cargo test --locked
```

The CLI prints the report to stdout and does not create or alter files in either folder. The shell redirection in the second example saves it in your current directory; run it outside the input folder. `run` and `verify` still refuse without touching files.
