// Independent S21 probes: photo/video/analysis-error counts, no writes, CLI schema unchanged.
use std::{fs, path::{Path, PathBuf}, process::Command, time::{SystemTime, UNIX_EPOCH}};
use takeout_helper::desktop_plan_with_counts;

fn scratch(name: &str) -> PathBuf {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let root = std::env::temp_dir().join(format!("s21-probe-{name}-{}-{nonce}", std::process::id()));
    fs::create_dir(&root).unwrap();
    fs::create_dir_all(root.join("input")).unwrap();
    fs::create_dir_all(root.join("output")).unwrap();
    root
}

fn listing(root: &Path) -> Vec<(PathBuf, usize)> {
    fn walk(dir: &Path, out: &mut Vec<(PathBuf, usize)>) {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if path.is_dir() { walk(&path, out); } else { out.push((path, entry.metadata().unwrap().len() as usize)); }
        }
    }
    let mut out = Vec::new();
    walk(root, &mut out);
    out.sort();
    out
}

fn counts(input: &Path, output: &Path) -> (usize, usize, usize, serde_json::Value) {
    let (report, counts) = desktop_plan_with_counts(input, output, || Ok(()), |_| {}).unwrap();
    (counts.photos, counts.videos, counts.analysis_errors, report)
}

fn write(dir: &Path, name: &str, contents: &[u8]) {
    fs::write(dir.join(name), contents).unwrap();
}

#[test]
fn error_statuses_count_but_missing_metadata_does_not_and_fallback_does_not_hide_errors() {
    let root = scratch("statuses");
    let (input, output) = (root.join("input"), root.join("output"));
    write(&input, "a.jpg", b"no-sidecar");
    write(&input, "b.jpg", b"valid");
    write(&input, "b.jpg.json", br#"{"photoTakenTime":{"timestamp":"1577923200"}}"#);
    write(&input, "c.jpg", b"missing-timestamp");
    write(&input, "c.jpg.json", br#"{"title":"no taken time"}"#);
    write(&input, "d.jpg", b"abc");
    write(&input, "d.jpg.json", br#"{"photoTakenTime":{"timestamp":"notanumber"}}"#);
    write(&input, "e.jpg", b"def");
    write(&input, "e.jpg.json", b"{");
    write(&input, "f.jpg", b"ghi");
    write(&input, "f.jpg.json", &vec![b'{'; 1024 * 1024 + 1]);
    write(&input, "g.jpg", b"jkl");
    write(&input, "g.jpg.json", b"{}");
    #[cfg(unix)]
    let unreadable = {
        use std::os::unix::fs::PermissionsExt;
        let sidecar = input.join("g.jpg.json");
        fs::set_permissions(&sidecar, fs::Permissions::from_mode(0o000)).unwrap();
        usize::from(fs::File::open(sidecar).is_err())
    };
    #[cfg(not(unix))]
    let unreadable = 0;
    let before = listing(&input);
    let (photos, videos, errors, report) = counts(&input, &output);
    assert_eq!((photos, videos, errors), (7, 0, 3 + unreadable));
    let status = |name: &str| report["files"].as_array().unwrap().iter()
        .find(|f| f["path"] == serde_json::json!(name)).unwrap()["capture_status"].clone();
    assert_eq!(status("a.jpg"), "filesystem"); // missing sidecar: fallback, no error
    assert_eq!(status("b.jpg"), "takeout"); // valid sidecar kept, no error
    assert_eq!(status("c.jpg"), "filesystem"); // absent timestamp: fallback, no error
    // Broken sidecars still count even when a fallback date source succeeds.
    assert_eq!(status("d.jpg"), "filesystem");
    assert_eq!(status("e.jpg"), "filesystem");
    assert_eq!(status("f.jpg"), "filesystem");
    assert_eq!(status("g.jpg"), "filesystem");
    assert_eq!(listing(&input), before, "source changed");
    assert_eq!(fs::read_dir(&output).unwrap().count(), 0, "destination not empty");
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn classification_is_case_insensitive_and_totals_stay_consistent_without_writes() {
    let root = scratch("classify");
    let (input, output) = (root.join("input"), root.join("output"));
    for (name, kind) in [("p.JPG", b"a"), ("q.jpg", b"b"), ("r.heic", b"c"), ("s.dng", b"d"),
        ("v1.MOV", b"e"), ("v2.Mp4", b"f"), ("note.txt", b"g")] {
        write(&input, name, kind);
    }
    write(&input, "p.JPG.supplemental-metadata.json", br#"{"photoTakenTime":{"timestamp":"1577923200"}}"#);
    let before = listing(&input);
    let (photos, videos, errors, report) = counts(&input, &output);
    assert_eq!((photos, videos, errors), (4, 2, 0));
    assert_eq!(report["media"], 6);
    assert_eq!(report["sidecars"], 1);
    assert_eq!(photos + videos, report["media"], "counts must cover every media entry");
    assert_eq!(listing(&input), before);
    assert_eq!(fs::read_dir(&output).unwrap().count(), 0);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn empty_source_reports_zero_counts() {
    let root = scratch("empty");
    let (input, output) = (root.join("input"), root.join("output"));
    let (photos, videos, errors, report) = counts(&input, &output);
    assert_eq!((photos, videos, errors), (0, 0, 0));
    assert_eq!(report["media"], 0);
    assert_eq!(fs::read_dir(&output).unwrap().count(), 0);
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn cli_plan_keeps_baseline_schema_without_count_keys() {
    let root = scratch("cli-schema");
    let (input, output) = (root.join("input"), root.join("output"));
    write(&input, "p.jpg", b"abc");
    write(&input, "p.jpg.json", b"{");
    write(&input, "v.mp4", b"def");
    let stdout = Command::new(env!("CARGO_BIN_EXE_takeout-helper"))
        .arg("plan").arg("--input").arg(&input).arg("--output").arg(&output)
        .output().unwrap();
    assert!(stdout.status.success());
    let report: serde_json::Value = serde_json::from_slice(&stdout.stdout).unwrap();
    let top = report.as_object().unwrap();
    for key in ["photos", "videos", "analysis_errors"] {
        assert!(!top.contains_key(key), "CLI plan leaked GUI count key {key}");
    }
    assert_eq!(top["files"][0]["capture_status"], "filesystem"); // error counted, fallback replaced final status
    assert_eq!(fs::read_dir(&output).unwrap().count(), 0);
    fs::remove_dir_all(&root).unwrap();
}
