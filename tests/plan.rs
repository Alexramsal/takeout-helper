use std::{fs, path::PathBuf, process::Command, time::SystemTime};

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn set_modified(path: &std::path::Path, modified: SystemTime) {
    fs::File::options().write(true).open(path).unwrap()
        .set_times(fs::FileTimes::new().set_modified(modified)).unwrap();
}

#[test]
fn plan_reports_media_sidecars_and_duplicates_without_writes() {
    let id = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
    let fixture = Fixture(std::env::temp_dir().join(format!("takeout-plan-{}-{id}", std::process::id())));
    let input = fixture.0.join("Takeout");
    let output = fixture.0.join("Fotos");
    let album = input.join("Album");
    fs::create_dir_all(&album).unwrap();
    let files: [(&str, &[u8]); 6] = [
        ("a.jpg", b"abc"),
        ("a.jpg.json", br#"{"photoTakenTime":{"timestamp":"1577881800"}}"#),
        ("b.jpg", b"abc"),
        ("c.MP4", b"video"),
        ("c.MP4.supplemental-metadata.json", b"not json"),
        ("other.json", b"{}"),
    ];
    for (name, bytes) in files {
        fs::write(album.join(name), bytes).unwrap();
        set_modified(&album.join(name), SystemTime::UNIX_EPOCH);
    }

    let result = Command::new(env!("CARGO_BIN_EXE_takeout-helper"))
        .args(["plan", "--input"])
        .arg(&input)
        .arg("--output")
        .arg(&output)
        .output()
        .unwrap();
    assert!(result.status.success());
    assert!(result.stderr.is_empty());
    let json: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(json["media"], 3);
    assert_eq!(json["sidecars"], 3);
    assert_eq!(json["unpaired_media"], 1);
    assert_eq!(json["duplicate_files"], 1);
    assert_eq!(json["media_bytes"], 11);
    assert_eq!(json["files"][0]["sha256"], "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    assert_eq!(json["files"][0]["sidecar"], "Album/a.jpg.json");
    assert_eq!(json["files"][1]["duplicate_of"], "Album/a.jpg");
    assert!(json["files"][1]["sidecar"].is_null());
    assert_eq!(json["files"][2]["sidecar"], "Album/c.MP4.supplemental-metadata.json");
    assert_eq!(json["files"][0]["capture_timestamp"], 1577881800);
    assert_eq!(json["files"][0]["capture_status"], "takeout");
    assert!(json["files"][1]["capture_timestamp"].is_null());
    assert_eq!(json["files"][1]["capture_status"], "missing_sidecar");
    assert!(json["files"][2]["capture_timestamp"].is_null());
    assert_eq!(json["files"][2]["capture_status"], "invalid_sidecar");
    assert_eq!(json["files"][0]["proposed_destination"], "2020/01/2020-01-01_12-30-00_a.jpg");
    assert_eq!(json["files"][1]["proposed_destination"], "date-unknown/b.jpg");
    assert_eq!(json["files"][2]["proposed_destination"], "date-unknown/c.MP4");
    assert!(!output.exists());
    assert_eq!(fs::read_dir(&input).unwrap().count(), 1);
    assert_eq!(fs::read_dir(&album).unwrap().count(), files.len());
    for (name, bytes) in files {
        assert_eq!(fs::read(album.join(name)).unwrap(), bytes);
    }
}

#[test]
fn run_without_copy_refuses_before_creating_output() {
    let id = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
    let fixture = Fixture(std::env::temp_dir().join(format!("takeout-refuse-{}-{id}", std::process::id())));
    fs::create_dir(&fixture.0).unwrap();
    let output = fixture.0.join("Fotos");
    let result = Command::new(env!("CARGO_BIN_EXE_takeout-helper"))
        .args(["run", "--input"])
        .arg(&fixture.0)
        .arg("--output")
        .arg(&output)
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(2));
    assert!(result.stdout.is_empty());
    assert!(String::from_utf8_lossy(&result.stderr).contains("Refusing to run without --copy"));
    assert!(!output.exists());
}

#[test]
fn plan_previews_albums_and_disambiguates_paths_without_writes() {
    let id = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "takeout-albums-{}-{id}",
        std::process::id()
    )));
    let input = fixture.0.join("Takeout");
    let output = fixture.0.join("Fotos");
    let photos = input.join("Google Photos");
    let sources = [
        ("Photos from 2020/a.jpg", b"abc"),
        ("Trip/a.jpg", b"abc"),
        ("Trip/nested/a.jpg", b"abc"),
        ("Trip/nested/b/a.jpg", b"abc"),
    ];
    for (name, bytes) in sources {
        let path = photos.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, bytes).unwrap();
        set_modified(&path, SystemTime::UNIX_EPOCH);
    }
    fs::create_dir(&output).unwrap();
    fs::write(output.join("keep.txt"), b"unchanged").unwrap();

    let run_plan = || {
        let result = Command::new(env!("CARGO_BIN_EXE_takeout-helper"))
            .args(["plan", "--input"])
            .arg(&input)
            .arg("--output")
            .arg(&output)
            .output()
            .unwrap();
        assert!(result.status.success());
        assert!(result.stderr.is_empty());
        result.stdout
    };
    let report = run_plan();
    assert_eq!(report, run_plan());
    let report: serde_json::Value = serde_json::from_slice(&report).unwrap();
    let files = report["files"].as_array().unwrap();
    let expected = [
        ("date-unknown/a.jpg", None),
        ("date-unknown/a-ba7816bf.jpg", Some("Albums/Trip/a.jpg")),
        ("date-unknown/a-ba7816bf-2.jpg", Some("Albums/Trip/a-ba7816bf.jpg")),
        ("date-unknown/a-ba7816bf-3.jpg", Some("Albums/Trip/a-ba7816bf-2.jpg")),
    ];
    assert_eq!(files.len(), expected.len());
    assert_eq!(report["duplicate_files"], 3);
    for (file, (chronological, album)) in files.iter().zip(expected) {
        assert_eq!(file["proposed_destination"], chronological);
        assert_eq!(file.get("proposed_album_destination").unwrap().as_str(), album);
    }
    assert_eq!(fs::read_dir(&input).unwrap().count(), 1);
    assert_eq!(fs::read_dir(&photos).unwrap().count(), 2);
    for (folder, count) in [("Photos from 2020", 1), ("Trip", 2), ("Trip/nested", 2), ("Trip/nested/b", 1)] {
        assert_eq!(fs::read_dir(photos.join(folder)).unwrap().count(), count);
    }
    for (name, bytes) in sources {
        assert_eq!(fs::read(photos.join(name)).unwrap(), bytes);
    }
    assert_eq!(fs::read_dir(&output).unwrap().count(), 1);
    assert_eq!(fs::read(output.join("keep.txt")).unwrap(), b"unchanged");
}

