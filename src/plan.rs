use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ScanProgress {
    Discovering,
    Hashing { done: usize, total: usize },
}

/// Counts collected by the desktop preview without changing the report schema.
#[derive(Default)]
pub struct AnalysisCounts {
    pub photos: usize,
    pub videos: usize,
    pub analysis_errors: usize,
}

pub fn scan(input: &Path, output: &Path) -> io::Result<Value> {
    scan_with(input, output, || Ok(()), |_| {}).map(|(report, _)| report)
}

pub(crate) fn scan_with(
    input: &Path,
    output: &Path,
    check: impl Fn() -> io::Result<()>,
    mut progress: impl FnMut(ScanProgress),
) -> io::Result<(Value, AnalysisCounts)> {
    let mut counts = AnalysisCounts::default();
    progress(ScanProgress::Discovering);
    let mut directories = vec![input.to_owned()];
    let mut media = Vec::new();
    let mut sidecars = HashSet::new();
    while let Some(directory) = directories.pop() {
        check()?;
        for entry in fs::read_dir(directory)? {
            check()?;
            let entry = entry?;
            let kind = entry.file_type()?;
            let path = entry.path();
            if kind.is_dir() {
                directories.push(path);
            } else if kind.is_file() {
                match path.extension().and_then(|extension| extension.to_str()) {
                    Some(extension) if extension.eq_ignore_ascii_case("json") => {
                        sidecars.insert(path);
                    }
                    Some(extension) => match media_kind(extension) {
                        Some(kind) => media.push((path, kind)),
                        None => continue,
                    },
                    _ => {}
                }
            }
        }
    }
    check()?;
    media.sort_unstable_by(|(left, _), (right, _)| left.cmp(right));
    let total = media.len();
    progress(ScanProgress::Hashing { done: 0, total });

    let mut first_by_hash: HashMap<String, String> = HashMap::new();
    let mut chronological_paths = HashSet::new();
    let mut album_paths = HashSet::new();
    let mut files = Vec::with_capacity(media.len());
    let mut media_bytes = 0;
    let mut duplicate_files = 0;
    let mut unpaired_media = 0;
    for (path, kind) in media {
        match kind {
            MediaKind::Photo => counts.photos += 1,
            MediaKind::Video => counts.videos += 1,
        }
        check()?;
        let relative = report_path(input, &path)?;
        let matched_sidecar = find_sidecar(&path, &sidecars);
        let (mut capture_timestamp, mut capture_status) = capture_time(matched_sidecar.map(PathBuf::as_path));
        // Fallback dates must not hide a malformed or unreadable matched sidecar.
        if matches!(capture_status, "unreadable_sidecar" | "oversized_sidecar" | "invalid_sidecar" | "invalid_timestamp") {
            counts.analysis_errors += 1;
        }
        let filename = relative.rsplit('/').next().expect("media path has a filename");
        if capture_timestamp.is_none() {
            if let Some((timestamp, source)) = crate::capture::fallback(&path, filename) {
                capture_timestamp = Some(timestamp);
                capture_status = source;
            }
        }
        let sidecar = matched_sidecar
            .map(|path| report_path(input, path))
            .transpose()?;
        let (sha256, size) = hash_file_with(&path, &check)
            .map_err(|error| io::Error::new(error.kind(), format!("{}: {error}", path.display())))?;
        let proposed_destination = unique_destination(
            chronological_destination(filename, capture_timestamp),
            &sha256,
            &mut chronological_paths,
        );
        let proposed_album_destination = album_name(&relative).map(|album| {
            unique_destination(format!("Albums/{album}/{filename}"), &sha256, &mut album_paths)
        });
        let duplicate_of = if let Some(first) = first_by_hash.get(&sha256) {
            duplicate_files += 1;
            Some(first.clone())
        } else {
            first_by_hash.insert(sha256.clone(), relative.clone());
            None
        };
        media_bytes += size;
        unpaired_media += usize::from(sidecar.is_none());
        files.push(json!({
            "path": relative,
            "sidecar": sidecar,
            "capture_timestamp": capture_timestamp,
            "capture_status": capture_status,
            "proposed_destination": proposed_destination,
            "proposed_album_destination": proposed_album_destination,
            "sha256": sha256,
            "bytes": size,
            "duplicate_of": duplicate_of,
        }));
        progress(ScanProgress::Hashing { done: files.len(), total });
    }
    check()?;

    Ok((json!({
        "input": input.to_string_lossy(),
        "output": output.to_string_lossy(),
        "media": files.len(),
        "sidecars": sidecars.len(),
        "media_bytes": media_bytes,
        "duplicate_files": duplicate_files,
        "unpaired_media": unpaired_media,
        "files": files,
    }), counts))
}

pub fn write_report(mut writer: impl Write, report: &Value) -> io::Result<()> {
    serde_json::to_writer_pretty(&mut writer, report)?;
    writeln!(writer)?;
    writer.flush()
}

fn find_sidecar<'a>(path: &Path, sidecars: &'a HashSet<PathBuf>) -> Option<&'a PathBuf> {
    [".supplemental-metadata.json", ".json"]
        .into_iter()
        .find_map(|suffix| {
            let mut candidate = path.as_os_str().to_os_string();
            candidate.push(suffix);
            sidecars.get(Path::new(&candidate))
        })
}

