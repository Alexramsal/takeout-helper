use std::{fs, path::PathBuf, time::SystemTime};

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn desktop_plan_validates_folders_and_leaves_them_untouched() {
    let id = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
    let fixture = Fixture(std::env::temp_dir().join(format!("takeout-desktop-{}-{id}", std::process::id())));
    let input = fixture.0.join("Takeout");
    let output = fixture.0.join("Photos");
    fs::create_dir_all(&input).unwrap();
    fs::create_dir(&output).unwrap();
    let original = input.join("sample.jpg");
    fs::write(&original, b"sample").unwrap();
    let existing = output.join("keep.txt");
    fs::write(&existing, b"keep").unwrap();
    let before = fs::metadata(&original).unwrap().modified().unwrap();

    let report = takeout_helper::desktop_plan(&input, &output).unwrap();
    assert_eq!(report["media"], 1);
    assert_eq!(report["media_bytes"], 6);
    assert!(takeout_helper::desktop_plan(&input, &input).is_err());
    assert!(takeout_helper::desktop_plan(&input, &existing).is_err());
    let missing = fixture.0.join("missing");
    assert!(takeout_helper::desktop_plan(&input, &missing).is_err());
    assert!(takeout_helper::desktop_plan(&missing, &output).is_err());
    assert!(!missing.exists());
    assert_eq!(fs::read(&original).unwrap(), b"sample");
    assert_eq!(fs::metadata(&original).unwrap().modified().unwrap(), before);
    assert_eq!(fs::read(existing).unwrap(), b"keep");
    assert_eq!(fs::read_dir(input).unwrap().count(), 1);
    assert_eq!(fs::read_dir(output).unwrap().count(), 1);
}