#[test]
fn run_copies_verified_media_without_replacing_existing_files() {
    let id = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
    let fixture = Fixture(std::env::temp_dir().join(format!("takeout-copy-{}-{id}", std::process::id())));
    let input = fixture.0.join("Takeout");
    let output = fixture.0.join("Fotos");
    let destination = output.join("2020/01/2020-01-01_12-30-00_a.jpg");
    fs::create_dir_all(&input).unwrap();
    fs::write(input.join("a.jpg"), b"abc").unwrap();
    let sidecar = br#"{"photoTakenTime":{"timestamp":"1577881800"}}"#;
    fs::write(input.join("a.jpg.json"), sidecar).unwrap();
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_takeout-helper"))
            .args(["run", "--copy", "--input"])
            .arg(&input)
            .arg("--output")
            .arg(&output)
            .output()
            .unwrap()
    };
    let result = run();
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    assert!(result.stderr.is_empty());
    let report: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(report["copied"], 1);
    assert_eq!(report["files"][0]["sha256"], "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    assert_eq!(fs::read(&destination).unwrap(), b"abc");
    fs::write(&destination, b"pre-existing").unwrap();
    let result = run();
    assert_eq!(result.status.code(), Some(2));
    assert!(result.stdout.is_empty());
    assert!(String::from_utf8_lossy(&result.stderr).contains("already exists"));
    assert_eq!(fs::read(&destination).unwrap(), b"pre-existing");
    assert_eq!(fs::read_dir(destination.parent().unwrap()).unwrap().count(), 1);
    assert_eq!(fs::read_dir(&input).unwrap().count(), 2);
    assert_eq!(fs::read(input.join("a.jpg")).unwrap(), b"abc");
    assert_eq!(fs::read(input.join("a.jpg.json")).unwrap(), sidecar);
}

#[test]
fn competing_copies_publish_only_one_file() {
    let id = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
    let fixture = Fixture(std::env::temp_dir().join(format!("takeout-race-{}-{id}", std::process::id())));
    let output = fixture.0.join("Fotos");
    let spawn = |name, bytes: &[u8]| {
        let input = fixture.0.join(name);
        fs::create_dir_all(&input).unwrap();
        fs::write(input.join("a.jpg"), bytes).unwrap();
        set_modified(&input.join("a.jpg"), SystemTime::UNIX_EPOCH);
        Command::new(env!("CARGO_BIN_EXE_takeout-helper"))
            .args(["run", "--copy", "--input"])
            .arg(input)
            .arg("--output")
            .arg(&output)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap()
    };
    let first = spawn("first", b"first");
    let second = spawn("second", b"second");
    let first = first.wait_with_output().unwrap();
    let second = second.wait_with_output().unwrap();
    let (winner, loser, expected) = if first.status.success() {
        (first, second, b"first".as_slice())
    } else {
        (second, first, b"second".as_slice())
    };
    assert!(winner.status.success());
    assert_eq!(loser.status.code(), Some(2));
    assert!(loser.stdout.is_empty());
    assert!(String::from_utf8_lossy(&loser.stderr).to_lowercase().contains("exist"));
    assert_eq!(fs::read(output.join("date-unknown/a.jpg")).unwrap(), expected);
    assert_eq!(fs::read_dir(output.join("date-unknown")).unwrap().count(), 1);
    assert_eq!(fs::read(fixture.0.join("first/a.jpg")).unwrap(), b"first");
    assert_eq!(fs::read(fixture.0.join("second/a.jpg")).unwrap(), b"second");
}

