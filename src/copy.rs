use crate::{manifest, metadata, plan};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, Write},
    path::{Component, Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Debug, PartialEq, Eq)]
pub enum Layout {
    Chronological,
    Albums,
    Both,
}

#[derive(Clone, Copy)]
pub enum CopyBoundary {
    BeforeEntry,
    BeforeReport,
}

pub fn run(input: &Path, output: &Path, layout: Layout, write_date: bool) -> io::Result<Value> {
    run_with_checkpoints(input, output, &layout, write_date, |_| true)
        .map(|report| report.expect("uninterrupted export returns a report"))
}

/// Returning false stops between publications without saving a final report.
pub fn run_with_checkpoints(
    input: &Path, output: &Path, layout: &Layout, write_date: bool,
    proceed: impl FnMut(CopyBoundary) -> bool,
) -> io::Result<Option<Value>> {
    run_with_progress(input, output, layout, write_date, proceed, |_, _| {})
}

/// Reports completed publication operations, including reuse and album links.
#[doc(hidden)]
pub fn run_with_progress(
    input: &Path, output: &Path, layout: &Layout, write_date: bool,
    proceed: impl FnMut(CopyBoundary) -> bool, progress: impl FnMut(usize, usize),
) -> io::Result<Option<Value>> {
    run_export(input, output, layout, write_date, false, proceed, progress)
}

/// The caller must exclusively own the freshly extracted workspace until publication ends.
#[doc(hidden)]
pub fn publish_extracted(
    input: &Path, output: &Path, layout: &Layout, write_date: bool,
    proceed: impl FnMut(CopyBoundary) -> bool, progress: impl FnMut(usize, usize),
) -> io::Result<Option<Value>> {
    run_export(input, output, layout, write_date, true, proceed, progress)
}

