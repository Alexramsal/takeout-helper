use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
use tempfile::TempDir;
use unicode_normalization::UnicodeNormalization;
use zip::ZipArchive;

pub(crate) struct ArchiveSet {
    pub(crate) bytes: u64,
    pub(crate) parts: Vec<(String, u64)>,
    archives: Vec<ZipArchive<File>>,
    entries: Vec<(usize, usize, PathBuf, u64)>,
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

fn valid_component(s: &str) -> bool {
    let stem = s.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
    !s.is_empty() && !s.ends_with([' ', '.']) && !s.chars().any(|c| c.is_control() || matches!(c, '\\' | ':' | '<' | '>' | '"' | '|' | '?' | '*'))
        && !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        && !["COM", "LPT"].iter().any(|prefix| stem.strip_prefix(prefix).is_some_and(|suffix| matches!(suffix, "1"|"2"|"3"|"4"|"5"|"6"|"7"|"8"|"9"|"¹"|"²"|"³")))
}

impl ArchiveSet {
    pub(crate) fn open(paths: &[PathBuf], check: impl Fn() -> io::Result<()>) -> io::Result<Self> {
        let mut set = Self { bytes: 0, parts: Vec::new(), archives: Vec::new(), entries: Vec::new() };
        let mut names = HashMap::<String, (String, bool)>::new();
        for path in paths {
            check()?;
            if !path.is_absolute() || !fs::metadata(path)?.is_file() {
                return Err(invalid("Select local ZIP files."));
            }
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let input = File::open(path)?;
            let size = input.metadata()?.len();
            let mut archive = ZipArchive::new(input).map_err(|e| invalid(format!("Cannot read {name}: {e}")))?;
            for index in 0..archive.len() {
                check()?;
                let file = archive.by_index_raw(index)?;
                let raw = file.name()?;
                let Some(relative) = raw.strip_prefix("Takeout/Google Photos/").or_else(|| raw.strip_prefix("Google Photos/")) else { continue };
                if relative.is_empty() { continue; }
                let relative = if file.is_dir() { relative.strip_suffix('/').unwrap_or(relative) } else { relative };
                if file.is_symlink() || file.encrypted() || relative.split('/').any(|p| !valid_component(p)) {
                    return Err(invalid(format!("Unsupported or unsafe ZIP entry in {name}: {raw}")));
                }
                let rel = PathBuf::from("Google Photos").join(relative);
                let mut prefix = String::new();
                let mut components = relative.split('/').peekable();
                while let Some(part) = components.next() {
                    if !prefix.is_empty() { prefix.push('/'); }
                    prefix.push_str(part);
                    let directory = components.peek().is_some() || file.is_dir();
                    let key = prefix.nfc().collect::<String>().to_lowercase();
                    if let Some((existing, was_dir)) = names.get(&key) {
                        if !directory || !was_dir || existing != &prefix {
                            return Err(invalid(format!("Conflicting ZIP entry: {raw}")));
                        }
                    } else {
                        names.insert(key, (prefix.clone(), directory));
                    }
                }
                if !file.is_dir() {
                    set.bytes = set.bytes.checked_add(file.size()).ok_or_else(|| invalid("Extraction size overflow"))?;
                    set.entries.push((set.archives.len(), index, rel, file.size()));
                }
            }
            set.parts.push((name, size));
            set.archives.push(archive);
        }
        if set.entries.is_empty() { return Err(invalid("No Google Photos files were found in the selected ZIP files.")); }
        Ok(set)
    }

    pub(crate) fn extract(mut self, destination: &Path, check: impl Fn() -> io::Result<()>) -> io::Result<TempDir> {
        let destination = destination.canonicalize()?;
        let temp = std::env::temp_dir().canonicalize()?;
        if temp.starts_with(&destination) {
            return Err(invalid("Choose a destination outside the system working directory."));
        }
        if self.bytes > fs2::available_space(&temp)? {
            return Err(invalid("Not enough space in the working folder to extract these ZIP files."));
        }
        check()?;
        let mut builder = tempfile::Builder::new();
        builder.prefix("takeout-helper-");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(fs::Permissions::from_mode(0o700));
        }
        let work = builder.tempdir_in(temp)?;
        let mut buffer = [0; 64 * 1024];
        for (archive, index, path, size) in self.entries {
            check()?;
            let mut input = self.archives[archive].by_index(index)?;
            let path = work.path().join(path);
            fs::create_dir_all(path.parent().unwrap())?;
            let mut output = OpenOptions::new().write(true).create_new(true).open(path)?;
            let mut remaining = size;
            loop {
                check()?;
                let read = input.read(&mut buffer)?;
                if read == 0 { break; }
                remaining = remaining.checked_sub(read as u64).ok_or_else(|| invalid("A ZIP entry exceeded its declared size."))?;
                output.write_all(&buffer[..read])?;
            }
            if remaining != 0 { return Err(invalid("A ZIP entry ended before its declared size.")); }
            output.flush()?;
            // ZIP timestamps have no timezone; interpret the fallback timestamp as UTC.
            if let Some(timestamp) = input.last_modified().and_then(|date| time::PrimitiveDateTime::try_from(date).ok()) {
                let modified = std::time::SystemTime::from(timestamp.assume_utc());
                output.set_modified(modified)?;
            }
        }
        check()?;
        Ok(work)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::Write};
    use zip::write::SimpleFileOptions;