#[cfg(unix)]
#[test]
fn run_rejects_a_symlink_in_the_planned_destination() {
    let id = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
    let fixture = Fixture(std::env::temp_dir().join(format!("takeout-link-{}-{id}", std::process::id())));
    let input = fixture.0.join("Takeout");
    let output = fixture.0.join("Fotos");
    fs::create_dir_all(&input).unwrap();
    fs::create_dir(&output).unwrap();
    fs::write(input.join("a.jpg"), b"original").unwrap();
    set_modified(&input.join("a.jpg"), SystemTime::UNIX_EPOCH);
    std::os::unix::fs::symlink(&input, output.join("date-unknown")).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_takeout-helper"))
        .args(["run", "--copy", "--input"])
        .arg(&input)
        .arg("--output")
        .arg(&output)
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(2));
    assert!(result.stdout.is_empty());
    assert!(String::from_utf8_lossy(&result.stderr).contains("not a real directory"));
    assert_eq!(fs::read_dir(&input).unwrap().count(), 1);
    assert_eq!(fs::read(input.join("a.jpg")).unwrap(), b"original");
    assert_eq!(fs::read_dir(&output).unwrap().count(), 1);
}

#[test]
fn run_resumes_after_partial_failure_without_recopying_verified_media() {
    let id = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
    let fixture = Fixture(std::env::temp_dir().join(format!("takeout-resume-{}-{id}", std::process::id())));
    let input = fixture.0.join("Takeout");
    let output = fixture.0.join("Fotos");
    let folder = output.join("date-unknown");
    fs::create_dir_all(&input).unwrap();
    fs::create_dir_all(&folder).unwrap();
    fs::write(input.join("a.jpg"), b"first").unwrap();
    set_modified(&input.join("a.jpg"), SystemTime::UNIX_EPOCH);
    fs::write(input.join("b.jpg"), b"second").unwrap();
    set_modified(&input.join("b.jpg"), SystemTime::UNIX_EPOCH);
    fs::write(folder.join("b.jpg"), b"second").unwrap();
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_takeout-helper"))
            .args(["run", "--copy", "--input"])
            .arg(&input)
            .arg("--output")
            .arg(&output)
            .output()
            .unwrap()
    };
    assert_eq!(run().status.code(), Some(2));
    let manifest = output.join("takeout-manifest.sqlite");
    assert!(fs::read(&manifest).unwrap().starts_with(b"SQLite format 3\0"));
    {
        let db = rusqlite::Connection::open(&manifest).unwrap();
        let verified: i64 = db.query_row("SELECT verified FROM copies WHERE destination = 'date-unknown/a.jpg'", [], |row| row.get(0)).unwrap();
        assert_eq!(verified, 1);
        let entries: i64 = db.query_row("SELECT count(*) FROM copies", [], |row| row.get(0)).unwrap();
        assert_eq!(entries, 1, "unrelated existing output must not be reserved");
        // Model termination after file publication but before committing verification.
        db.execute("UPDATE copies SET verified = 0", []).unwrap();
    }
    let first = folder.join("a.jpg");
    assert_eq!(fs::read(&first).unwrap(), b"first");
    let modified = fs::metadata(&first).unwrap().modified().unwrap();
    assert_eq!(fs::read(folder.join("b.jpg")).unwrap(), b"second");
    fs::remove_file(folder.join("b.jpg")).unwrap();
    let result = run();
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    let report: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(report["copied"], 1);
    assert_eq!(report["reused"], 1);
    let db = rusqlite::Connection::open(&manifest).unwrap();
    let verified: i64 = db.query_row("SELECT count(*) FROM copies WHERE verified = 1", [], |row| row.get(0)).unwrap();
    assert_eq!(verified, 2);
    assert_eq!(fs::metadata(&first).unwrap().modified().unwrap(), modified);
    assert_eq!(fs::read(folder.join("b.jpg")).unwrap(), b"second");
    assert_eq!(fs::read(input.join("a.jpg")).unwrap(), b"first");
    assert_eq!(fs::read(input.join("b.jpg")).unwrap(), b"second");
}