fn run_export(
    input: &Path, output: &Path, layout: &Layout, write_date: bool, link_workspace: bool,
    mut proceed: impl FnMut(CopyBoundary) -> bool, mut progress: impl FnMut(usize, usize),
) -> io::Result<Option<Value>> {
    let input = input.canonicalize()?;
    let output = resolve_output(output)?;
    if output.starts_with(&input) || input.starts_with(&output) {
        return Err(io::Error::other("Input and output directories must not overlap"));
    }
    let mut report = plan::scan(&input, &output)?;
    let source_root = input.to_str().ok_or_else(|| io::Error::other("Input path is not valid Unicode"))?;
    let mut db = None;
    let registered = if *layout != Layout::Albums && destination_metadata(&output.join(manifest::FILENAME))?.is_some() {
        let existing = manifest::open(&output)?;
        let paths = manifest::chronological(&existing, source_root)?;
        db = Some(existing);
        paths
    } else {
        Vec::new()
    };
    let files = report["files"].as_array().expect("inventory contains files");
    let album_entries = files.iter().filter(|item| item["proposed_album_destination"].is_string()).count();
    let total = match layout {
        Layout::Chronological => files.len(),
        Layout::Albums => album_entries,
        Layout::Both => album_entries + files.iter().map(|item| item["sha256"].as_str().expect("inventory hash"))
            .collect::<std::collections::HashSet<_>>().len(),
    };
    let mut done = 0;
    progress(done, total);
    // Each next boundary proves the previous publication finished. The last boundary precedes report creation.
    let mut observed = |boundary| {
        progress(done, total);
        if matches!(boundary, CopyBoundary::BeforeEntry) { done += 1; }
        proceed(boundary)
    };
    if *layout == Layout::Both {
        if !run_combined(&input, &output, source_root, &mut report, db, &registered, write_date, link_workspace, &mut observed)? {
            return Ok(None);
        }
        return save_report(&output, report).map(Some);
    }
    let files = report["files"].as_array_mut().expect("inventory contains files");
    let mut pinned = HashMap::new();
    for row in &registered {
        if pinned.insert(row.source.as_str(), row.destination.as_str()).is_some() {
            return Err(io::Error::other("Multiple chronological paths registered for the same source"));
        }
    }
    let mut occupied = occupied_paths(&registered);
    let mut copied = 0;
    let mut reused = 0;
    let mut skipped_without_album = 0;
    for item in files {
        let chronological;
        let destination = match layout {
            Layout::Chronological => {
                let source = item["path"].as_str().expect("inventory path");
                chronological = pinned.get(source).map(|path| (*path).to_owned())
                    .unwrap_or_else(|| fresh_destination(item, &mut occupied));
                &chronological
            }
            Layout::Both => unreachable!("combined layout handled separately"),
            Layout::Albums => match item["proposed_album_destination"].as_str() {
                Some(destination) => destination,
                None => {
                    skipped_without_album += 1;
                    continue;
                }
            },
        };
        let entry = manifest::Entry {
            source_root,
            source_path: item["path"].as_str().expect("inventory path"),
            destination,
            sha256: item["sha256"].as_str().expect("inventory hash"),
        };
        let source = join_relative(&input, entry.source_path)?;
        let destination = join_relative(&output, entry.destination)?;
        if !observed(CopyBoundary::BeforeEntry) { return Ok(None); }
        let result = publish_entry(&output, &mut db, &entry, &destination, Publication::Copy {
            source: &source, date: requested_date(item, write_date), link_workspace,
        });
        match result {
            Ok((publication, _)) => {
                if publication != Published::Reused {
                    copied += 1;
                } else {
                    reused += 1;
                }
                if *layout == Layout::Chronological {
                    item["proposed_destination"] = json!(entry.destination);
                }
            }
            Err(error) => return Err(io::Error::new(error.kind(), format!(
                "{}: {error} ({copied} earlier copies published, {reused} reused)", destination.display()
            ))),
        }
    }
    if !observed(CopyBoundary::BeforeReport) { return Ok(None); }
    if *layout == Layout::Albums {
        if db.is_none() {
            fs::create_dir_all(&output)?;
            manifest::open(&output)?;
        }
        report["layout"] = json!("albums");
        report["skipped_without_album"] = json!(skipped_without_album);
    }
    report["copied"] = json!(copied);
    report["reused"] = json!(reused);
    save_report(&output, report).map(Some)
}