fn capture_time(sidecar: Option<&Path>) -> (Option<i64>, &'static str) {
    let Some(path) = sidecar else {
        return (None, "missing_sidecar");
    };
    // Takeout sidecars are small; do not load arbitrarily large files during a scan.
    const MAX_BYTES: u64 = 1024 * 1024;
    let mut bytes = Vec::new();
    if File::open(path)
        .and_then(|file| file.take(MAX_BYTES + 1).read_to_end(&mut bytes))
        .is_err()
    {
        return (None, "unreadable_sidecar");
    }
    if bytes.len() as u64 > MAX_BYTES {
        return (None, "oversized_sidecar");
    }
    let Ok(data) = serde_json::from_slice::<Value>(&bytes) else {
        return (None, "invalid_sidecar");
    };
    let Some(timestamp) = data.pointer("/photoTakenTime/timestamp") else {
        return (None, "missing_timestamp");
    };
    let seconds = timestamp
        .as_i64()
        .or_else(|| timestamp.as_str()?.parse().ok());
    // Bound to calendar years 0001–9999, rejecting common millisecond timestamps.
    match seconds {
        Some(value) if (-62_135_596_800..=253_402_300_799).contains(&value) => {
            (Some(value), "takeout")
        }
        _ => (None, "invalid_timestamp"),
    }
}

fn album_name(relative: &str) -> Option<&str> {
    let photo_path = relative.strip_prefix("Google Photos/").unwrap_or(relative);
    let (folder, _) = photo_path.split_once('/')?;
    if is_year_bucket(folder) {
        None
    } else {
        Some(folder)
    }
}

fn is_year_bucket(folder: &str) -> bool {
    ["Photos from ", "Fotos de ", ""]
        .into_iter()
        .filter_map(|prefix| folder.strip_prefix(prefix))
        .any(|year| year.len() == 4 && year.bytes().all(|byte| byte.is_ascii_digit()))
}

/// Comparable key for two destination paths that may name the same file on a
/// case-insensitive, normalization-insensitive filesystem (APFS, HFS+, NTFS).
pub(crate) fn collision_key(path: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    path.nfc().collect::<String>().to_lowercase()
}

pub(crate) fn unique_destination(path: String, sha256: &str, occupied: &mut HashSet<String>) -> String {
    if occupied.insert(collision_key(&path)) {
        return path;
    }
    let (stem, extension) = path.rsplit_once('.').expect("media path has an extension");
    let hash = &sha256[..8];
    let mut candidate = format!("{stem}-{hash}.{extension}");
    let mut index = 2;
    while !occupied.insert(collision_key(&candidate)) {
        candidate = format!("{stem}-{hash}-{index}.{extension}");
        index += 1;
    }
    candidate
}

pub(crate) fn chronological_destination(filename: &str, timestamp: Option<i64>) -> String {
    let Some(timestamp) = timestamp else {
        return format!("date-unknown/{filename}");
    };
    let days = timestamp.div_euclid(86_400);
    let seconds = timestamp.rem_euclid(86_400);
    let (year, month, day) = civil_date(days);
    let hour = seconds / 3600;
    let minute = seconds / 60 % 60;
    let second = seconds % 60;
    format!("{year:04}/{month:02}/{year:04}-{month:02}-{day:02}_{hour:02}-{minute:02}-{second:02}_{filename}")
}

// Gregorian conversion in 400-year cycles, with March as the first month:
// https://howardhinnant.github.io/date_algorithms.html#civil_from_days
pub(crate) fn civil_date(days_since_epoch: i64) -> (i64, i64, i64) {
    let days = days_since_epoch + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era = (day_of_era - day_of_era / 1_460 + day_of_era / 36_524
        - day_of_era / 146_096)
        / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let march_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * march_month + 2) / 5 + 1;
    let month = if march_month < 10 { march_month + 3 } else { march_month - 9 };
    let year = era * 400 + year_of_era + i64::from(month <= 2);
    (year, month, day)
}

fn report_path(input: &Path, path: &Path) -> io::Result<String> {
    let relative = path.strip_prefix(input).map_err(io::Error::other)?;
    relative
        .iter()
        .map(|part| {
            part.to_str().ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "File path is not valid Unicode")
            })
        })
        .collect::<Result<Vec<_>, _>>()
        .map(|parts| parts.join("/"))
}

enum MediaKind { Photo, Video }

fn media_kind(extension: &str) -> Option<MediaKind> {
    match extension.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "heic" | "heif" | "avif" | "bmp" | "tif" | "tiff"
        | "dng" => Some(MediaKind::Photo),
        "mp4" | "mov" | "avi" | "mkv" | "m4v" | "webm" | "3gp" | "mts" | "mpg" | "mpeg" => Some(MediaKind::Video),
        _ => None,
    }
}

pub(crate) fn hash_file(path: &Path) -> io::Result<(String, u64)> {
    hash_file_with(path, || Ok(()))
}

fn hash_file_with(path: &Path, check: impl Fn() -> io::Result<()>) -> io::Result<(String, u64)> {
    check()?;
    let mut file = File::open(path)?;
    let mut digest = Sha256::new();
    let mut buffer = [0; 128 * 1024];
    let mut size = 0;
    loop {
        check()?;
        let read = file.read(&mut buffer)?;
        if read == 0 {
            return Ok((format!("{:x}", digest.finalize()), size));
        }
        digest.update(&buffer[..read]);
        size += read as u64;
    }
}