#[test]
fn verify_reports_missing_and_changed_copies_without_writing() {
    let id = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
    let fixture = Fixture(std::env::temp_dir().join(format!("takeout-verify-{}-{id}", std::process::id())));
    let input = fixture.0.join("Takeout");
    let output = fixture.0.join("Fotos");
    let folder = output.join("date-unknown");
    fs::create_dir_all(&input).unwrap();
    for name in ["ok.jpg", "changed.jpg", "missing.jpg"] {
        fs::write(input.join(name), name).unwrap();
        set_modified(&input.join(name), SystemTime::UNIX_EPOCH);
    }
    let binary = env!("CARGO_BIN_EXE_takeout-helper");
    let copy = Command::new(binary)
        .args(["run", "--copy", "--input"])
        .arg(&input)
        .arg("--output")
        .arg(&output)
        .output().unwrap();
    assert!(copy.status.success());
    let verify = || Command::new(binary).args(["verify", "--output"]).arg(&output).output().unwrap();
    let clean = verify();
    assert!(clean.status.success());
    let report: serde_json::Value = serde_json::from_slice(&clean.stdout).unwrap();
    assert_eq!(report["ok"], 3);
    fs::write(folder.join("changed.jpg"), b"altered").unwrap();
    fs::remove_file(folder.join("missing.jpg")).unwrap();
    let manifest = output.join("takeout-manifest.sqlite");
    let before = fs::read(&manifest).unwrap();
    let modified = fs::metadata(&manifest).unwrap().modified().unwrap();
    let result = verify();
    assert_eq!(result.status.code(), Some(1));
    assert!(result.stderr.is_empty());
    let report: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(report["missing"], 1);
    assert_eq!(report["changed"], 1);
    assert_eq!(report["ok"], 1);
    assert_eq!(report["files"][0]["destination"], "date-unknown/changed.jpg");
    assert_eq!(report["files"][0]["status"], "changed");
    assert_eq!(report["files"][1]["destination"], "date-unknown/missing.jpg");
    assert_eq!(report["files"][1]["status"], "missing");
    assert_eq!(fs::read(&manifest).unwrap(), before);
    assert_eq!(fs::metadata(&manifest).unwrap().modified().unwrap(), modified);
    assert_eq!(fs::read(folder.join("changed.jpg")).unwrap(), b"altered");
    assert_eq!(fs::read(folder.join("ok.jpg")).unwrap(), b"ok.jpg");
    assert!(!folder.join("missing.jpg").exists());
    assert_eq!(fs::read_dir(&output).unwrap().count(), 3);
    assert_eq!(fs::read(output.join("takeout-report.json")).unwrap(), copy.stdout);
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 2);
    assert_eq!(fs::read(input.join("changed.jpg")).unwrap(), b"changed.jpg");
    assert_eq!(fs::read(input.join("missing.jpg")).unwrap(), b"missing.jpg");

    {
        let db = rusqlite::Connection::open(&manifest).unwrap();
        db.execute("UPDATE copies SET destination = '../Takeout/ok.jpg' WHERE destination = 'date-unknown/ok.jpg'", []).unwrap();
    }
    let before = fs::read(&manifest).unwrap();
    let result = verify();
    assert_eq!(result.status.code(), Some(1));
    let report: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(report["unreadable"], 1);
    assert_eq!(report["files"][0]["destination"], "../Takeout/ok.jpg");
    assert!(report["files"][0]["actual_sha256"].is_null());
    assert_eq!(fs::read(&manifest).unwrap(), before);
}

#[test]
fn run_persists_each_report_without_replacing_existing_reports() {
    let id = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
    let fixture = Fixture(std::env::temp_dir().join(format!("takeout-report-{}-{id}", std::process::id())));
    let input = fixture.0.join("Takeout");
    let output = fixture.0.join("Fotos");
    fs::create_dir_all(&input).unwrap();
    fs::write(input.join("a.jpg"), b"original").unwrap();
    let run = || {
        let result = Command::new(env!("CARGO_BIN_EXE_takeout-helper"))
            .args(["run", "--copy", "--input"])
            .arg(&input)
            .arg("--output")
            .arg(&output)
            .output()
            .unwrap();
        assert!(result.status.success());
        assert!(result.stderr.is_empty());
        result.stdout
    };
    let first = run();
    let report_path = output.join("takeout-report.json");
    assert_eq!(fs::read(&report_path).unwrap(), first);
    let report: serde_json::Value = serde_json::from_slice(&first).unwrap();
    assert_eq!(report["copied"], 1);
    assert_eq!(report["reused"], 0);

    let unrelated = output.join("takeout-report-2.json");
    fs::write(&unrelated, b"unrelated").unwrap();
    let resumed = run();
    assert_eq!(fs::read(output.join("takeout-report-3.json")).unwrap(), resumed);
    let report: serde_json::Value = serde_json::from_slice(&resumed).unwrap();
    assert_eq!(report["copied"], 0);
    assert_eq!(report["reused"], 1);
    assert_eq!(fs::read(&report_path).unwrap(), first);
    assert_eq!(fs::read(&unrelated).unwrap(), b"unrelated");
    assert_eq!(fs::read(input.join("a.jpg")).unwrap(), b"original");
    assert_eq!(fs::read_dir(&output).unwrap().count(), 5);
}

