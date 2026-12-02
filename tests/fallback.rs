#![cfg(all(target_os = "linux", target_env = "gnu"))]

use std::{fs, path::PathBuf, process::Command, time::{SystemTime, UNIX_EPOCH}};
use serde_json::Value;

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
}

#[test]
fn combined_export_without_hard_links_verifies_resumes_and_preserves_conflicts() {
    use std::os::unix::fs::MetadataExt;

    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let root = Fixture(std::env::temp_dir().join(format!("takeout-no-links-{}-{stamp}", std::process::id())));
    fs::create_dir(&root.0).unwrap();
    let shim = root.0.join("no-links.c");
    let lib = root.0.join("no-links.so");
    fs::write(&shim, r#"
#include <errno.h>
int link(const char *from, const char *to) { errno = EOPNOTSUPP; return -1; }
int linkat(int f, const char *from, int t, const char *to, int flags) { errno = EOPNOTSUPP; return -1; }
"#).unwrap();
    let cc = std::env::var_os("CC").unwrap_or_else(|| "cc".into());
    assert!(Command::new(cc).args(["-shared", "-fPIC"]).arg(shim).arg("-o").arg(&lib).status().unwrap().success());

    let input = root.0.join("input");
    let output = root.0.join("output");
    fs::create_dir_all(input.join("Trip")).unwrap();
    let original = input.join("Trip/20200102_photo.jpg");
    let jpeg = b"\xff\xd8\xff\xd9";
    fs::write(&original, jpeg).unwrap();
    let album = output.join("Albums/Trip/20200102_photo.jpg");
    fs::create_dir_all(album.parent().unwrap()).unwrap();
    fs::write(&album, b"preexisting album entry").unwrap();
    let report_path = output.join("takeout-report.json");
    fs::write(&report_path, b"preexisting report").unwrap();
    let binary = env!("CARGO_BIN_EXE_takeout-helper");
    let run = || Command::new(binary).env("LD_PRELOAD", &lib)
        .args(["run", "--copy", "--layout", "both", "--write-capture-date", "--input"])
        .arg(&input).arg("--output").arg(&output).output().unwrap();

    let no_publish_source = root.0.join("no-publish.c");
    let no_publish_lib = root.0.join("no-publish.so");
    fs::write(&no_publish_source, r#"
#define _GNU_SOURCE
#include <errno.h>
#include <dlfcn.h>
#include <sys/syscall.h>
int link(const char *from, const char *to) { errno = EOPNOTSUPP; return -1; }
int linkat(int f, const char *from, int t, const char *to, int flags) { errno = EOPNOTSUPP; return -1; }
long syscall(long number, long a1, long a2, long a3, long a4, long a5, long a6) {
    if (number == SYS_renameat2) { errno = ENOSYS; return -1; }
    long (*next)(long, long, long, long, long, long, long) = dlsym(RTLD_NEXT, "syscall");
    return next(number, a1, a2, a3, a4, a5, a6);
}
"#).unwrap();
    assert!(Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()))
        .args(["-shared", "-fPIC"]).arg(no_publish_source).arg("-ldl").arg("-o")
        .arg(&no_publish_lib).status().unwrap().success());
    let stopped = Command::new(binary).env("LD_PRELOAD", &no_publish_lib)
        .args(["run", "--copy", "--layout", "both", "--write-capture-date", "--input"])
        .arg(&input).arg("--output").arg(&output).output().unwrap();
    assert_eq!(stopped.status.code(), Some(2));
    assert!(stopped.stdout.is_empty());
    fn files(dir: &std::path::Path) -> Vec<PathBuf> {
        fs::read_dir(dir).unwrap().flat_map(|entry| {
            let path = entry.unwrap().path();
            if path.is_dir() { files(&path) } else { vec![path] }
        }).collect()
    }
    for path in files(&output) {
        assert!(path == album || path == report_path || path == output.join("takeout-manifest.sqlite"),
            "Unexpected publication or leftover stage: {path:?}");
    }
    assert_eq!(fs::read(&album).unwrap(), b"preexisting album entry");
    assert_eq!(fs::read(&report_path).unwrap(), b"preexisting report");

    let rejected = run();
    assert_eq!(rejected.status.code(), Some(2));
    assert_eq!(fs::read(&album).unwrap(), b"preexisting album entry");
    assert_eq!(fs::read(&report_path).unwrap(), b"preexisting report");
    // Remove only the test-owned conflict; resume must reuse the already published canonical copy.
    fs::remove_file(&album).unwrap();
    let resumed = run();
    assert!(resumed.status.success(), "{}", String::from_utf8_lossy(&resumed.stderr));
    let report: Value = serde_json::from_slice(&resumed.stdout).unwrap();
    assert_eq!(report["copied"], 0);
    assert_eq!(report["reused"], 1);
    assert_eq!(report["linked"], 0);
    assert_eq!(report["copied_album_entries"], 1);
    assert_eq!(fs::read(output.join("takeout-report-2.json")).unwrap(), resumed.stdout);
    let canonical = output.join(report["files"][0]["chronological_copy"].as_str().unwrap());
    let final_bytes = fs::read(&canonical).unwrap();
    assert_ne!(final_bytes, jpeg);
    assert_eq!(fs::read(&album).unwrap(), final_bytes);
    let inode = |path| fs::metadata(path).unwrap().ino();
    assert_ne!(inode(&canonical), inode(&album));
    let before = [inode(&canonical), inode(&album)];
    let repeated = run();
    assert!(repeated.status.success());
    let report: Value = serde_json::from_slice(&repeated.stdout).unwrap();
    assert_eq!(report["reused"], 1);
    assert_eq!(report["reused_album_entries"], 1);
    assert_eq!([inode(&canonical), inode(&album)], before);
    assert_eq!(fs::read(&original).unwrap(), jpeg);
    assert_eq!(fs::read(&report_path).unwrap(), b"preexisting report");
    let verified = Command::new(binary).args(["verify", "--output"]).arg(&output).output().unwrap();
    assert!(verified.status.success());
    assert_eq!(serde_json::from_slice::<Value>(&verified.stdout).unwrap()["ok"], 2);
}
