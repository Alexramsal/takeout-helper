//! Scratch verification probes for S20 (read-only verifier). Scratch-only.
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};
use takeout_helper::copy::{self, Layout};

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
}

fn fixture(tag: &str) -> (PathBuf, PathBuf, PathBuf) {
    let root = std::env::temp_dir().join(format!("s20-probe-{tag}-{}-{}", std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()));
    let input = root.join("source");
    let output = root.join("destination");
    fs::create_dir_all(input.join("Trip")).unwrap();
    fs::create_dir(&output).unwrap();
    fs::write(input.join("Trip/a.jpg"), b"abc").unwrap();
    fs::write(input.join("Trip/b.jpg"), b"xyz").unwrap();
    (root, input, output)
}

#[test]
fn desktop_report_bytes_match_cli_stdout_and_occupied_names_are_kept() {
    let binary = env!("CARGO_BIN_EXE_takeout-helper");
    // Same absolute paths for both runs so the embedded input/output strings match.
    let (root1, input1, output1) = fixture("cli");
    let _fixture = Fixture(root1.clone());
    let stdout = Command::new(binary).args(["run", "--copy", "--input", input1.to_str().unwrap(),
        "--output", output1.to_str().unwrap()]).output().unwrap();
    assert!(stdout.status.success(), "CLI run failed: {}", String::from_utf8_lossy(&stdout.stderr));
    let library_report = fs::read(output1.join("takeout-report.json")).unwrap();
    assert_eq!(stdout.stdout, library_report, "library report must equal CLI stdout");
    fs::remove_dir_all(&output1).unwrap();
    fs::create_dir(&output1).unwrap();

    let report = copy::run(&input1, &output1, Layout::Chronological, false).unwrap();
    let external = root1.join("reports");
    fs::create_dir(&external).unwrap();
    fs::write(external.join("takeout-report.json"), b"one").unwrap();
    fs::write(external.join("takeout-report-2.json"), b"two").unwrap();
    fs::write(external.join("takeout-report-3.json"), b"three").unwrap();
    let saved = copy::persist_report(&external, &report).unwrap();
    assert!(saved.ends_with("takeout-report-4.json"), "got {:?}", saved);
    assert_eq!(fs::read(external.join("takeout-report.json")).unwrap(), b"one");
    assert_eq!(fs::read(external.join("takeout-report-2.json")).unwrap(), b"two");
    assert_eq!(fs::read(external.join("takeout-report-3.json")).unwrap(), b"three");
    assert_eq!(fs::read(&saved).unwrap(), stdout.stdout, "desktop report must equal CLI stdout bytes");

    // symlink occupying the base name is preserved, never followed or replaced
    let linked = root1.join("linked-reports");
    fs::create_dir(&linked).unwrap();
    fs::write(root1.join("outside.txt"), b"outside").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(root1.join("outside.txt"), linked.join("takeout-report.json")).unwrap();
    let saved2 = copy::persist_report(&linked, &report).unwrap();
    #[cfg(unix)]
    assert!(saved2.ends_with("takeout-report-2.json"), "got {:?}", saved2);
    assert_eq!(fs::read(saved2).unwrap(), stdout.stdout);
    #[cfg(unix)]
    assert!(fs::symlink_metadata(linked.join("takeout-report.json")).unwrap().file_type().is_symlink());
    assert_eq!(fs::read(root1.join("outside.txt")).unwrap(), b"outside");

    // no staging leftovers in any touched directory; sources intact
    for dir in [&external, &output1] {
        for entry in fs::read_dir(dir).unwrap() {
            let name = entry.unwrap().file_name().to_string_lossy().into_owned();
            assert!(!name.ends_with(".partial"), "staging leftover {name} in {}", dir.display());
        }
    }
    assert_eq!(fs::read(input1.join("Trip/a.jpg")).unwrap(), b"abc");
    assert_eq!(fs::read(input1.join("Trip/b.jpg")).unwrap(), b"xyz");
}
