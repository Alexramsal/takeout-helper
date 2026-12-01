#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]

use serde_json::{json, Value};
use std::{io, path::Path, sync::{Arc, atomic::{AtomicU8, Ordering}}};
use takeout_helper::{copy::CopyBoundary, plan::ScanProgress};

const IDLE: u8 = 0;
const RUNNING: u8 = 1;
const CANCELLED: u8 = 2;
const COPYING: u8 = 3;
const PAUSE_REQUESTED: u8 = 4;
const FINISHING_EXPORT: u8 = 5;
const CONFIRMING_EXPORT: u8 = 6;

#[derive(Default)]
struct Jobs(Arc<AtomicU8>);

impl Jobs {
    fn start(&self) -> Result<Job, String> {
        self.acquire(RUNNING)
    }

    fn acquire(&self, state: u8) -> Result<Job, String> {
        self.0.compare_exchange(IDLE, state, Ordering::Relaxed, Ordering::Relaxed)
            .map_err(|_| "An analysis is already running".to_owned())?;
        Ok(Job(self.0.clone()))
    }

    fn pause_export(&self) -> bool {
        self.0.compare_exchange(COPYING, PAUSE_REQUESTED, Ordering::Relaxed, Ordering::Relaxed).is_ok()
    }

    fn cancel(&self) {
        let _ = self.0.compare_exchange(RUNNING, CANCELLED, Ordering::Relaxed, Ordering::Relaxed);
    }
}

struct Job(Arc<AtomicU8>);

impl Job {
    fn begin_export(&self) {
        self.0.store(COPYING, Ordering::Relaxed);
    }

    fn continue_export(&self, boundary: CopyBoundary) -> bool {
        match boundary {
            CopyBoundary::BeforeEntry => self.0.load(Ordering::Relaxed) == COPYING,
            CopyBoundary::BeforeReport => self.0.compare_exchange(COPYING, FINISHING_EXPORT, Ordering::Relaxed, Ordering::Relaxed).is_ok(),
        }
    }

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ExportPhase {
    Copying,
    Verifying,
}

fn export_with_confirmation(
    input: &Path,
    output: &Path,
    layout: &str,
    write_capture_date: bool,
    mut progress: impl FnMut(ExportPhase),
    proceed: impl FnMut(CopyBoundary) -> bool,
    confirm: impl FnOnce(&Path, &Path) -> bool,
) -> Result<Value, String> {
    use takeout_helper::{copy, verify};

    let layout = match layout {
        "chronological" => copy::Layout::Chronological,
        "albums" => copy::Layout::Albums,
        "both" => copy::Layout::Both,
        _ => return Err("Unknown export layout".into()),
    };
    if !input.is_absolute() || !output.is_absolute() {
        return Err("Choose two absolute folder paths".into());
    }
    let input = input.canonicalize().map_err(|error| format!("Source folder: {error}"))?;
    let output = output.canonicalize().map_err(|error| format!("Destination folder: {error}"))?;
    if !input.is_dir() || !output.is_dir() || input.starts_with(&output) || output.starts_with(&input) {
        return Err("Choose two existing folders that do not overlap".into());
    }
    if !confirm(&input, &output) {
        return Ok(Value::Null);
    }
    if input.canonicalize().ok().as_ref() != Some(&input)
        || output.canonicalize().ok().as_ref() != Some(&output)
    {
        return Err("A folder changed. Analyze again before copying.".into());
    }
    progress(ExportPhase::Copying);
    let Some(copied) = copy::run_with_checkpoints(&input, &output, &layout, write_capture_date, proceed)
        .map_err(|error| format!("Export did not finish: {error}"))? else {
        return Ok(json!({"paused": true}));
    };
    progress(ExportPhase::Verifying);
    let (checked, clean) = verify::run(&output)
        .map_err(|error| format!("Export finished, but verification could not complete: {error}"))?;
    if !clean {
        return Err(format!("Export finished, but verification found issues: {} missing, {} changed, {} pending, {} unreadable.",
            checked["missing"], checked["changed"], checked["pending"], checked["unreadable"]));
    }
    Ok(json!({"copied": copied["copied"], "reused": copied["reused"], "verified": checked["ok"]}))
}

#[tauri::command]
async fn copy_and_verify(
    window: tauri::WebviewWindow,
    jobs: tauri::State<'_, Jobs>,
    input: String,
    output: String,
    layout: String,
    write_capture_date: bool,
    progress: tauri::ipc::Channel<&'static str>,
) -> Result<Value, String> {
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogResult};