fn run_combined(input: &Path, output: &Path, source_root: &str, report: &mut Value, mut db: Option<rusqlite::Connection>, registered: &[manifest::RegisteredCopy], write_date: bool, link_workspace: bool, proceed: &mut impl FnMut(CopyBoundary) -> bool) -> io::Result<bool> {
    let files = report["files"].as_array_mut().expect("inventory contains files");
    let mut representatives = HashMap::new();
    for (index, item) in files.iter().enumerate() {
        let hash = item["sha256"].as_str().expect("inventory hash");
        let chosen = representatives.entry(hash.to_owned()).or_insert(index);
        if date_rank(item) > date_rank(&files[*chosen]) {
            *chosen = index;
        }
    }
    let mut pinned = HashMap::new();
    for row in registered {
        let current = pinned.entry(row.sha256.as_str()).or_insert(row);
        if row.album_target && current.album_target && row.destination != current.destination {
            return Err(io::Error::other("Conflicting chronological targets in the album manifest"));
        }
        if row.album_target {
            *current = row;
        }
    }
    let mut occupied = occupied_paths(registered);
    let mut published = HashMap::new();
    let (mut copied, mut reused, mut linked, mut reused_album_entries) = (0, 0, 0, 0);
    let mut copied_album_entries = 0;
    for index in 0..files.len() {
        let item = &files[index];
        let hash = item["sha256"].as_str().expect("inventory hash");
        let chosen = representatives[hash];
        let (chronological, output_hash) = if let Some(pair) = published.get(&chosen) {
            <(String, Option<String>)>::clone(pair)
        } else {
            let representative = &files[chosen];
            let registered = pinned.get(hash);
            let path = registered.map(|row| row.destination.clone())
                .unwrap_or_else(|| fresh_destination(representative, &mut occupied));
            let copy = join_relative(output, &path)?;
            let mut canonical = combined_entry(source_root, representative, &path, hash);
            let source = join_relative(input, canonical.source_path)?;
            if let Some(row) = registered {
                canonical.source_path = &row.source;
            }
            // Publish the representative before any link, even when it sorts after an album member.
            if !proceed(CopyBoundary::BeforeEntry) { return Ok(false); }
            let (publication, output_hash) = publish_entry(output, &mut db, &canonical, &copy, Publication::Copy {
                source: &source, date: requested_date(representative, write_date), link_workspace,
            })?;
            if publication != Published::Reused {
                copied += 1;
            } else {
                reused += 1;
            }
            let pair = (path, output_hash);
            published.insert(chosen, pair.clone());
            pair
        };
        let copy = join_relative(output, &chronological)?;
        if let Some(album) = item["proposed_album_destination"].as_str() {
            let destination = join_relative(output, album)?;
            if !proceed(CopyBoundary::BeforeEntry) { return Ok(false); }
            match publish_entry(output, &mut db, &combined_entry(source_root, item, album, hash), &destination, Publication::Link {
                source: &copy, target: &chronological, sha256: output_hash.as_deref(),
            })?.0 {
                Published::Linked => linked += 1,
                Published::Copied => copied_album_entries += 1,
                Published::Reused => reused_album_entries += 1,
            }
        }
        files[index]["chronological_copy"] = json!(chronological);
    }
    if !proceed(CopyBoundary::BeforeReport) { return Ok(false); }
    if db.is_none() {
        fs::create_dir_all(output)?;
        manifest::open(output)?;
    }
    report["layout"] = json!("both");
    report["copied"] = json!(copied);
    report["reused"] = json!(reused);
    report["linked"] = json!(linked);
    if copied_album_entries != 0 {
        report["copied_album_entries"] = json!(copied_album_entries);
    }
    report["reused_album_entries"] = json!(reused_album_entries);
    Ok(true)
}

fn date_rank(item: &Value) -> u8 {
    match item["capture_status"].as_str() {
        Some("takeout") => 5,
        Some("exif") => 4,
        Some("xmp") => 3,
        Some("filename") => 2,
        Some("filesystem") => 1,
        _ => 0,
    }
}

fn occupied_paths(registered: &[manifest::RegisteredCopy]) -> HashSet<String> {
    registered.iter().map(|row| plan::collision_key(&row.destination)).collect()
}

fn fresh_destination(item: &Value, occupied: &mut HashSet<String>) -> String {
    let filename = item["path"].as_str().expect("inventory path").rsplit('/').next().unwrap();
    plan::unique_destination(
        plan::chronological_destination(filename, item["capture_timestamp"].as_i64()),
        item["sha256"].as_str().expect("inventory hash"),
        occupied,
    )
}

fn combined_entry<'a>(source_root: &'a str, item: &'a Value, destination: &'a str, sha256: &'a str) -> manifest::Entry<'a> {
    manifest::Entry {
        source_root,
        source_path: item["path"].as_str().expect("inventory path"),
        destination,
        sha256,
    }
}

fn requested_date(item: &Value, enabled: bool) -> Option<i64> {
    let extension = item["path"].as_str()?.rsplit_once('.')?.1;
    if enabled && (extension.eq_ignore_ascii_case("jpg") || extension.eq_ignore_ascii_case("jpeg")) {
        item["capture_timestamp"].as_i64()
    } else {
        None
    }
}

