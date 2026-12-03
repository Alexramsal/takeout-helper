use std::{
    collections::{BTreeMap, HashMap},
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

pub(crate) struct ExtractionProgress<'a> {
    pub(crate) done: u64,
    pub(crate) total: u64,
    pub(crate) files_done: usize,
    pub(crate) files_total: usize,
    pub(crate) part: &'a str,
    pub(crate) folder: &'a Path,
    pub(crate) working_folder: &'a Path,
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

pub(crate) fn workspace_parent(destination: &Path) -> io::Result<PathBuf> {
    let destination = destination.canonicalize()?;
    let parent = destination.parent().ok_or_else(|| invalid("Choose a destination folder below the disk root."))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if fs::metadata(parent)?.dev() != fs::metadata(&destination)?.dev() {
            return Err(invalid("Choose a folder inside the destination disk, not its mount point."));
        }
    }
    Ok(parent.to_owned())
}

pub(crate) fn clean_workspace(work: TempDir) -> io::Result<()> {
    let path = work.path().display().to_string();
    work.close().map_err(|error| io::Error::new(error.kind(), format!("Cannot clean temporary folder {path}: {error}")))
}

// Leave room for the export date prefix and collision suffixes on 255-byte filesystems.
const ZIP_FILENAME_LIMIT: usize = 220;

