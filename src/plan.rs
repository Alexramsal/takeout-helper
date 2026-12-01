use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

pub fn scan(input: &Path, output: &Path) -> io::Result<Value> {
    let mut directories = vec![input.to_owned()];
    let mut media = Vec::new();
    let mut sidecars = HashSet::new();
    while let Some(directory) = directories.pop() {
        for entry in fs::read_dir(directory)? {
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
                    Some(extension) if is_media(extension) => media.push(path),
                    _ => {}
                }
            }
        }
    }
    media.sort();

    let mut first_by_hash: HashMap<String, String> = HashMap::new();
    let mut files = Vec::with_capacity(media.len());
    let mut media_bytes = 0;
    let mut duplicate_files = 0;
    let mut unpaired_media = 0;
    for path in media {
        let relative = report_path(input, &path)?;
        let matched_sidecar = find_sidecar(&path, &sidecars);
        let (capture_timestamp, capture_status) = capture_time(matched_sidecar.map(PathBuf::as_path));
        let sidecar = matched_sidecar
            .map(|path| report_path(input, path))
            .transpose()?;
        let (sha256, size) = hash_file(&path)
            .map_err(|error| io::Error::new(error.kind(), format!("{}: {error}", path.display())))?;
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
            "sha256": sha256,
            "bytes": size,
            "duplicate_of": duplicate_of,
        }));
    }

    Ok(json!({
        "input": input.to_string_lossy(),
        "output": output.to_string_lossy(),
        "media": files.len(),
        "sidecars": sidecars.len(),
        "media_bytes": media_bytes,
        "duplicate_files": duplicate_files,
        "unpaired_media": unpaired_media,
        "files": files,
    }))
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

fn is_media(extension: &str) -> bool {
    matches!(
        extension.to_ascii_lowercase().as_str(),
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "heic" | "heif" | "avif" | "bmp" | "tif" | "tiff"
            | "dng" | "mp4" | "mov" | "avi" | "mkv" | "m4v" | "webm" | "3gp" | "mts" | "mpg" | "mpeg"
    )
}

fn hash_file(path: &Path) -> io::Result<(String, u64)> {
    let mut file = File::open(path)?;
    let mut digest = Sha256::new();
    let mut buffer = [0; 128 * 1024];
    let mut size = 0;
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            return Ok((format!("{:x}", digest.finalize()), size));
        }
        digest.update(&buffer[..read]);
        size += read as u64;
    }
}
