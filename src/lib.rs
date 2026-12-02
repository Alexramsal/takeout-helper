mod capture;
pub mod copy;
mod manifest;
mod metadata;
pub mod plan;
pub mod verify;

use std::{fs, io, path::Path};

/// Plan an export between two existing, disjoint directories without writing.
/// `media_bytes` estimates payload size; free space and write access are not probed.
pub fn desktop_plan(input: &Path, output: &Path) -> io::Result<serde_json::Value> {
    desktop_plan_with(input, output, || Ok(()), |_| {})
}

/// Plan with a cooperative checkpoint and progress callback. An error from `check` stops the scan.
pub fn desktop_plan_with(
    input: &Path,
    output: &Path,
    check: impl Fn() -> io::Result<()>,
    progress: impl FnMut(plan::ScanProgress),
) -> io::Result<serde_json::Value> {
    desktop_plan_with_counts(input, output, check, progress).map(|(report, _)| report)
}

/// Plan with the photo, video and recoverable metadata error counts used by the desktop preview.
pub fn desktop_plan_with_counts(
    input: &Path,
    output: &Path,
    check: impl Fn() -> io::Result<()>,
    progress: impl FnMut(plan::ScanProgress),
) -> io::Result<(serde_json::Value, plan::AnalysisCounts)> {
    check()?;
    fn directory(path: &Path, label: &str) -> io::Result<std::path::PathBuf> {
        let check = || -> io::Result<_> {
            let resolved = path.canonicalize()?;
            // Open and read a directory entry without creating a write probe.
            fs::read_dir(&resolved)?.next().transpose()?;
            Ok(resolved)
        };
        check().map_err(|error| io::Error::new(error.kind(), format!("{label}: {error}")))
    }

    let input = directory(input, "Cannot read source folder")?;
    let output = directory(output, "Cannot read destination folder")?;
    if input.starts_with(&output) || output.starts_with(&input) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "Input and output directories must not overlap"));
    }
    plan::scan_with(&input, &output, check, progress)
}