#[test]
fn run_album_layout_reuses_planned_paths_and_resumes_without_overwriting() {
    let id = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
    let fixture = Fixture(std::env::temp_dir().join(format!("takeout-album-copy-{}-{id}", std::process::id())));
    let input = fixture.0.join("Takeout");
    let output = fixture.0.join("Fotos");
    let album = input.join("Google Photos/Vacaciones");
    let year = input.join("Google Photos/Photos from 2020");
    let destination = output.join("Albums/Vacaciones");
    for folder in [&album, &year, &destination] {
        fs::create_dir_all(folder).unwrap();
    }
    fs::write(album.join("a.jpg"), b"first").unwrap();
    fs::write(album.join("b.jpg"), b"second").unwrap();
    fs::write(year.join("loose.jpg"), b"no album").unwrap();
    fs::write(destination.join("b.jpg"), b"existing").unwrap();
    let invoke = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_takeout-helper"))
            .args(args).arg("--output").arg(&output).output().unwrap()
    };
    let run = || invoke(&["run", "--copy", "--layout", "albums", "--input", input.to_str().unwrap()]);
    let rejected = run();
    assert_eq!(rejected.status.code(), Some(2));
    assert!(rejected.stdout.is_empty());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("already exists"));
    assert_eq!(fs::read(destination.join("b.jpg")).unwrap(), b"existing");
    assert_eq!(fs::read(destination.join("a.jpg")).unwrap(), b"first");
    let modified = fs::metadata(destination.join("a.jpg")).unwrap().modified().unwrap();
    assert!(!output.join("takeout-report.json").exists());
    fs::remove_file(destination.join("b.jpg")).unwrap();

    let resumed = run();
    assert!(resumed.status.success(), "{}", String::from_utf8_lossy(&resumed.stderr));
    let report: serde_json::Value = serde_json::from_slice(&resumed.stdout).unwrap();
    assert_eq!(report["layout"], "albums");
    assert_eq!(report["copied"], 1);
    assert_eq!(report["reused"], 1);
    assert_eq!(report["skipped_without_album"], 1);
    assert_eq!(fs::read(destination.join("b.jpg")).unwrap(), b"second");
    assert_eq!(fs::metadata(destination.join("a.jpg")).unwrap().modified().unwrap(), modified);
    assert!(!output.join("date-unknown").exists());
    let verified = invoke(&["verify"]);
    assert!(verified.status.success());
    let verified: serde_json::Value = serde_json::from_slice(&verified.stdout).unwrap();
    assert_eq!(verified["ok"], 2);
    assert_eq!(verified["files"][0]["destination"], "Albums/Vacaciones/a.jpg");
    assert_eq!(verified["files"][1]["destination"], "Albums/Vacaciones/b.jpg");
    assert_eq!(fs::read(album.join("a.jpg")).unwrap(), b"first");
    assert_eq!(fs::read(album.join("b.jpg")).unwrap(), b"second");
    assert_eq!(fs::read(year.join("loose.jpg")).unwrap(), b"no album");
}

#[test]
fn layout_option_does_not_change_other_commands_or_grant_copy_consent() {
    let binary = env!("CARGO_BIN_EXE_takeout-helper");
    for layout in ["albums", "both"] {
        for (command, expected) in [
            ("plan", "Unknown option: --layout"),
            ("verify", "Unknown option: --layout"),
            ("run", "Refusing to run without --copy"),
        ] {
            let result = Command::new(binary)
                .args([command, "--layout", layout])
                .output()
                .unwrap();
            assert_eq!(result.status.code(), Some(2));
            assert!(result.stdout.is_empty());
            assert!(String::from_utf8_lossy(&result.stderr).starts_with(expected));
        }
    }
}

