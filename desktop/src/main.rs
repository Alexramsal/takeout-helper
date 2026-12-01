#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]

use serde_json::{json, Value};
use std::{io, path::Path, sync::{Arc, atomic::{AtomicU8, Ordering}}};
use takeout_helper::plan::ScanProgress;

const IDLE: u8 = 0;
const RUNNING: u8 = 1;
const CANCELLED: u8 = 2;

#[derive(Default)]
struct Jobs(Arc<AtomicU8>);

impl Jobs {
    fn start(&self) -> Result<Job, String> {
        self.0.compare_exchange(IDLE, RUNNING, Ordering::Relaxed, Ordering::Relaxed)
            .map_err(|_| "An analysis is already running".to_owned())?;
        Ok(Job(self.0.clone()))
    }

    fn cancel(&self) {
        let _ = self.0.compare_exchange(RUNNING, CANCELLED, Ordering::Relaxed, Ordering::Relaxed);
    }
}

struct Job(Arc<AtomicU8>);

impl Job {
    fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed) == CANCELLED
    }

    fn check(&self) -> io::Result<()> {
        if self.is_cancelled() {
            Err(io::Error::other("Analysis cancelled"))
        } else {
            Ok(())
        }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.0.store(IDLE, Ordering::Relaxed);
    }
}

#[cfg(unix)]
fn check_write_access(path: &Path) -> io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let path = CString::new(path.as_os_str().as_bytes())?;
    // SAFETY: path is a live NUL-terminated string; faccessat does not modify it.
    let result = unsafe { libc::faccessat(libc::AT_FDCWD, path.as_ptr(), libc::W_OK | libc::X_OK, libc::AT_EACCESS) };
    if result == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

#[cfg(windows)]
fn check_write_access(path: &Path) -> io::Result<()> {
    use std::{fs::OpenOptions, os::windows::fs::OpenOptionsExt};
    const FILE_ADD_FILE_AND_SUBDIRECTORY: u32 = 0x0006;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    OpenOptions::new().access_mode(FILE_ADD_FILE_AND_SUBDIRECTORY)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS).open(path).map(drop)
}

fn timeline(report: &Value, job: &Job) -> io::Result<(Vec<Value>, usize)> {
    use std::collections::BTreeMap;

    let mut years = BTreeMap::<&str, BTreeMap<u8, (usize, u64)>>::new();
    let mut undated = 0;
    for file in report["files"].as_array().into_iter().flatten() {
        job.check()?;
        let path = file["proposed_destination"].as_str().expect("planner destination");
        let mut parts = path.split('/');
        let year = parts.next().expect("planner year or undated bucket");
        if year == "date-unknown" {
            undated += 1;
            continue;
        }
        let month = parts.next().and_then(|part| part.parse().ok()).expect("planner month");
        let (count, bytes) = years.entry(year).or_default().entry(month).or_default();
        *count += 1;
        *bytes += file["bytes"].as_u64().expect("planner byte count");
    }
    let timeline = years.into_iter().map(|(year, months)| {
        let months: Vec<_> = months.into_iter().map(|(month, (count, bytes))| {
            json!({"month": month, "count": count, "bytes": bytes})
        }).collect();
        json!({"year": year, "months": months})
    }).collect();
    Ok((timeline, undated))
}

fn analyze(input: &Path, output: &Path, job: &Job, progress: impl FnMut(ScanProgress)) -> Result<Value, String> {
    let report = takeout_helper::desktop_plan_with(input, output, || job.check(), progress);
    if job.is_cancelled() { return Ok(Value::Null) }
    let report = report.map_err(|error| error.to_string())?;
    let output = output.canonicalize().map_err(|error| format!("Destination folder: {error}"))?;
    check_write_access(&output).map_err(|error| format!("Destination is not writable: {error}"))?;
    let available = fs2::available_space(&output).map_err(|error| format!("Cannot check free space: {error}"))?;
    let (timeline, undated) = timeline(&report, job).map_err(|error| error.to_string())?;
    let mut album_entries = 0;
    let mut album_bytes = 0;
    let mut unique_bytes = 0;
    for file in report["files"].as_array().expect("planner files") {
        job.check().map_err(|error| error.to_string())?;
        let bytes = file["bytes"].as_u64().expect("planner byte count");
        if file["proposed_album_destination"].is_string() {
            album_entries += 1;
            album_bytes += bytes;
        }
        if file["duplicate_of"].is_null() {
            unique_bytes += bytes;
        }
    }
    Ok(json!({
        "media": report["media"], "sidecars": report["sidecars"],
        "duplicate_files": report["duplicate_files"], "media_bytes": report["media_bytes"],
        "available_bytes": available,
        "timeline": timeline, "undated": undated,
        "album_entries": album_entries, "album_bytes": album_bytes, "unique_bytes": unique_bytes,
    }))
}

#[tauri::command]
async fn preview(input: String, output: String, jobs: tauri::State<'_, Jobs>, progress: tauri::ipc::Channel<Value>) -> Result<Value, String> {
    if !Path::new(&input).is_absolute() || !Path::new(&output).is_absolute() {
        return Err("Choose two absolute folder paths".into());
    }
    let job = jobs.start()?;
    tauri::async_runtime::spawn_blocking(move || {
        let mut last_update = None;
        let result = analyze(Path::new(&input), Path::new(&output), &job, |event| {
            let now = std::time::Instant::now();
            let data = match event {
                ScanProgress::Discovering => json!({"phase": "discovering"}),
                ScanProgress::Hashing { done, total } => {
                    if done != 0 && done != total
                        && last_update.is_some_and(|last| now.duration_since(last).as_millis() < 150) { return }
                    json!({"phase": "hashing", "done": done, "total": total})
                }
            };
            last_update = Some(now);
            let _ = progress.send(data);
        });
        if job.is_cancelled() { Ok(Value::Null) } else { result }
    }).await.map_err(|error| format!("Cannot complete plan: {error}"))?
}