    let job = jobs.acquire(CONFIRMING_EXPORT)?;
    tauri::async_runtime::spawn_blocking(move || {
        export_with_confirmation(Path::new(&input), Path::new(&output), &layout, write_capture_date, |phase| {
            if phase == ExportPhase::Copying { job.begin_export(); }
            let _ = progress.send(match phase {
                ExportPhase::Copying => "copying",
                ExportPhase::Verifying => "verifying",
            });
        }, |boundary| job.continue_export(boundary), |source, destination| {
            let metadata = if write_capture_date { "Add missing capture dates to new JPEG copies" } else { "Preserve metadata as-is" };
            let message = format!("Copy files without replacing existing media, then verify the destination library?\n\nSource: {}\nDestination: {}\nLayout: {layout}\nMetadata: {metadata}",
                source.display(), destination.display());
            window.dialog().message(message).title("Confirm export").parent(&window)
                .buttons(MessageDialogButtons::YesNo).blocking_show_with_result() == MessageDialogResult::Yes
        })
    }).await.map_err(|error| format!("Cannot complete export: {error}"))?
}

#[tauri::command]
fn pause_export(jobs: tauri::State<'_, Jobs>) -> bool {
    jobs.pause_export()
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(Jobs::default())
        .invoke_handler(tauri::generate_handler![preview, cancel_preview, copy_and_verify, pause_export])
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
    fn pause_stops_publication_and_resume_reuses_verified_copies() {
        use takeout_helper::{copy, verify};
        use std::{fs::FileTimes, time::{Duration, UNIX_EPOCH}};
        for (layout, total) in [(copy::Layout::Chronological, 2), (copy::Layout::Albums, 2), (copy::Layout::Both, 4)] {
            let (_root, input, output) = fresh("pause");
            fs::create_dir(input.join("Trip")).unwrap();
            for (file, bytes) in [("a.jpg", b"abc"), ("b.jpg", b"xyz")] {
                fs::write(input.join("Trip").join(file), bytes).unwrap();
            }
            let jobs = Jobs::default();
            let job = jobs.start().unwrap();
            assert!(!jobs.pause_export());
            job.begin_export();
            let mut visits = 0;
            let result = copy::run_with_checkpoints(&input, &output, &layout, false, |boundary| {
                visits += 1;
                if visits == 2 { assert!(jobs.pause_export()); }
                job.continue_export(boundary)
            }).unwrap();
            assert!(result.is_none());
            drop(job);
            let (partial, clean) = verify::run(&output).unwrap();
            assert!(clean);
            assert_eq!(partial["ok"], 1);
            assert!(!output.join("takeout-report.json").exists());
            let completed = output.join(partial["files"][0]["destination"].as_str().unwrap());
            let marker = UNIX_EPOCH + Duration::from_secs(1_600_000_000);
            fs::File::options().write(true).open(&completed).unwrap().set_times(FileTimes::new().set_modified(marker)).unwrap();
            let job = jobs.start().unwrap();
            job.begin_export();
            let result = copy::run_with_checkpoints(&input, &output, &layout, false, |boundary| job.continue_export(boundary)).unwrap().unwrap();
            assert_eq!(result["reused"], 1);
            assert_eq!(result["copied"], 1);
            assert!(!jobs.pause_export());
            assert_eq!(completed.metadata().unwrap().modified().unwrap(), marker);
            let (verified, clean) = verify::run(&output).unwrap();
            assert!(clean);
            assert_eq!(verified["ok"], total);
            assert_eq!(fs::read(input.join("Trip/a.jpg")).unwrap(), b"abc");
            assert_eq!(fs::read(input.join("Trip/b.jpg")).unwrap(), b"xyz");
        }
    }

    #[test]
    fn export_reports_phases_and_rejects_a_mismatched_hash() {
        let (_root, input, output) = fresh("phases");
        fs::create_dir(input.join("Trip")).unwrap();
        let source = input.join("Trip/photo.jpg");
        fs::write(&source, b"abc").unwrap();
        let destination = output.join("Albums/Trip/photo.jpg");
        let mut phases = Vec::new();
        let result = export_with_confirmation(&input, &output, "albums", false, |phase| {
            phases.push(phase);
            if phase == ExportPhase::Verifying {
                assert_eq!(fs::read(&destination).unwrap(), b"abc");
                fs::write(&destination, b"xyz").unwrap();
            }
        }, |_| true, |_, _| true);
        assert_eq!(phases, [ExportPhase::Copying, ExportPhase::Verifying]);
        assert!(result.unwrap_err().contains("1 changed"));
        assert_eq!(fs::read(&source).unwrap(), b"abc");
    }

    #[test]
    fn confirmed_export_preserves_originals_and_checks_hashes() {
        let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
        let root = Fixture(std::env::temp_dir().join(format!("takeout-export-{}-{stamp}", std::process::id())));
        let input = root.0.join("source");
        let output = root.0.join("destination");
        fs::create_dir_all(input.join("Trip")).unwrap();
        fs::create_dir(&output).unwrap();
        let source = input.join("Trip/photo.jpg");
        fs::write(&source, b"abc").unwrap();
        let export = |confirmed| export_with_confirmation(&input, &output, "albums", false, |_| {}, |_| true, |_, _| confirmed);
        assert_eq!(export(false).unwrap(), Value::Null);
        assert_eq!(fs::read_dir(&output).unwrap().count(), 0);
        assert_eq!(fs::read(&source).unwrap(), b"abc");

        fs::create_dir(output.join("Albums")).unwrap();
        fs::create_dir(output.join("Albums/Trip")).unwrap();
        let copy = output.join("Albums/Trip/photo.jpg");
        fs::write(&copy, b"do not replace").unwrap();
        assert!(export(true).is_err());
        assert_eq!(fs::read(&copy).unwrap(), b"do not replace");
        fs::remove_file(&copy).unwrap();
        fs::write(output.join("takeout-report.json"), b"prior report").unwrap();
        let result = export(true).unwrap();
        assert_eq!(result["verified"], 1);
        assert_eq!(result["copied"], 1);
        assert_eq!(fs::read(&source).unwrap(), b"abc");
        assert_eq!(fs::read(&copy).unwrap(), b"abc");
        assert_eq!(fs::read(output.join("takeout-report.json")).unwrap(), b"prior report");
        let (report, clean) = takeout_helper::verify::run(&output).unwrap();
        assert!(clean);
        assert_eq!(report["files"][0]["actual_sha256"], "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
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

    fn fresh(tag: &str) -> (Fixture, PathBuf, PathBuf) {
        let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("probe-{tag}-{}-{stamp}", std::process::id()));
        let input = root.join("source");
        let output = root.join("destination");
        fs::create_dir_all(&input).unwrap();
        fs::create_dir(&output).unwrap();
        (Fixture(root), input, output)
    }

    #[test]
    fn probe_unknown_layout_rejected_before_dialog() {
        let (_root, input, output) = fresh("layout");
        fs::write(input.join("photo.jpg"), b"x").unwrap();
        let mut asked = false;
        let result = export_with_confirmation(&input, &output, "bogus", false, |_| {}, |_| true, |_, _| { asked = true; true });
        assert_eq!(result.unwrap_err(), "Unknown export layout");
        assert!(!asked);
        assert_eq!(fs::read_dir(&output).unwrap().count(), 0);
    }

    #[test]
    fn probe_relative_paths_rejected() {
        let (_root, input, output) = fresh("relative");
        let result = export_with_confirmation(&input, Path::new("relative/out"), "chronological", false, |_| {}, |_| true, |_, _| true);
        assert_eq!(result.unwrap_err(), "Choose two absolute folder paths");
        let result = export_with_confirmation(Path::new("relative/in"), &output, "chronological", false, |_| {}, |_| true, |_, _| true);
        assert_eq!(result.unwrap_err(), "Choose two absolute folder paths");
    }

    #[test]
    fn probe_overlap_and_missing_rejected() {
        let (root, input, _output) = fresh("overlap");
        let result = export_with_confirmation(&input, &input, "chronological", false, |_| {}, |_| true, |_, _| true);
        assert_eq!(result.unwrap_err(), "Choose two existing folders that do not overlap");
        let nested = input.join("out");
        fs::create_dir(&nested).unwrap();
        let result = export_with_confirmation(&input, &nested, "chronological", false, |_| {}, |_| true, |_, _| true);
        assert!(result.unwrap_err().contains("overlap"));
        let result = export_with_confirmation(&root.0.join("gone"), &input, "chronological", false, |_| {}, |_| true, |_, _| true);
        assert!(result.unwrap_err().starts_with("Source folder:"));
        let result = export_with_confirmation(&input, &root.0.join("gone"), "chronological", false, |_| {}, |_| true, |_, _| true);
        assert!(result.unwrap_err().starts_with("Destination folder:"));
    }

    #[test]
    fn probe_job_gate_rejects_second_and_releases_on_drop() {
        let jobs = Jobs::default();
        let job = jobs.start().unwrap();
        match jobs.start() {
            Err(error) => assert_eq!(error, "An analysis is already running"),
            Ok(_) => panic!("second job must be rejected"),
        }
        drop(job);
        assert!(jobs.start().is_ok());
    }

    #[test]
    fn probe_declined_export_writes_nothing_and_source_intact() {
        let (_root, input, output) = fresh("decline");
        let bytes: &[u8] = b"original-bytes";
        fs::write(input.join("photo.jpg"), bytes).unwrap();
        assert_eq!(export_with_confirmation(&input, &output, "both", false, |_| {}, |_| true, |_, _| false).unwrap(), Value::Null);
        assert_eq!(fs::read_dir(&output).unwrap().count(), 0);
        assert_eq!(fs::read(input.join("photo.jpg")).unwrap(), bytes);
    }

    #[test]
    fn probe_success_uses_core_copy_and_verify_same_hash() {
        let (_root, input, output) = fresh("success");
        fs::write(input.join("photo.jpg"), b"abc").unwrap();
        let result = export_with_confirmation(&input, &output, "chronological", false, |_| {}, |_| true, |_, _| true).unwrap();
        assert_eq!(result["copied"], 1);
        assert_eq!(result["verified"], 1);
        let (report, clean) = takeout_helper::verify::run(&output).unwrap();
        assert!(clean);
        assert_eq!(report["files"][0]["actual_sha256"], "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(fs::read(input.join("photo.jpg")).unwrap(), b"abc");
    }
}
