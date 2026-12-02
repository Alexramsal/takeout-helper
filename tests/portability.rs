use std::{fs, path::{Path, PathBuf}, process::Command, time::SystemTime};

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn fixture(tag: &str) -> Fixture {
    let id = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
    Fixture(std::env::temp_dir().join(format!("takeout-portability-{tag}-{}-{id}", std::process::id())))
}

fn media(dir: &Path, name: &str, bytes: &[u8], timestamp: &str) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join(name), bytes).unwrap();
    let sidecar = dir.join(format!("{name}.json"));
    fs::write(&sidecar, format!(r#"{{"photoTakenTime":{{"timestamp":"{timestamp}"}}}}"#)).unwrap();
}

fn planned(report: &serde_json::Value) -> Vec<String> {
    report["files"].as_array().unwrap().iter()
        .map(|file| file["proposed_destination"].as_str().unwrap().to_owned())
        .collect()
}

// Approximates the name comparison of APFS/HFS+: case-folded and canonical
// equivalence folded. Only the combining marks the fixture uses are folded.
fn apfs_key(name: &str) -> String {
    let decomposed = name.replace('é', "e\u{301}");
    decomposed.to_lowercase().chars()
        .filter(|c| !('\u{300}'..='\u{36f}').contains(c))
        .collect()
}

fn walk(dir: &Path, found: &mut Vec<(String, Vec<u8>)>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            walk(&path, found);
        } else if path.extension().is_some_and(|ext| ext == "jpg") {
            found.push((path.file_name().unwrap().to_string_lossy().into_owned(), fs::read(&path).unwrap()));
        }
    }
}

// Case-insensitive destination comparison must keep both files, because APFS and
// NTFS would treat `Foto.jpg` and `foto.jpg` in one directory as the same entry.
#[test]
fn case_only_collision_publishes_both_files_without_loss() {
    let fixture = fixture("case");
    let input = fixture.0.join("Takeout");
    let output = fixture.0.join("Fotos");
    media(&input.join("A"), "Foto.jpg", b"case-upper", "1577881800");
    media(&input.join("B"), "foto.jpg", b"case-lower", "1577881800");

    let plan = Command::new(env!("CARGO_BIN_EXE_takeout-helper"))
        .args(["plan", "--input"]).arg(&input).arg("--output").arg(&output)
        .output().unwrap();
    assert!(plan.status.success(), "{}", String::from_utf8_lossy(&plan.stderr));
    let report: serde_json::Value = serde_json::from_slice(&plan.stdout).unwrap();
    let destinations = planned(&report);
    assert_eq!(destinations.len(), 2);
    assert_ne!(destinations[0].to_lowercase(), destinations[1].to_lowercase());

    let run = Command::new(env!("CARGO_BIN_EXE_takeout-helper"))
        .args(["run", "--copy", "--input"]).arg(&input).arg("--output").arg(&output)
        .output().unwrap();
    assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));

    let mut found = Vec::new();
    walk(&output, &mut found);
    let mut contents: Vec<Vec<u8>> = found.into_iter().map(|(_, bytes)| bytes).collect();
    contents.sort();
    assert_eq!(contents, vec![b"case-lower".to_vec(), b"case-upper".to_vec()]);
}

// Takeout sidecars and filenames may arrive in different Unicode normalization
// forms. Copying both variants must not lose either file on a filesystem that
// compares names normalization-insensitively (APFS, HFS+).
#[test]
fn unicode_normalization_variants_publish_without_loss() {
    let fixture = fixture("nfc");
    let input = fixture.0.join("Takeout");
    let output = fixture.0.join("Fotos");
    let nfc = "caf\u{e9}.jpg";
    let nfd = "cafe\u{301}.jpg";
    media(&input.join("A"), nfc, b"composed", "1577881800");
    media(&input.join("B"), nfd, b"decomposed", "1577881800");

    let aliased = fs::read_dir(input.join("A")).unwrap().count() == 0;
    assert!(!aliased);

    let plan = Command::new(env!("CARGO_BIN_EXE_takeout-helper"))
        .args(["plan", "--input"]).arg(&input).arg("--output").arg(&output)
        .output().unwrap();
    assert!(plan.status.success(), "{}", String::from_utf8_lossy(&plan.stderr));
    let report: serde_json::Value = serde_json::from_slice(&plan.stdout).unwrap();
    let destinations = planned(&report);
    assert_eq!(destinations.len(), 2);
    assert_ne!(apfs_key(&destinations[0]), apfs_key(&destinations[1]), "distinct sources must not share one destination on a normalization-insensitive filesystem");

    let run = Command::new(env!("CARGO_BIN_EXE_takeout-helper"))
        .args(["run", "--copy", "--input"]).arg(&input).arg("--output").arg(&output)
        .output().unwrap();
    assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));

    let verify = Command::new(env!("CARGO_BIN_EXE_takeout-helper"))
        .args(["verify", "--output"]).arg(&output)
        .output().unwrap();
    assert!(verify.status.success(), "{}", String::from_utf8_lossy(&verify.stderr));

    let mut found = Vec::new();
    walk(&output, &mut found);
    let mut contents: Vec<Vec<u8>> = found.into_iter().map(|(_, bytes)| bytes).collect();
    contents.sort();
    assert_eq!(contents, vec![b"composed".to_vec(), b"decomposed".to_vec()]);
}