#[tauri::command]
async fn cancel_preview(jobs: tauri::State<'_, Jobs>) -> Result<(), ()> {
    jobs.cancel();
    Ok(())
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(Jobs::default())
        .invoke_handler(tauri::generate_handler![preview, cancel_preview])
        .run(tauri::generate_context!())
        .expect("Cannot start Takeout Helper");
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::PathBuf, time::SystemTime};

    struct Fixture(PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
    }

    #[test]
    fn timeline_counts_duplicate_entries_and_undated_files() {
        let report = json!({"files": [
            {"proposed_destination": "2021/02/video.mp4", "bytes": 20},
            {"proposed_destination": "2020/12/photo.jpg", "bytes": 5},
            {"proposed_destination": "2020/12/copy.jpg", "bytes": 5, "duplicate_of": "photo.jpg"},
            {"proposed_destination": "date-unknown/undated.jpg", "bytes": 7}
        ]});
        let jobs = Jobs::default();
        let job = jobs.start().unwrap();
        let (years, undated) = timeline(&report, &job).unwrap();
        assert_eq!(json!(years), json!([
            {"year": "2020", "months": [{"month": 12, "count": 2, "bytes": 10}]},
            {"year": "2021", "months": [{"month": 2, "count": 1, "bytes": 20}]}
        ]));
        assert_eq!(undated, 1);
        jobs.cancel();
        assert!(timeline(&report, &job).is_err());
    }

    #[test]
    fn summarizes_layouts_without_writing() {
        let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
        let root = Fixture(std::env::temp_dir().join(format!("takeout-layout-{}-{stamp}", std::process::id())));
        let input = root.0.join("source");
        let output = root.0.join("destination");
        fs::create_dir_all(input.join("Trip")).unwrap();
        fs::create_dir(&output).unwrap();
        let files = [("Trip/photo.jpg", b"abc".as_slice()), ("duplicate.jpg", b"abc"), ("video.mp4", b"12345")];
        for (path, bytes) in files {
            fs::write(input.join(path), bytes).unwrap();
        }
        let jobs = Jobs::default();
        let report = analyze(&input, &output, &jobs.start().unwrap(), |_| {}).unwrap();
        assert_eq!(report["media"], 3);
        assert_eq!(report["media_bytes"], 11);
        assert_eq!(report["duplicate_files"], 1);
        assert_eq!(report["album_entries"], 1);
        assert_eq!(report["album_bytes"], 3);
        assert_eq!(report["unique_bytes"], 8);
        for (path, bytes) in files {
            assert_eq!(fs::read(input.join(path)).unwrap(), bytes);
        }
        assert_eq!(fs::read_dir(&input).unwrap().count(), 3);
        assert_eq!(fs::read_dir(input.join("Trip")).unwrap().count(), 1);
        assert_eq!(fs::read_dir(&output).unwrap().count(), 0);
    }

    #[test]
    fn analyzes_real_folders_with_no_write_probe() {
        let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
        let root = Fixture(std::env::temp_dir().join(format!("takeout-gui-{}-{stamp}", std::process::id())));
        let input = root.0.join("source");
        let output = root.0.join("destination");
        fs::create_dir_all(&input).unwrap();
        fs::create_dir(&output).unwrap();
        fs::write(input.join("photo.jpg"), b"photo").unwrap();
        let jobs = Jobs::default();
        let job = jobs.start().unwrap();
        assert!(jobs.start().is_err());
        let mut saw_progress = false;
        let stopped = analyze(&input, &output, &job, |progress| {
            if progress == (takeout_helper::plan::ScanProgress::Hashing { done: 0, total: 1 }) {
                saw_progress = true;
                jobs.cancel();
            }
        }).unwrap();
        assert!(saw_progress);
        assert!(stopped.is_null());
        assert_eq!(fs::read(input.join("photo.jpg")).unwrap(), b"photo");
        assert_eq!(fs::read_dir(&output).unwrap().count(), 0);
        drop(job);
        let job = jobs.start().unwrap();
        assert!(!job.is_cancelled());
        let report = analyze(&input, &output, &job, |_| {}).unwrap();
        assert_eq!(report["media"], 1);
        assert_eq!(report["media_bytes"], 5);
        assert_eq!(report["timeline"][0]["months"][0]["count"], 1);
        assert!(report["available_bytes"].is_u64());
        assert_eq!(fs::read(input.join("photo.jpg")).unwrap(), b"photo");
        assert_eq!(fs::read_dir(&input).unwrap().count(), 1);
        assert_eq!(fs::read_dir(&output).unwrap().count(), 0);
        assert!(analyze(&input, &input, &job, |_| {}).unwrap_err().contains("overlap"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // SAFETY: geteuid has no arguments or preconditions.
            if unsafe { libc::geteuid() } != 0 {
                fs::set_permissions(&output, fs::Permissions::from_mode(0o555)).unwrap();
                assert!(analyze(&input, &output, &job, |_| {}).unwrap_err().contains("not writable"));
            }
        }
    }
}