#[test]
fn combined_layout_preserves_memberships_and_resumes_without_duplicate_copies() {
    let id = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
    let fixture = Fixture(std::env::temp_dir().join(format!("takeout-both-{}-{id}", std::process::id())));
    let input = fixture.0.join("Takeout");
    let output = fixture.0.join("Fotos");
    let first = output.join("Albums/Family/a.jpg");
    let second = output.join("Albums/Trip/a.jpg");
    let chronological = "2020/01/2020-01-01_12-30-00_a.jpg";
    for folder in ["Family", "Trip", "Photos from 2020"] {
        let folder = input.join("Google Photos").join(folder);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("a.jpg"), b"same photo").unwrap();
    }
    let sidecar = input.join("Google Photos/Photos from 2020/a.jpg.json");
    fs::write(&sidecar, br#"{"photoTakenTime":{"timestamp":"1577881800"}}"#).unwrap();
    fs::create_dir_all(second.parent().unwrap()).unwrap();
    fs::write(&second, b"pre-existing").unwrap();
    let invoke = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_takeout-helper"))
            .args(args).arg("--output").arg(&output).output().unwrap()
    };
    let run = || invoke(&["run", "--copy", "--layout", "both", "--input", input.to_str().unwrap()]);
    let failed = run();
    assert_eq!(failed.status.code(), Some(2));
    assert!(failed.stdout.is_empty());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("already exists"));
    assert_eq!(fs::read(&second).unwrap(), b"pre-existing");
    assert_eq!(fs::read(&first).unwrap(), b"same photo");
    assert!(!output.join("takeout-report.json").exists());
    fs::remove_file(&second).unwrap();
    // Simulate interruption between linking and committing verification.
    let db = rusqlite::Connection::open(output.join("takeout-manifest.sqlite")).unwrap();
    db.execute("UPDATE copies SET verified = 0 WHERE destination = 'Albums/Family/a.jpg'", []).unwrap();
    drop(db);

    let resumed = run();
    assert!(resumed.status.success(), "{}", String::from_utf8_lossy(&resumed.stderr));
    let report: serde_json::Value = serde_json::from_slice(&resumed.stdout).unwrap();
    assert_eq!(report["layout"], "both");
    assert_eq!(report["copied"], 0);
    assert_eq!(report["reused"], 1);
    assert_eq!(report["linked"], 1);
    assert_eq!(report["reused_album_entries"], 1);
    for item in report["files"].as_array().unwrap() {
        assert_eq!(item["chronological_copy"], chronological);
    }
    assert_eq!(fs::read(output.join("takeout-report.json")).unwrap(), resumed.stdout);
    assert_eq!(fs::read(&second).unwrap(), b"same photo");
    assert!(!output.join("date-unknown").exists());

    let repeat = run();
    assert!(repeat.status.success());
    let report: serde_json::Value = serde_json::from_slice(&repeat.stdout).unwrap();
    assert_eq!(report["copied"], 0);
    assert_eq!(report["linked"], 0);
    assert_eq!(report["reused_album_entries"], 2);
    let db = rusqlite::Connection::open(output.join("takeout-manifest.sqlite")).unwrap();
    let mut query = db.prepare("SELECT album_destination, chronological_destination FROM album_memberships ORDER BY album_destination").unwrap();
    let memberships: Vec<(String, String)> = query.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap().collect::<Result<_, _>>().unwrap();
    assert_eq!(memberships, [
        ("Albums/Family/a.jpg".to_owned(), chronological.to_owned()),
        ("Albums/Trip/a.jpg".to_owned(), chronological.to_owned()),
    ]);
    let verified = invoke(&["verify"]);
    assert!(verified.status.success());
    let verified: serde_json::Value = serde_json::from_slice(&verified.stdout).unwrap();
    assert_eq!(verified["ok"], 3);
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let copy = fs::metadata(output.join(chronological)).unwrap();
        for path in [&first, &second] {
            let link = fs::symlink_metadata(path).unwrap();
            assert!(link.is_file());
            assert_eq!((link.dev(), link.ino()), (copy.dev(), copy.ino()));
        }
        assert_eq!(copy.nlink(), 3);
        let source = fs::metadata(input.join("Google Photos/Family/a.jpg")).unwrap();
        assert_ne!((source.dev(), source.ino()), (copy.dev(), copy.ino()));
    }
    for folder in ["Family", "Trip", "Photos from 2020"] {
        assert_eq!(fs::read(input.join("Google Photos").join(folder).join("a.jpg")).unwrap(), b"same photo");
    }
    assert_eq!(fs::read(sidecar).unwrap(), br#"{"photoTakenTime":{"timestamp":"1577881800"}}"#);
}