    fn archive(path: &Path, entries: &[(&str, &[u8])]) {
        let mut writer = zip::ZipWriter::new(fs::File::create(path).unwrap());
        for (name, data) in entries {
            writer.start_file(*name, SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated)).unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap();
    }

    #[test]
    fn zip_import_combines_parts_before_analysis_without_writing_destination() {
        let fixture = tempfile::tempdir().unwrap();
        let photo = "Takeout/Google Photos/Photos from 2020/IMG.jpg";
        let sidecar = "Takeout/Google Photos/Photos from 2020/IMG.jpg.json";
        let first = fixture.path().join("takeout-001.zip");
        let second = fixture.path().join("takeout-002.zip");
        archive(&first, &[(photo, b"photo"), ("Takeout/Drive/ignore.txt", b"ignored")]);
        archive(&second, &[(sidecar, br#"{"photoTakenTime":{"timestamp":"1577836800"}}"#)]);
        let originals = [fs::read(&first).unwrap(), fs::read(&second).unwrap()];
        let out = fixture.path().join("library");
        fs::create_dir(&out).unwrap();
        let set = ArchiveSet::open(&[first.clone(), second.clone()], || Ok(())).unwrap();
        assert_eq!(set.bytes, 5 + 45);
        let work = set.extract(&out, || Ok(())).unwrap();
        let source = work.path().join("Google Photos");
        let job = crate::Jobs::default().start().unwrap();
        let plan = crate::analyze(&source, &out, &job, |_| {}).unwrap();
        assert_eq!(plan["photos"], 1);
        assert_eq!(plan["sidecars"], 1);
        assert_eq!(plan["timeline"][0]["year"], "2020");
        assert_eq!(plan["analysis_errors"], 0);
        assert_eq!(fs::read_dir(&out).unwrap().count(), 0);
        assert!(!work.path().join("Takeout/Drive/ignore.txt").exists());
        let declined = crate::export_with_confirmation(&source, &out, "chronological", false,
            |_| panic!("Declined export must not emit progress"), |_| true, |_, _| false, |_| {}).unwrap();
        assert!(declined.is_null());
        assert_eq!(fs::read_dir(&out).unwrap().count(), 0);
        let result = crate::export_with_confirmation(&source, &out, "chronological", false,
            |_| {}, |_| true, |_, _| true, |_| {}).unwrap();
        assert_eq!(result["verified"], 1);
        assert_eq!([fs::read(&first).unwrap(), fs::read(&second).unwrap()], originals);
    }

    #[test]
    fn zip_import_rejects_escape_conflict_and_cancellation() {
        let fixture = tempfile::tempdir().unwrap();
        let first = fixture.path().join("part1.zip");
        let second = fixture.path().join("part2.zip");
        archive(&first, &[("Takeout/Google Photos/../escape.jpg", b"escape")]);
        assert!(ArchiveSet::open(std::slice::from_ref(&first), || Ok(())).is_err());
        archive(&first, &[("Takeout/Google Photos/photo.jpg", b"first")]);
        archive(&second, &[("Takeout/Google Photos/PHOTO.jpg", b"different")]);
        assert!(ArchiveSet::open(&[first.clone(), second], || Ok(())).is_err());
        let set = ArchiveSet::open(&[first], || Ok(())).unwrap();
        let out = fixture.path().join("output");
        fs::create_dir(&out).unwrap();
        assert!(set.extract(&out, || Err(io::Error::other("Cancelled"))).is_err());
        assert!(!fixture.path().join("escape.jpg").exists());
    }
}