fn shorten_filenames(entries: &mut [(usize, usize, PathBuf, u64)],
    occupied: &mut HashMap<String, (String, bool)>, check: &impl Fn() -> io::Result<()>) -> io::Result<()> {
    fn name(path: &Path) -> &str { path.file_name().unwrap().to_str().unwrap() }
    fn split(name: &str) -> (&str, &'static str) {
        for suffix in [".supplemental-metadata.json", ".json"] {
            if let Some(base) = name.strip_suffix(suffix).filter(|base| !base.is_empty()) {
                return (base, suffix);
            }
        }
        (name, "")
    }
    let mut groups = BTreeMap::<PathBuf, Vec<(usize, &str)>>::new();
    // Group across all ZIP parts, even when only the sidecar exceeds the limit.
    for (index, (_, _, path, _)) in entries.iter().enumerate() {
        check()?;
        let (base, suffix) = split(name(path));
        groups.entry(path.with_file_name(base)).or_default().push((index, suffix));
    }
    for (base, members) in groups {
        check()?;
        let filename = name(&base);
        let budget = ZIP_FILENAME_LIMIT - members.iter().map(|(_, suffix)| suffix.len()).max().unwrap();
        if filename.len() <= budget { continue; }
        let (stem, extension) = filename.rfind('.').filter(|&i| i > 0 && filename.len() - i <= 16)
            .map_or((filename, ""), |i| filename.split_at(i));
        let mut serial = 1;
        loop {
            let tag = format!("-short-{serial}");
            let mut end = stem.len().min(budget - tag.len() - extension.len());
            while !stem.is_char_boundary(end) { end -= 1; }
            let short = format!("{}{tag}{extension}", &stem[..end]);
            let candidates: Vec<_> = members.iter().map(|(index, suffix)| {
                let path = base.with_file_name(format!("{short}{suffix}"));
                let key = path.strip_prefix("Google Photos").unwrap().to_str().unwrap()
                    .replace(std::path::MAIN_SEPARATOR, "/").nfc().collect::<String>().to_lowercase();
                (*index, path, key)
            }).collect();
            if candidates.iter().all(|(_, _, key)| !occupied.contains_key(key)) {
                for (index, path, key) in candidates {
                    occupied.insert(key, (String::new(), false));
                    entries[index].2 = path;
                }
                break;
            }
            check()?;
            serial += 1;
        }
    }
    Ok(())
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
                let Some((root, relative)) = raw.strip_prefix("Takeout/").unwrap_or(&raw).split_once('/') else { continue };
                let root = root.replace(['\u{a0}', '\u{202f}'], " ");
                let root = root.nfc().collect::<String>().to_lowercase();
                if !matches!(root.as_str(), "google photos" | "google fotos" | "google foto"
                    | "fotky google" | "google фото" | "google снимки" | "google fotoğraflar") {
                    continue;
                }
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
        shorten_filenames(&mut set.entries, &mut names, &check)?;
        Ok(set)
    }

    pub(crate) fn extract(mut self, destination: &Path, check: impl Fn() -> io::Result<()>,
        mut progress: impl FnMut(&ExtractionProgress<'_>)) -> io::Result<TempDir> {
        let temp = workspace_parent(destination)?;
        let available = fs2::available_space(&temp)?;
        if self.bytes > available {
            return Err(invalid(format!("Not enough space in {}: {} bytes required, {available} bytes free. Free space and try again.", temp.display(), self.bytes)));
        }
        check()?;
        let mut builder = tempfile::Builder::new();
        builder.prefix(".takeout-work-");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(fs::Permissions::from_mode(0o700));
        }
        let work = builder.tempdir_in(&temp).map_err(|error| io::Error::new(error.kind(),
            format!("Cannot create a working folder in {}: {error}. Choose a destination with a writable parent.", temp.display())))?;
        let result = (|| -> io::Result<()> {
            let mut buffer = [0; 64 * 1024];
            let files_total = self.entries.len();
            let mut done = 0;
            let mut last_update = std::time::Instant::now();
            for (files_done, (archive, index, relative, size)) in self.entries.into_iter().enumerate() {
                check()?;
                let part = &self.parts[archive].0;
                let folder = relative.parent().unwrap();
                let mut update = ExtractionProgress { done, total: self.bytes, files_done, files_total,
                    part, folder, working_folder: work.path() };
                if files_done == 0 { progress(&update); }
                (|| -> io::Result<()> {
                    let mut input = self.archives[archive].by_index(index)?;
                    fs::create_dir_all(work.path().join(folder))
                        .map_err(|error| io::Error::other(format!("Cannot create folder {}: {error}", folder.display())))?;
                    let mut output = OpenOptions::new().write(true).create_new(true).open(work.path().join(&relative))?;
                    let mut remaining = size;
                    loop {
                        check()?;
                        let read = input.read(&mut buffer)?;
                        if read == 0 { break; }
                        remaining = remaining.checked_sub(read as u64).ok_or_else(|| invalid("A ZIP entry exceeded its declared size."))?;
                        output.write_all(&buffer[..read])?;
                        done += read as u64;
                        if last_update.elapsed().as_millis() >= 200 && done < self.bytes {
                            update.done = done;
                            progress(&update);
                            last_update = std::time::Instant::now();
                        }
                    }
                    if remaining != 0 { return Err(invalid("A ZIP entry ended before its declared size.")); }
                    output.flush()?;
                    // ZIP timestamps have no timezone; interpret the fallback timestamp as UTC.
                    if let Some(timestamp) = input.last_modified().and_then(|date| time::PrimitiveDateTime::try_from(date).ok()) {
                        output.set_modified(std::time::SystemTime::from(timestamp.assume_utc()))?;
                    }
                    Ok(())
                })().map_err(|error| io::Error::new(error.kind(), format!("{part}: {}: {error}", relative.display())))?;
                if files_done + 1 == files_total || last_update.elapsed().as_millis() >= 200 {
                    update.done = done;
                    update.files_done = files_done + 1;
                    progress(&update);
                    last_update = std::time::Instant::now();
                }
            }
            check()
        })();
        match result {
            Ok(()) => Ok(work),
            Err(error) => {
                clean_workspace(work).map_err(|cleanup| io::Error::new(cleanup.kind(), format!("{error}; {cleanup}")))?;
                Err(error)
            }
        }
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
        let mut updates = Vec::new();
        let work = set.extract(&out, || Ok(()), |event| {
            updates.push((event.done, event.total, event.files_done, event.files_total));
            assert_eq!(event.working_folder.parent(), out.canonicalize().unwrap().parent());
        }).unwrap();
        assert_eq!(updates.first(), Some(&(0, 50, 0, 2)));
        assert_eq!(updates.last(), Some(&(50, 50, 2, 2)));
        assert!(updates.windows(2).all(|pair| pair[0].0 <= pair[1].0 && pair[0].2 <= pair[1].2));
        let source = work.path().join("Google Photos");
        let job = crate::Jobs::default().start().unwrap();
        let plan = crate::analyze(&source, &out, &job, |_| {}).unwrap();
        assert_eq!(plan["photos"], 1);
        assert_eq!(plan["sidecars"], 1);
        assert_eq!(plan["timeline"][0]["year"], "2020");
        assert_eq!(plan["analysis_errors"], 0);
        assert_eq!(fs::read_dir(&out).unwrap().count(), 0);
        assert!(!work.path().join("Takeout/Drive/ignore.txt").exists());
        let declined = crate::export_with_confirmation(&source, &out, "chronological", false, true,
            |_| panic!("Declined export must not emit progress"), |_| true, |_, _| false, |_| {}).unwrap();
        assert!(declined.is_null());
        assert_eq!(fs::read_dir(&out).unwrap().count(), 0);
        let result = crate::export_with_confirmation(&source, &out, "chronological", false, true,
            |_| {}, |_| true, |_, _| true, |_| {}).unwrap();
        assert_eq!(result["verified"], 1);
        let published = out.join("2020/01/2020-01-01_00-00-00_IMG.jpg");
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            assert_eq!(fs::metadata(source.join("Photos from 2020/IMG.jpg")).unwrap().ino(),
                fs::metadata(&published).unwrap().ino());
        }
        clean_workspace(work).unwrap();
        assert_eq!(fs::read(published).unwrap(), b"photo");
        assert_eq!([fs::read(&first).unwrap(), fs::read(&second).unwrap()], originals);
    }

    #[test]
    fn long_zip_names_keep_sidecars_paired_across_parts_and_export() {
        let fixture = tempfile::tempdir().unwrap();
        let album = "Takeout/Google Fotos/Fotos del 2022";
        let common = "Remasterizado memespañol ".repeat(9);
        let names = ['a', 'b'].map(|tail| format!("{album}/{common}{tail}.mp4"));
        let metadata = names.each_ref().map(|name| format!("{name}.supplemental-metadata.json"));
        let first = fixture.path().join("takeout-008.zip");
        let second = fixture.path().join("takeout-009.zip");
        archive(&first, &[(&names[0], b"video-a"), (&names[1], b"video-b"),
            (&format!("{album}/short.mp4"), b"short")]);
        archive(&second, &[(&metadata[0], br#"{"photoTakenTime":{"timestamp":"1640995200"}}"#),
            (&metadata[1], br#"{"photoTakenTime":{"timestamp":"1672531200"}}"#)]);
        let originals = [&first, &second].map(|path| fs::read(path).unwrap());
        let out = fixture.path().join("library");
        fs::create_dir(&out).unwrap();
        let work = ArchiveSet::open(&[first.clone(), second.clone()], || Ok(())).unwrap()
            .extract(&out, || Ok(()), |_| {}).unwrap();
        let source = work.path().join("Google Photos");
        let folder = source.join("Fotos del 2022");
        assert_eq!(fs::read(folder.join("short.mp4")).unwrap(), b"short");
        for entry in fs::read_dir(folder).unwrap() {
            assert!(entry.unwrap().file_name().to_str().unwrap().len() <= 220);
        }
        assert_eq!(fs::read_dir(&out).unwrap().count(), 0);
        let result = crate::export_with_confirmation(&source, &out, "chronological", false, true,
            |_| {}, |_| true, |_, _| true, |_| {}).unwrap();
        assert_eq!(result["verified"], 3);
        for (year, expected) in [("2022", b"video-a"), ("2023", b"video-b")] {
            let files = fs::read_dir(out.join(year).join("01")).unwrap()
                .map(|entry| fs::read(entry.unwrap().path()).unwrap()).collect::<Vec<_>>();
            assert!(files.iter().any(|bytes| bytes == expected));
        }
        assert_eq!([&first, &second].map(|path| fs::read(path).unwrap()), originals);
    }

    #[test]
    fn zip_import_merges_localized_roots_without_renaming_originals() {
        let fixture = tempfile::tempdir().unwrap();
        let photo = "Fotos de 2020/IMG.jpg";
        let first = fixture.path().join("takeout-001(1).zip");
        let second = fixture.path().join("takeout-002 (1).ZIP");
        archive(&first, &[(&format!("Takeout/Google Fotos/{photo}"), b"photo")]);
        archive(&second, &[(&format!("google photos/{photo}.json"), br#"{"photoTakenTime":{"timestamp":"1577836800"}}"#)]);
        let originals = [&first, &second].map(|p| fs::read(p).unwrap());
        let out = fixture.path().join("library");
        fs::create_dir(&out).unwrap();
        let set = ArchiveSet::open(&[first.clone(), second.clone()], || Ok(())).unwrap();
        let work = set.extract(&out, || Ok(()), |_| {}).unwrap();
        let job = crate::Jobs::default().start().unwrap();
        let plan = crate::analyze(&work.path().join("Google Photos"), &out, &job, |_| {}).unwrap();
        assert_eq!(plan["photos"], 1);
        assert_eq!(plan["sidecars"], 1);
        assert_eq!(plan["timeline"][0]["year"], "2020");
        assert_eq!(plan["album_entries"], 0);
        assert_eq!(fs::read_dir(&out).unwrap().count(), 0);
        assert_eq!([&first, &second].map(|p| fs::read(p).unwrap()), originals);
    }

    #[test]
    fn zip_import_recognizes_more_localized_product_roots() {
        let fixture = tempfile::tempdir().unwrap();
        let zip = fixture.path().join("takeout.zip");
        let out = fixture.path().join("library");
        fs::create_dir(&out).unwrap();
        for (root, photo) in [
            ("Takeout/Google Foto", "italian.jpg"),
            ("Takeout/Google\u{a0}Fotos", "catalan.jpg"),
            ("Google\u{a0}Photos", "french.jpg"),
            ("Google Fotos", "portuguese.jpg"),
            ("Takeout/GOOGLE FOTOS", "german.jpg"),
            ("Fotky Google", "slovak.jpg"),
            ("Takeout/GOOGLE ФОТО", "russian.jpg"),
            ("Google Снимки", "bulgarian.jpg"),
            ("Takeout/Google Fotog\u{306}raflar", "turkish.jpg"),
        ] {
            archive(&zip, &[
                (&format!("{root}/{photo}"), b"photo"),
                ("Takeout/Drive/ignore.jpg", b"ignore"),
                ("Takeout/Google Foto backup/ignore.jpg", b"ignore"),
            ]);
            let set = ArchiveSet::open(std::slice::from_ref(&zip), || Ok(()))
                .unwrap_or_else(|err| panic!("{root}: {err}"));
            assert_eq!(set.bytes, 5, "{root}");
            let work = set.extract(&out, || Ok(()), |_| {}).unwrap();
            let product = work.path().join("Google Photos");
            assert_eq!(fs::read(product.join(photo)).unwrap(), b"photo", "{root}");
            assert_eq!(fs::read_dir(product).unwrap().count(), 1, "{root}");
        }
        assert_eq!(fs::read_dir(out).unwrap().count(), 0);
    }

    #[test]
    fn cancelling_after_a_partial_write_cleans_only_the_owned_workspace() {
        let fixture = tempfile::tempdir().unwrap();
        let zip = fixture.path().join("part.zip");
        archive(&zip, &[("Google Photos/photo.jpg", &vec![7; 256 * 1024])]);
        let original = fs::read(&zip).unwrap();
        let library = fixture.path().join("library");
        fs::create_dir(&library).unwrap();
        fs::write(library.join("keep.jpg"), b"keep").unwrap();
        let unrelated = fixture.path().join(".takeout-work-stale");
        fs::create_dir(&unrelated).unwrap();
        fs::write(unrelated.join("old.bin"), b"prior import").unwrap();
        let path = std::cell::RefCell::new(None::<PathBuf>);
        let jobs = crate::Jobs::default();
        let job = jobs.start().unwrap();
        let set = ArchiveSet::open(&[zip.clone()], || job.check()).unwrap();
        let result = set.extract(&library, || {
            if path.borrow().as_ref().is_some_and(|p| {
                fs::metadata(p.join("Google Photos/photo.jpg")).is_ok_and(|m| m.len() > 0)
            }) { jobs.cancel(); }
            job.check()
        }, |event| *path.borrow_mut() = Some(event.working_folder.to_owned()));
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::Interrupted);
        assert!(!path.into_inner().unwrap().exists());
        assert_eq!(fs::read(zip).unwrap(), original);
        assert_eq!(fs::read(library.join("keep.jpg")).unwrap(), b"keep");
        assert_eq!(fs::read(unrelated.join("old.bin")).unwrap(), b"prior import");
        assert_eq!(fs::read_dir(library).unwrap().count(), 1);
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
        assert!(set.extract(&out, || Err(io::Error::other("Cancelled")), |_| {}).is_err());
        assert!(!fixture.path().join("escape.jpg").exists());
    }
}