#[test]
fn plan_resolves_capture_sources_in_order_without_writes() {
    use std::time::Duration;

    fn segment(marker: u8, payload: &[u8], jpeg: &mut Vec<u8>) {
        jpeg.extend([255, marker]);
        jpeg.extend(((payload.len() + 2) as u16).to_be_bytes());
        jpeg.extend(payload);
    }

    let id = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
    let fixture = Fixture(std::env::temp_dir().join(format!("takeout-dates-{}-{id}", std::process::id())));
    let input = fixture.0.join("Takeout");
    let output = fixture.0.join("Fotos");
    fs::create_dir_all(&input).unwrap();
    let mut jpeg = vec![255, 216];
    let mut exif = b"Exif\0\0II\x2a\0\x08\0\0\0".to_vec();
    exif.extend(b"\x01\0\x69\x87\x04\0\x01\0\0\0\x1a\0\0\0\0\0\0\0");
    exif.extend(b"\x01\0\x03\x90\x02\0\x14\0\0\0\x2c\0\0\0\0\0\0\0");
    exif.extend(b"2021:04:05 06:07:08\0");
    segment(225, &exif, &mut jpeg);
    let xmp = b"http://ns.adobe.com/xap/1.0/\0<rdf:Description xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#' xmlns:xmp='http://ns.adobe.com/xap/1.0/' xmp:CreateDate='2022-05-06T01:02:03+02:00'/>";
    segment(225, xmp, &mut jpeg);
    jpeg.extend([255, 217]);
    let mut xmp_jpeg = vec![255, 216];
    segment(225, xmp, &mut xmp_jpeg);
    xmp_jpeg.extend([255, 217]);
    let files = [
        ("20190101_101112_json.jpg", jpeg.as_slice(), "takeout", "2020/01/2020-01-01_12-30-00"),
        ("20190102_101112_exif.jpg", jpeg.as_slice(), "exif", "2021/04/2021-04-05_06-07-08"),
        ("20190103_101112_xmp.jpg", xmp_jpeg.as_slice(), "xmp", "2022/05/2022-05-05_23-02-03"),
        ("IMG_20190228_101112.jpg", b"plain".as_slice(), "filename", "2019/02/2019-02-28_10-11-12"),
        ("IMG_20190229_101112.jpg", b"plain".as_slice(), "filesystem", "2000/01/2000-01-01_00-00-00"),
        ("unknown.jpg", b"plain".as_slice(), "missing_sidecar", "date-unknown"),
    ];
    let mtime = |name| SystemTime::UNIX_EPOCH + Duration::from_secs(if name == "unknown.jpg" { 0 } else { 946_684_800 });
    for (name, bytes, _, _) in files {
        let path = input.join(name);
        fs::write(&path, bytes).unwrap();
        set_modified(&path, mtime(name));
    }
    let sidecar = |name: &str| input.join(format!("{name}.json"));
    fs::write(sidecar(files[0].0), br#"{"photoTakenTime":{"timestamp":"1577881800"}}"#).unwrap();
    fs::write(sidecar(files[1].0), b"malformed").unwrap();
    let run = || Command::new(env!("CARGO_BIN_EXE_takeout-helper")).args(["plan", "--input"])
        .arg(&input).arg("--output").arg(&output).output().unwrap();
    let report = run();
    assert!(report.status.success());
    assert!(report.stderr.is_empty());
    assert_eq!(report.stdout, run().stdout);
    let report: serde_json::Value = serde_json::from_slice(&report.stdout).unwrap();
    let records = report["files"].as_array().unwrap();
    assert_eq!(records.len(), files.len());
    for (name, bytes, source, prefix) in files {
        let record = records.iter().find(|row| row["path"] == name).unwrap();
        assert_eq!(record["capture_status"], source, "{name}");
        let separator = if prefix == "date-unknown" { "/" } else { "_" };
        assert_eq!(record["proposed_destination"], format!("{prefix}{separator}{name}"));
        assert_eq!(fs::read(input.join(name)).unwrap(), bytes);
        assert_eq!(fs::metadata(input.join(name)).unwrap().modified().unwrap(), mtime(name));
    }
    assert_eq!(fs::read(sidecar(files[0].0)).unwrap(), br#"{"photoTakenTime":{"timestamp":"1577881800"}}"#);
    assert_eq!(fs::read(sidecar(files[1].0)).unwrap(), b"malformed");
    assert_eq!(fs::read_dir(&input).unwrap().count(), files.len() + 2);
    assert!(!output.exists());
}

#[test]
fn run_dates_new_copies_but_keeps_existing_manifest_paths() {
    let id = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
    let fixture = Fixture(std::env::temp_dir().join(format!("takeout-pinned-{}-{id}", std::process::id())));
    let input = fixture.0.join("Takeout");
    fs::create_dir_all(input.join("Trip")).unwrap();
    let old = input.join("Trip/old.jpg");
    let new = input.join("Trip/IMG_20200620_123456.jpg");
    let old_path = "date-unknown/old.jpg";
    let new_path = "2020/06/2020-06-20_12-34-56_IMG_20200620_123456.jpg";
    for layout in ["chronological", "both"] {
        let output = fixture.0.join(layout);
        let run = || Command::new(env!("CARGO_BIN_EXE_takeout-helper"))
            .args(["run", "--copy", "--layout", layout, "--input"])
            .arg(&input).arg("--output").arg(&output).output().unwrap();
        fs::write(&old, b"old copy").unwrap();
        set_modified(&old, SystemTime::UNIX_EPOCH);
        assert!(run().status.success());
        let old_mtime = fs::metadata(output.join(old_path)).unwrap().modified().unwrap();
        set_modified(&old, SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(946_684_800));
        fs::write(&new, b"new copy").unwrap();
        let result = run();
        assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
        let report: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(report["copied"], 1, "{layout}");
        assert_eq!(report["reused"], 1, "{layout}");
        let destination_key = if layout == "both" { "chronological_copy" } else { "proposed_destination" };
        let files = report["files"].as_array().unwrap();
        for (source, destination) in [("Trip/old.jpg", old_path), ("Trip/IMG_20200620_123456.jpg", new_path)] {
            let item = files.iter().find(|item| item["path"] == source).unwrap();
            assert_eq!(item[destination_key], destination);
        }
        assert_eq!(fs::read(output.join(new_path)).unwrap(), b"new copy");
        assert_eq!(fs::read(output.join(old_path)).unwrap(), b"old copy");
        assert_eq!(fs::metadata(output.join(old_path)).unwrap().modified().unwrap(), old_mtime);
        assert!(!output.join("2000").exists());
        let db = rusqlite::Connection::open(output.join("takeout-manifest.sqlite")).unwrap();
        let count: i64 = db.query_row("SELECT count(*) FROM copies WHERE verified = 1", [], |row| row.get(0)).unwrap();
        assert_eq!(count, if layout == "both" { 4 } else { 2 });
        if layout == "both" {
            let target: String = db.query_row("SELECT chronological_destination FROM album_memberships WHERE album_destination = 'Albums/Trip/old.jpg'", [], |row| row.get(0)).unwrap();
            assert_eq!(target, old_path);
        }
        fs::write(output.join(old_path), b"altered").unwrap();
        let rejected = run();
        assert_eq!(rejected.status.code(), Some(2));
        assert!(rejected.stdout.is_empty());
        assert_eq!(fs::read(output.join(old_path)).unwrap(), b"altered");
        assert!(!output.join("2000").exists());
        assert_eq!(fs::read(&old).unwrap(), b"old copy");
        assert_eq!(fs::read(&new).unwrap(), b"new copy");
        fs::remove_file(&new).unwrap();
    }
}

#[test]
fn optional_capture_date_edits_only_jpeg_copies_and_verifies_final_bytes() {
    use sha2::{Digest, Sha256};

    let id = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
    let fixture = Fixture(std::env::temp_dir().join(format!("takeout-write-date-{}-{id}", std::process::id())));
    let input = fixture.0.join("Takeout");
    fs::create_dir_all(input.join("Trip")).unwrap();
    let jpeg = b"\xff\xd8\xff\xe0\0\x07JFIF\0\xff\xd9";
    let existing = b"\xff\xd8\xff\xe1\0\x0cExif\0\0keep\xff\xd9";
    let files: [(&str, &[u8]); 4] = [("a.jpg", jpeg), ("b.jpg", existing), ("c.png", b"png"), ("duplicate.jpg", jpeg)];
    for (name, bytes) in files {
        fs::write(input.join("Trip").join(name), bytes).unwrap();
        fs::write(input.join("Trip").join(format!("{name}.json")), br#"{"photoTakenTime":{"timestamp":"1577881800"}}"#).unwrap();
    }
    let cli = |args: &[&str], output: &std::path::Path| Command::new(env!("CARGO_BIN_EXE_takeout-helper"))
        .args(args).arg("--output").arg(output).output().unwrap();
    let copy = |output: &std::path::Path, layout: &str, edit: bool| {
        let mut args = vec!["run", "--copy", "--layout", layout, "--input", input.to_str().unwrap()];
        if edit { args.push("--write-capture-date"); }
        cli(&args, output)
    };
    let invalid = fixture.0.join("invalid");
    let input_arg = input.to_str().unwrap();
    for args in [vec!["plan", "--input", input_arg, "--write-capture-date"],
                 vec!["run", "--input", input_arg, "--write-capture-date"],
                 vec!["verify", "--write-capture-date"]] {
        assert_eq!(cli(&args, &invalid).status.code(), Some(2));
        assert!(!invalid.exists());
    }
    let plain = fixture.0.join("plain");
    assert!(copy(&plain, "albums", false).status.success());
    assert_eq!(fs::read(plain.join("Albums/Trip/a.jpg")).unwrap(), jpeg);
    assert!(copy(&plain, "albums", true).status.success());
    assert_eq!(fs::read(plain.join("Albums/Trip/a.jpg")).unwrap(), jpeg);
    for layout in ["albums", "chronological", "both"] {
        let output = fixture.0.join(layout);
        let result = copy(&output, layout, true);
        assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
        let path = |name| if layout == "chronological" {
            output.join(format!("2020/01/2020-01-01_12-30-00_{name}"))
        } else { output.join(format!("Albums/Trip/{name}")) };
        let published = fs::read(path("a.jpg")).unwrap();
        assert!(published.windows(27).any(|s| s == b"2020:01:01 12:30:00\0+00:00\0"));
        assert!(published.windows(20).any(|s| s == b"2020-01-01T12:30:00Z"));
        let preserved = fs::read(path("b.jpg")).unwrap();
        assert_eq!(preserved.windows(6).filter(|s| *s == b"Exif\0\0").count(), 1);
        assert!(preserved.windows(10).any(|s| s == b"Exif\0\0keep"));
        assert_eq!(fs::read(path("c.png")).unwrap(), b"png");
        let verified = cli(&["verify"], &output);
        assert!(verified.status.success());
        let report: serde_json::Value = serde_json::from_slice(&verified.stdout).unwrap();
        let hash = format!("{:x}", Sha256::digest(&published));
        let rel = path("a.jpg").strip_prefix(&output).unwrap().to_string_lossy().replace('\\', "/");
        let row = report["files"].as_array().unwrap().iter().find(|r| r["destination"] == rel).unwrap();
        assert_eq!(row["expected_sha256"], hash);
        assert_eq!(row["actual_sha256"], hash);
        assert!(copy(&output, layout, false).status.success());
        assert_eq!(fs::read(path("a.jpg")).unwrap(), published);
        if layout == "chronological" {
            // Simulate recovery of a missing publication using the recorded edit, not current JSON.
            let sidecar = input.join("Trip/a.jpg.json");
            let original_json = fs::read(&sidecar).unwrap();
            fs::write(&sidecar, br#"{"photoTakenTime":{"timestamp":"946684800"}}"#).unwrap();
            fs::remove_file(path("a.jpg")).unwrap();
            assert!(copy(&output, layout, false).status.success());
            assert_eq!(fs::read(path("a.jpg")).unwrap(), published);
            fs::write(sidecar, original_json).unwrap();
        }
        fs::write(path("a.jpg"), jpeg).unwrap();
        assert_eq!(cli(&["verify"], &output).status.code(), Some(1));
        assert_eq!(copy(&output, layout, true).status.code(), Some(2));
        assert_eq!(fs::read(path("a.jpg")).unwrap(), jpeg);
    }
    for (name, bytes) in files {
        assert_eq!(fs::read(input.join("Trip").join(name)).unwrap(), bytes);
        assert_eq!(fs::read(input.join("Trip").join(format!("{name}.json"))).unwrap(),
            br#"{"photoTakenTime":{"timestamp":"1577881800"}}"#);
    }
}
