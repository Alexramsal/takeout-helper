use std::fs;
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use takeout_helper::{copy, verify};
use copy::{CopyBoundary, Layout};

struct Fixture(PathBuf);
impl Fixture {
    fn new(tag: &str) -> (Self, PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!("pause-probe-{}-{}", tag, std::process::id()));
        let input = root.join("in");
        let output = root.join("out");
        fs::create_dir_all(&input).unwrap();
        (Fixture(root), input, output)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
}

fn write(path: &Path, bytes: &[u8]) { fs::write(path, bytes).unwrap(); }

fn tree(output: &Path) -> Vec<String> {
    let mut out = Vec::new();
    fn walk(dir: &Path, prefix: &str, out: &mut Vec<String>) {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let rel = format!("{}{}", prefix, entry.file_name().to_string_lossy());
            if entry.file_type().unwrap().is_dir() {
                walk(&entry.path(), &format!("{rel}/"), out);
            } else {
                out.push(rel);
            }
        }
    }
    if output.exists() { walk(output, "", &mut out); }
    out.sort();
    out
}

#[test]
fn pause_at_first_boundary_publishes_nothing() {
    let (_f, input, output) = Fixture::new("first");
    write(&input.join("a.jpg"), b"one");
    write(&input.join("b.jpg"), b"two");
    write(&input.join("c.jpg"), b"three");
    let result = copy::run_with_checkpoints(&input, &output, &Layout::Chronological, false,
        |b| !matches!(b, CopyBoundary::BeforeEntry)).unwrap();
    assert!(result.is_none(), "pause must return None");
    assert!(!output.join("takeout-report.json").exists());
    let published = tree(&output);
    assert!(published.is_empty(), "no publication before first entry: {published:?}");
    // Source untouched.
    assert_eq!(fs::read(input.join("a.jpg")).unwrap(), b"one");
}

#[test]
fn pause_before_report_keeps_copies_resume_reuses_all_without_overwrite() {
    let (f, input, output) = Fixture::new("report");
    write(&input.join("a.jpg"), b"aa");
    write(&input.join("b.jpg"), b"bb");
    write(&input.join("c.jpg"), b"cc");
    let paused = copy::run_with_checkpoints(&input, &output, &Layout::Chronological, false,
        |b| matches!(b, CopyBoundary::BeforeEntry)).unwrap();
    assert!(paused.is_none());
    assert!(!output.join("takeout-report.json").exists(), "no report after pause");
    let (partial, clean) = verify::run(&output).unwrap();
    assert!(clean);
    assert_eq!(partial["ok"], 3);
    let mtime = |p: &Path| fs::metadata(p).unwrap().modified().unwrap();
    let paths: Vec<PathBuf> = partial["files"].as_array().unwrap().iter()
        .map(|e| output.join(e["destination"].as_str().unwrap())).collect();
    let before: Vec<_> = paths.iter().map(|p| (mtime(p), fs::read(p).unwrap())).collect();

    // Resume: everything reused, nothing rewritten.
    let resumed = copy::run_with_checkpoints(&input, &output, &Layout::Chronological, false,
        |_| true).unwrap().unwrap();
    assert_eq!(resumed["copied"], 0);
    assert_eq!(resumed["reused"], 3);
    assert!(output.join("takeout-report.json").exists());
    let after: Vec<_> = paths.iter().map(|p| (mtime(p), fs::read(p).unwrap())).collect();
    assert_eq!(before, after, "completed copies must not be touched on resume");
    let (final_v, clean) = verify::run(&output).unwrap();
    assert!(clean);
    assert_eq!(final_v["ok"], 3);
    drop(f);
}

#[test]
fn tampered_paused_copy_resume_rejects_and_preserves_bytes() {
    let (f, input, output) = Fixture::new("tamper");
    write(&input.join("a.jpg"), b"alpha");
    write(&input.join("b.jpg"), b"beta");
    let mut calls = 0;
    let paused = copy::run_with_checkpoints(&input, &output, &Layout::Chronological, false, |_| {
        calls += 1;
        calls < 2 // stop before second publication
    }).unwrap();
    assert!(paused.is_none());
    let (partial, clean) = verify::run(&output).unwrap();
    assert!(clean);
    assert_eq!(partial["ok"], 1);
    let victim = output.join(partial["files"][0]["destination"].as_str().unwrap());
    write(&victim, b"TAMPERED");
    let source_a = input.join("a.jpg");
    let source_b = input.join("b.jpg");

    let resumed = copy::run_with_checkpoints(&input, &output, &Layout::Chronological, false, |_| true);
    assert!(resumed.is_err(), "changed destination must be rejected");
    assert!(!output.join("takeout-report.json").exists(), "failed run publishes no report");
    assert_eq!(fs::read(&victim).unwrap(), b"TAMPERED", "reject must not overwrite");
    assert_eq!(fs::read(&source_a).unwrap(), b"alpha");
    assert_eq!(fs::read(&source_b).unwrap(), b"beta");

    // Restore byte-exact content: resume succeeds without recopying the restored entry.
    write(&victim, b"alpha");
    let resumed = copy::run_with_checkpoints(&input, &output, &Layout::Chronological, false, |_| true).unwrap().unwrap();
    assert_eq!(resumed["copied"], 1);
    assert_eq!(resumed["reused"], 1);
    let (final_v, clean) = verify::run(&output).unwrap();
    assert!(clean);
    assert_eq!(final_v["ok"], 2);
    drop(f);
}

#[test]
fn combined_pause_between_canonical_and_link_then_resume() {
    let (f, input, output) = Fixture::new("combo1");
    fs::create_dir(input.join("Trip")).unwrap();
    write(&input.join("Trip").join("p1.jpg"), b"same-bytes");
    let mut calls = 0;
    let paused = copy::run_with_checkpoints(&input, &output, &Layout::Both, false, |_| {
        calls += 1;
        calls < 2 // stop before the album link
    }).unwrap();
    assert!(paused.is_none());
    assert!(!output.join("takeout-report.json").exists());
    let (partial, clean) = verify::run(&output).unwrap();
    assert!(clean);
    assert_eq!(partial["ok"], 1, "only canonical published");
    let chrono_path = output.join(partial["files"][0]["destination"].as_str().unwrap());
    #[cfg(unix)]
    let canonical_ino = fs::metadata(&chrono_path).unwrap().ino();
    assert!(!chrono_path.is_dir());
    drop(partial);

    let resumed = copy::run_with_checkpoints(&input, &output, &Layout::Both, false, |_| true).unwrap().unwrap();
    assert_eq!(resumed["layout"], "both");
    assert_eq!(resumed["copied"], 0, "canonical reused");
    assert_eq!(resumed["linked"], 1);
    let (final_v, clean) = verify::run(&output).unwrap();
    assert!(clean);
    assert_eq!(final_v["ok"], 2);
    let album: Vec<_> = final_v["files"].as_array().unwrap().iter()
        .map(|e| output.join(e["destination"].as_str().unwrap()))
        .filter(|p| p.parent().unwrap().file_name().map(|n| n == "Trip").unwrap_or(false))
        .collect();
    assert_eq!(album.len(), 1);
    #[cfg(unix)]
    assert_eq!(fs::metadata(&album[0]).unwrap().ino(), canonical_ino,
        "album entry must link to the canonical copy");
    assert_eq!(fs::read(input.join("Trip/p1.jpg")).unwrap(), b"same-bytes");
    drop(f);
}
