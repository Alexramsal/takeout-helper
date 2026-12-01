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

fn analyze(input: &Path, output: &Path, job: &Job, progress: impl FnMut(ScanProgress)) -> Result<Value, String> {
    let report = takeout_helper::desktop_plan_with(input, output, || job.check(), progress);
    if job.is_cancelled() { return Ok(Value::Null) }
    let report = report.map_err(|error| error.to_string())?;
    let output = output.canonicalize().map_err(|error| format!("Destination folder: {error}"))?;
    check_write_access(&output).map_err(|error| format!("Destination is not writable: {error}"))?;
    let available = fs2::available_space(&output).map_err(|error| format!("Cannot check free space: {error}"))?;
    Ok(json!({
        "media": report["media"], "sidecars": report["sidecars"],
        "duplicate_files": report["duplicate_files"], "media_bytes": report["media_bytes"],
        "available_bytes": available,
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