enum Publication<'a> {
    Copy { source: &'a Path, date: Option<i64>, link_workspace: bool },
    Link { source: &'a Path, target: &'a str, sha256: Option<&'a str> },
}

#[derive(PartialEq, Eq)]
enum Published { Linked, Copied, Reused }

fn publish_entry(
    output: &Path,
    db: &mut Option<rusqlite::Connection>,
    entry: &manifest::Entry<'_>,
    destination: &Path,
    publication: Publication<'_>,
) -> io::Result<(Published, Option<String>)> {
    let parent = destination.parent().expect("destination has parent");
    ensure_destination_directory(output, parent)?;
    if db.is_none() {
        *db = Some(manifest::open(output)?);
    }
    let db = db.as_mut().expect("manifest opened");
    let reference = match publication {
        Publication::Link { target, .. } => Some(target),
        Publication::Copy { .. } => None,
    };
    let mut staged = None;
    let output_hash = entry.reserve(db, reference, || Ok(destination_metadata(destination)?.is_some()), || {
        match publication {
            Publication::Copy { source, date: Some(date), .. } => {
                let (copy, edited) = stage_copy(source, parent, entry.sha256, Some(date))?;
                let hash = edited.then(|| -> io::Result<_> {
                    Ok(manifest::OutputHash { sha256: plan::hash_file(&copy.0)?.0, capture_date: Some(date) })
                }).transpose()?;
                staged = Some(copy);
                Ok(hash)
            }
            Publication::Link { sha256: Some(hash), .. } => {
                Ok(Some(manifest::OutputHash { sha256: hash.to_owned(), capture_date: None }))
            }
            _ => Ok(None),
        }
    })?;
    let expected = output_hash.as_ref().map_or(entry.sha256, |hash| hash.sha256.as_str());
    let published = entry.finish(db, || match destination_metadata(destination)? {
        None => {
            match publication {
                Publication::Link { source, .. } => {
                    if plan::hash_file(source)?.0 != expected {
                        return Err(io::Error::other("Album target SHA-256 does not match the manifest"));
                    }
                    match fs::hard_link(source, destination) {
                        Ok(()) => Ok(Published::Linked),
                        Err(error) if link_unavailable(&error) => {
                            let (copy, _) = stage_copy(source, parent, expected, None)?;
                            publish_staged(&copy, destination)?;
                            Ok(Published::Copied)
                        }
                        Err(error) => Err(error),
                    }
                }
                Publication::Copy { source, date: requested, link_workspace } => {
                    if link_workspace && requested.is_none() && output_hash.is_none() {
                        if !fs::symlink_metadata(source)?.is_file() || plan::hash_file(source)?.0 != expected {
                            return Err(io::Error::other("Working file SHA-256 does not match the plan"));
                        }
                        // Unlike a staged copy, extraction has not synced these bytes yet.
                        OpenOptions::new().write(true).open(source)?.sync_all()?;
                        match fs::hard_link(source, destination) {
                            Ok(()) => return Ok(Published::Copied),
                            Err(error) if link_unavailable(&error) => {},
                            Err(error) => return Err(error),
                        }
                    }
                    let date = output_hash.as_ref().and_then(|hash| hash.capture_date);
                    let copy = match staged {
                        Some(copy) => copy,
                        None => stage_copy(source, parent, entry.sha256, date)?.0,
                    };
                    if output_hash.is_some() && plan::hash_file(&copy.0)?.0 != expected {
                        return Err(io::Error::other("Staged copy SHA-256 does not match the manifest"));
                    }
                    publish_staged(&copy, destination)?;
                    Ok(Published::Copied)
                }
            }
        }
        Some(metadata) if metadata.file_type().is_file()
            && plan::hash_file(destination)?.0 == expected => Ok(Published::Reused),
        Some(_) => Err(io::Error::new(io::ErrorKind::AlreadyExists,
            "Destination already exists but does not match the manifest SHA-256")),
    })?;
    Ok((published, output_hash.map(|hash| hash.sha256)))
}

fn save_report(output: &Path, report: Value) -> io::Result<Value> {
    persist_report(output, &report).map_err(|error| {
        io::Error::new(error.kind(), format!("Cannot save JSON report in {}: {error}", output.display()))
    })?;
    Ok(report)
}

/// Save a JSON report under the first unused numbered name, without replacing files.
pub fn persist_report(output: &Path, report: &Value) -> io::Result<PathBuf> {
    persist_json(output, report, "takeout-report")
}

/// Save a local execution log without replacing an existing file.
#[doc(hidden)]
pub fn persist_execution_log(output: &Path, log: &Value) -> io::Result<PathBuf> {
    persist_json(output, log, "takeout-execution")
}

fn persist_json(output: &Path, report: &Value, stem: &str) -> io::Result<PathBuf> {
    fs::create_dir_all(output)?;
    let (staged, mut file) = StagedCopy::new(output)?;
    plan::write_report(&mut file, report)?;
    file.sync_all()?;
    drop(file);

    for number in 1.. {
        let name = if number == 1 {
            format!("{stem}.json")
        } else {
            format!("{stem}-{number}.json")
        };
        let path = output.join(name);
        match publish_staged(&staged, &path) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    unreachable!("an unused report name must exist")
}

// Resolve the existing ancestor before creating anything; never interpret missing `..` paths.
fn resolve_output(path: &Path) -> io::Result<PathBuf> {
    match path.canonicalize() {
        Ok(resolved) => Ok(resolved),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            if fs::symlink_metadata(path).is_ok() {
                return Err(error);
            }
            let name = path.file_name().ok_or(error)?;
            let parent = path.parent().expect("named path has a parent");
            let parent = if parent.as_os_str().is_empty() { Path::new(".") } else { parent };
            Ok(resolve_output(parent)?.join(name))
        }
        Err(error) => Err(error),
    }
}

pub(crate) fn join_relative(root: &Path, relative: &str) -> io::Result<PathBuf> {
    let mut path = root.to_owned();
    for name in relative.split('/') {
        let mut parts = Path::new(name).components();
        if !matches!(parts.next(), Some(Component::Normal(part)) if part == name)
            || parts.next().is_some()
        {
            return Err(io::Error::other("Invalid file path in copy plan"));
        }
        path.push(name);
    }
    Ok(path)
}

fn ensure_destination_directory(root: &Path, parent: &Path) -> io::Result<()> {
    fs::create_dir_all(root)?;
    let mut path = root.to_owned();
    for component in parent.strip_prefix(root).map_err(io::Error::other)?.components() {
        path.push(component);
        match fs::create_dir(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                if !fs::symlink_metadata(&path)?.file_type().is_dir() {
                    return Err(io::Error::other("Destination parent is not a real directory"));
                }
            }
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

struct StagedCopy(PathBuf);

impl StagedCopy {
    fn new(parent: &Path) -> io::Result<(Self, File)> {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map_err(io::Error::other)?.as_nanos();
        let path = parent.join(format!(".takeout-{}-{stamp}.partial", std::process::id()));
        let file = OpenOptions::new().write(true).create_new(true).open(&path)?;
        Ok((Self(path), file))
    }
}

fn link_unavailable(error: &io::Error) -> bool {
    if error.kind() == io::ErrorKind::Unsupported {
        return true;
    }
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if matches!(error.raw_os_error(), Some(libc::EXDEV | libc::EPERM | libc::EMLINK | libc::ENOSYS | libc::EOPNOTSUPP)) {
        return true;
    }
    #[cfg(windows)]
    if matches!(error.raw_os_error(), Some(1 | 17 | 50 | 1142)) {
        // INVALID_FUNCTION, NOT_SAME_DEVICE, NOT_SUPPORTED, TOO_MANY_LINKS.
        return true;
    }
    false
}

fn publish_staged(staged: &StagedCopy, destination: &Path) -> io::Result<()> {
    match fs::hard_link(&staged.0, destination) {
        Err(error) if link_unavailable(&error) => rename_no_replace(&staged.0, destination),
        result => result,
    }
}

// The stage and destination share a parent. Never substitute a check-then-rename
// or publish a partial file: a failed operation leaves the manifest resumable.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn rename_no_replace(source: &Path, destination: &Path) -> io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};

    let source = CString::new(source.as_os_str().as_bytes())?;
    let destination = CString::new(destination.as_os_str().as_bytes())?;
    // Both pointers remain valid NUL-terminated paths for the call.
    #[cfg(target_os = "linux")]
    let result = unsafe { libc::syscall(libc::SYS_renameat2, libc::AT_FDCWD, source.as_ptr(),
        libc::AT_FDCWD, destination.as_ptr(), libc::RENAME_NOREPLACE) };
    #[cfg(target_os = "macos")]
    let result = unsafe { libc::renamex_np(source.as_ptr(), destination.as_ptr(), libc::RENAME_EXCL) };
    if result == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

#[cfg(windows)]
fn rename_no_replace(source: &Path, destination: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "kernel32")]
    extern "system" {
        fn MoveFileExW(existing: *const u16, new: *const u16, flags: u32) -> i32;
    }
    let wide = |path: &Path| -> io::Result<Vec<u16>> {
        let mut path: Vec<u16> = path.as_os_str().encode_wide().collect();
        if path.contains(&0) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "Path contains NUL"));
        }
        path.push(0);
        Ok(path)
    };
    let source = wide(source)?;
    let destination = wide(destination)?;
    // Both buffers are terminated; zero flags omit REPLACE_EXISTING and COPY_ALLOWED.
    if unsafe { MoveFileExW(source.as_ptr(), destination.as_ptr(), 0) } != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn rename_no_replace(_: &Path, _: &Path) -> io::Result<()> {
    Err(io::Error::new(io::ErrorKind::Unsupported, "No atomic no-replace publication on this platform"))
}

