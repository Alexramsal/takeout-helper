use crate::plan;
use serde_json::{json, Value};
use std::{
    fs::{self, File, OpenOptions},
    io,
    path::{Component, Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub fn run(input: &Path, output: &Path) -> io::Result<Value> {
    let input = input.canonicalize()?;
    let output = resolve_output(output)?;
    if output.starts_with(&input) || input.starts_with(&output) {
        return Err(io::Error::other("Input and output directories must not overlap"));
    }
    let mut report = plan::scan(&input, &output)?;
    let files = report["files"].as_array().expect("inventory contains files");
    for (index, item) in files.iter().enumerate() {
        let source = join_relative(&input, item["path"].as_str().expect("inventory path"))?;
        let destination = join_relative(
            &output,
            item["proposed_destination"].as_str().expect("inventory destination"),
        )?;
        let parent = destination.parent().expect("destination has parent");
        let result = ensure_destination_directory(&output, parent).and_then(|()| {
            copy_verified(&source, &destination, item["sha256"].as_str().expect("inventory hash"))
        });
        if let Err(error) = result {
            return Err(io::Error::new(error.kind(), format!(
                "{}: {error} ({index} earlier copies published)", destination.display()
            )));
        }
    }
    report["copied"] = json!(files.len());
    Ok(report)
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

fn join_relative(root: &Path, relative: &str) -> io::Result<PathBuf> {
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

impl Drop for StagedCopy {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn copy_verified(source: &Path, destination: &Path, expected_hash: &str) -> io::Result<()> {
    match fs::symlink_metadata(destination) {
        Ok(_) => return Err(io::Error::new(io::ErrorKind::AlreadyExists, "Destination already exists")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map_err(io::Error::other)?.as_nanos();
    let temp_path = destination.with_file_name(format!(".takeout-{}-{stamp}.partial", std::process::id()));
    let mut temporary = OpenOptions::new().write(true).create_new(true).open(&temp_path)?;
    let staged = StagedCopy(temp_path);
    let copied = io::copy(&mut File::open(source)?, &mut temporary)
        .and_then(|_| temporary.sync_all());
    drop(temporary);
    copied?;
    if plan::hash_file(&staged.0)?.0 != expected_hash {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "Copy SHA-256 does not match the plan"));
    }
    // Same-directory hard link publishes atomically without replacing an existing entry.
    fs::hard_link(&staged.0, destination)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_mismatch_never_publishes_and_cleans_up() {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("takeout-mismatch-{}-{stamp}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let source = root.join("source.jpg");
        let destination = root.join("destination.jpg");
        fs::write(&source, b"changed since planning").unwrap();
        let result = copy_verified(
            &source,
            &destination,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        );
        let remaining = fs::read_dir(&root).unwrap().count();
        let published = destination.exists();
        let original = fs::read(source).unwrap();
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert!(!published);
        assert_eq!(remaining, 1);
        assert_eq!(original, b"changed since planning");
    }
}
