use crate::{copy::join_relative, manifest, plan};
use serde_json::{json, Value};
use std::{fs, io, path::Path};

pub fn run(output: &Path) -> io::Result<(Value, bool)> {
    run_with_progress(output, |_, _| {})
}

/// Reports completed manifest entry checks, including checks with errors.
#[doc(hidden)]
pub fn run_with_progress(output: &Path, mut progress: impl FnMut(usize, usize)) -> io::Result<(Value, bool)> {
    let output = output.canonicalize()?;
    let (db, version) = manifest::open_read_only(&output)?;
    let hash = if version == 1 { "sha256" } else { "COALESCE(output_sha256, sha256)" };
    let mut query = db.prepare(&format!("SELECT destination, {hash}, verified, COUNT(*) OVER () FROM copies ORDER BY destination"))
        .map_err(manifest::db_error)?;
    let rows = query.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, bool>(2)?, row.get::<_, usize>(3)?))
    }).map_err(manifest::db_error)?;
    let mut counts = [0; 5];
    let mut files = Vec::new();
    for row in rows {
        let (destination, expected, verified, total) = row.map_err(manifest::db_error)?;
        if files.is_empty() { progress(0, total); }
        let (index, status, actual, error) = match check_file(&output, &destination) {
            Ok(actual) if actual != expected => (2, "changed", Some(actual), None),
            Ok(actual) if !verified => (3, "pending", Some(actual), None),
            Ok(actual) => (0, "ok", Some(actual), None),
            Err(error) if error.kind() == io::ErrorKind::NotFound => (1, "missing", None, None),
            Err(error) => (4, "unreadable", None, Some(error.to_string())),
        };
        counts[index] += 1;
        files.push(json!({
            "destination": destination,
            "status": status,
            "expected_sha256": expected,
            "actual_sha256": actual,
            "error": error,
        }));
        progress(files.len(), total);
    }
    if files.is_empty() { progress(0, 0); }
    Ok((json!({
        "ok": counts[0],
        "missing": counts[1],
        "changed": counts[2],
        "pending": counts[3],
        "unreadable": counts[4],
        "files": files,
    }), counts[0] == files.len()))
}

fn check_file(output: &Path, relative: &str) -> io::Result<String> {
    let path = join_relative(output, relative)?;
    let components = path.strip_prefix(output).map_err(io::Error::other)?;
    let mut current = output.to_owned();
    let mut components = components.components().peekable();
    while let Some(component) = components.next() {
        current.push(component);
        let kind = fs::symlink_metadata(&current)?.file_type();
        if if components.peek().is_some() { !kind.is_dir() } else { !kind.is_file() } {
            return Err(io::Error::other("Expected a real directory or regular file, not a symlink"));
        }
    }
    plan::hash_file(&path).map(|(hash, _)| hash)
}