impl Drop for StagedCopy {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn destination_metadata(path: &Path) -> io::Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn stage_copy(source: &Path, parent: &Path, expected_hash: &str, date: Option<i64>) -> io::Result<(StagedCopy, bool)> {
    let (staged, mut temporary) = StagedCopy::new(parent)?;
    io::copy(&mut File::open(source)?, &mut temporary)?;
    if plan::hash_file(&staged.0)?.0 != expected_hash {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "Copy SHA-256 does not match the plan"));
    }
    if let Some(date) = date {
        let mut original = File::open(&staged.0)?;
        if let Some((offset, segments)) = metadata::additions(&mut original, date)? {
            original.rewind()?;
            let (edited, mut file) = StagedCopy::new(parent)?;
            io::copy(&mut Read::by_ref(&mut original).take(offset), &mut file)?;
            file.write_all(&segments)?;
            io::copy(&mut original, &mut file)?;
            file.sync_all()?;
            return Ok((edited, true));
        }
    }
    temporary.sync_all()?;
    Ok((staged, false))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    #[test]
    fn exclusive_rename_preserves_an_occupied_destination() {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("takeout-rename-{}-{stamp}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let (staged, mut file) = StagedCopy::new(&root).unwrap();
        file.write_all(b"new").unwrap();
        drop(file);
        let (existing, mut file) = StagedCopy::new(&root).unwrap();
        file.write_all(b"keep").unwrap();
        drop(file);
        let result = rename_no_replace(&staged.0, &existing.0);
        let before = fs::read(&existing.0).unwrap();
        let after = fs::read(&staged.0).unwrap();
        drop((staged, existing));
        fs::remove_dir(&root).unwrap();
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(before, b"keep");
        assert_eq!(after, b"new");
    }

    #[test]
    fn sha256_mismatch_never_publishes_and_cleans_up() {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("takeout-mismatch-{}-{stamp}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.jpg");
        let destination = root.join("destination.jpg");
        fs::write(&source, b"changed since planning").unwrap();
        let result = stage_copy(
            &source,
            &root,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            None,
        );
        let remaining = fs::read_dir(&root).unwrap().count();
        let published = destination.exists();
        let original = fs::read(source).unwrap();
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(result.err().unwrap().kind(), io::ErrorKind::InvalidData);
        assert!(!published);
        assert_eq!(remaining, 1);
        assert_eq!(original, b"changed since planning");
    }
}
