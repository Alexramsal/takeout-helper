#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]

use serde_json::{json, Value};
use std::{io, path::{Path, PathBuf}, sync::{Arc, Mutex, atomic::{AtomicU8, Ordering}}};
use takeout_helper::{copy::CopyBoundary, plan::ScanProgress};
mod takeout_zip;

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

    fn cancel(&self) -> bool {
        self.0.compare_exchange(RUNNING, CANCELLED, Ordering::Relaxed, Ordering::Relaxed).is_ok()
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
            Err(io::Error::new(io::ErrorKind::Interrupted, "Analysis cancelled"))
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
    let report = takeout_helper::desktop_plan_with_counts(input, output, || job.check(), progress);
    if job.is_cancelled() { return Ok(Value::Null) }
    let (report, counts) = report.map_err(|error| error.to_string())?;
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
        "photos": counts.photos, "videos": counts.videos, "analysis_errors": counts.analysis_errors,
        "duplicate_files": report["duplicate_files"], "media_bytes": report["media_bytes"],
        "available_bytes": available,
        "timeline": timeline, "undated": undated,
        "album_entries": album_entries, "album_bytes": album_bytes, "unique_bytes": unique_bytes,
    }))
}

#[derive(Clone, Default)]
struct ImportedArchives(Arc<Mutex<Option<(tempfile::TempDir, PathBuf)>>>);

impl ImportedArchives {
    fn discard(&self) -> Result<(), String> {
        let pending = self.0.lock().map_err(|_| "Cannot access the working folder")?.take();
        if let Some((work, _)) = pending { takeout_zip::clean_workspace(work).map_err(|error| error.to_string())?; }
        Ok(())
    }
}

#[tauri::command]
fn discard_import(jobs: tauri::State<'_, Jobs>, imported: tauri::State<'_, ImportedArchives>) -> Result<(), String> {
    let _job = jobs.acquire(FINISHING_EXPORT)?;
    imported.discard()
}

#[tauri::command]
async fn inspect_archives(archives: Vec<PathBuf>, jobs: tauri::State<'_, Jobs>) -> Result<Value, String> {
    let job = jobs.start()?;
    tauri::async_runtime::spawn_blocking(move || {
        let set = takeout_zip::ArchiveSet::open(&archives, || job.check()).map_err(|error| error.to_string())?;
        let parts: Vec<_> = set.parts.iter().map(|(name, bytes)| json!({"name": name, "bytes": bytes})).collect();
        Ok(json!({"parts": parts, "bytes": set.bytes}))
    }).await.map_err(|error| error.to_string())?
}

#[tauri::command]
async fn preview_archives(
    archives: Vec<PathBuf>, output: PathBuf, jobs: tauri::State<'_, Jobs>,
    imported: tauri::State<'_, ImportedArchives>, progress: tauri::ipc::Channel<Value>,
) -> Result<Value, String> {
    if !output.is_absolute() { return Err("Choose an absolute destination folder".into()); }
    let job = jobs.start()?;
    let imported = imported.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        imported.discard()?;
        let output = output.canonicalize().map_err(|error| format!("Destination folder: {error}"))?;
        check_write_access(&output).map_err(|error| format!("Destination is not writable: {error}"))?;
        let _ = progress.send(json!({"phase": "checking_archives"}));
        let extraction = (|| {
            let set = takeout_zip::ArchiveSet::open(&archives, || job.check())?;
            set.extract(&output, || job.check(), |event| {
                let _ = progress.send(json!({"phase": "extracting", "done": event.done, "total": event.total,
                    "files_done": event.files_done, "files_total": event.files_total, "part": event.part,
                    "folder": event.folder, "working_folder": event.working_folder}));
            })
        })();
        let work = match extraction {
            Ok(work) => work,
            Err(error) if job.is_cancelled() && error.kind() == io::ErrorKind::Interrupted => return Ok(Value::Null),
            Err(error) => return Err(format!("Cannot extract ZIP files: {error}")),
        };
        let source = work.path().join("Google Photos");
        let plan = analyze(&source, &output, &job, scan_updates(&progress));
        // Seal the cancellation boundary before retaining a usable workspace.
        if job.0.compare_exchange(RUNNING, FINISHING_EXPORT, Ordering::Relaxed, Ordering::Relaxed).is_err() {
            takeout_zip::clean_workspace(work).map_err(|error| error.to_string())?;
            return Ok(Value::Null);
        }
        match plan {
            Ok(plan) => {
                *imported.0.lock().map_err(|_| "Cannot access the working folder")? = Some((work, output));
                Ok(json!({"source": source, "plan": plan}))
            }
            Err(error) => {
                takeout_zip::clean_workspace(work).map_err(|cleanup| format!("{error}; {cleanup}"))?;
                Err(error)
            }
        }
    }).await.map_err(|error| error.to_string())?
}

fn scan_updates(progress: &tauri::ipc::Channel<Value>) -> impl FnMut(ScanProgress) + '_ {
    let mut last_update = None;
    move |event| {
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
    }
}

#[tauri::command]
async fn preview(input: String, output: String, jobs: tauri::State<'_, Jobs>, imported: tauri::State<'_, ImportedArchives>, progress: tauri::ipc::Channel<Value>) -> Result<Value, String> {
    if !Path::new(&input).is_absolute() || !Path::new(&output).is_absolute() {
        return Err("Choose two absolute folder paths".into());
    }
    let job = jobs.start()?;
    let imported = imported.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        imported.discard()?;
        let result = analyze(Path::new(&input), Path::new(&output), &job, scan_updates(&progress));
        if job.is_cancelled() { Ok(Value::Null) } else { result }
    }).await.map_err(|error| format!("Cannot complete plan: {error}"))?
}

#[tauri::command]
fn cancel_preview(jobs: tauri::State<'_, Jobs>) -> bool {
    jobs.cancel()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ExportPhase {
    Copying,
    Verifying,
    Entries { verifying: bool, done: usize, total: usize },
}

fn export_with_confirmation(
    input: &Path,
    output: &Path,
    layout: &str,
    write_capture_date: bool,
    workspace: bool,
    mut progress: impl FnMut(ExportPhase),
    proceed: impl FnMut(CopyBoundary) -> bool,
    confirm: impl FnOnce(&Path, &Path) -> bool,
    complete: impl FnOnce(VerifiedExport),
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
    let report_progress = |done, total| progress(ExportPhase::Entries { verifying: false, done, total });
    let copied = if workspace {
        copy::publish_extracted(&input, &output, &layout, write_capture_date, proceed, report_progress)
    } else {
        copy::run_with_progress(&input, &output, &layout, write_capture_date, proceed, report_progress)
    };
    let Some(copied) = copied
        .map_err(|error| format!("Export did not finish: {error}"))? else {
        return Ok(json!({"paused": true}));
    };
    progress(ExportPhase::Verifying);
    let (checked, clean) = verify::run_with_progress(&output, |done, total| {
        progress(ExportPhase::Entries { verifying: true, done, total });
    })
        .map_err(|error| format!("Export finished, but verification could not complete: {error}"))?;
    if !clean {
        return Err(format!("Export finished, but verification found issues: {} missing, {} changed, {} pending, {} unreadable.",
            checked["missing"], checked["changed"], checked["pending"], checked["unreadable"]));
    }
    let summary = json!({"copied": copied["copied"], "reused": copied["reused"], "verified": checked["ok"]});
    complete(VerifiedExport { input, output, report: copied });
    Ok(summary)
}

#[tauri::command]
async fn copy_and_verify(
    window: tauri::WebviewWindow,
    jobs: tauri::State<'_, Jobs>,
    results: tauri::State<'_, Results>,
    imported: tauri::State<'_, ImportedArchives>,
    input: String,
    output: String,
    layout: String,
    write_capture_date: bool,
    progress: tauri::ipc::Channel<Value>,
) -> Result<Value, String> {
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogResult};

    let job = jobs.acquire(CONFIRMING_EXPORT)?;
    let results = results.0.clone();
    let imported = imported.inner().clone();
    *results.lock().map_err(|_| "Verified results are unavailable")? = None;
    tauri::async_runtime::spawn_blocking(move || {
        let workspace = {
            let pending = imported.0.lock().map_err(|_| "Cannot access the working folder")?;
            match pending.as_ref() {
                Some((work, destination)) => {
                    if Path::new(&input) != work.path().join("Google Photos")
                        || Path::new(&input).canonicalize().ok().as_deref() != Some(Path::new(&input))
                        || Path::new(&output).canonicalize().ok().as_ref() != Some(destination) {
                        return Err("The working folder or destination changed. Analyze the ZIP files again.".into());
                    }
                    true
                }
                None => false,
            }
        };
        let mut last_update = None;
        let result = export_with_confirmation(Path::new(&input), Path::new(&output), &layout, write_capture_date, workspace, |phase| {
            if phase == ExportPhase::Copying { job.begin_export(); }
            let _ = progress.send(match phase {
                ExportPhase::Copying => json!({"phase": "copying"}),
                ExportPhase::Verifying => json!({"phase": "verifying"}),
                ExportPhase::Entries { verifying, done, total } => {
                    let now = std::time::Instant::now();
                    if done != 0 && done != total
                        && last_update.is_some_and(|last| now.duration_since(last).as_millis() < 150) { return; }
                    last_update = Some(now);
                    json!({"phase": if verifying { "verifying" } else { "copying" }, "done": done, "total": total})
                }
            });
        }, |boundary| job.continue_export(boundary), |source, destination| {
            let metadata = if write_capture_date { "Add missing capture dates to new JPEG copies" } else { "Preserve metadata as-is" };
            let action = if workspace { "Publish from the temporary workspace without replacing existing media, then verify the destination library?" }
                else { "Copy files without replacing existing media, then verify the destination library?" };
            let message = format!("{action}\n\nSource: {}\nDestination: {}\nLayout: {layout}\nMetadata: {metadata}",
                source.display(), destination.display());
            window.dialog().message(message).title("Confirm export").parent(&window)
                .buttons(MessageDialogButtons::YesNo).blocking_show_with_result() == MessageDialogResult::Yes
        }, |completed| {
            if let Ok(mut result) = results.lock() { *result = Some(completed); }
        })?;
        if workspace && !result.is_null() && result.get("paused").is_none() {
            if let Err(error) = imported.discard() {
                let mut result = result;
                result["cleanup_warning"] = json!(error);
                return Ok(result);
            }
        }
        Ok(result)
    }).await.map_err(|error| format!("Cannot complete export: {error}"))?
}

#[tauri::command]
fn pause_export(jobs: tauri::State<'_, Jobs>) -> bool {
    jobs.pause_export()
}

struct VerifiedExport {
    input: PathBuf,
    output: PathBuf,
    report: Value,
}

impl VerifiedExport {
    fn save_report(&self, directory: &Path) -> io::Result<PathBuf> {
        let directory = directory.canonicalize()?;
        if directory.starts_with(&self.input) {
            return Err(io::Error::other("Choose a folder outside the Takeout source"));
        }
        takeout_helper::copy::persist_report(&directory, &self.report)
    }
}

#[derive(Default)]
struct Results(Arc<Mutex<Option<VerifiedExport>>>);

#[tauri::command]
fn open_destination(jobs: tauri::State<'_, Jobs>, results: tauri::State<'_, Results>) -> Result<(), String> {
    let _job = jobs.acquire(FINISHING_EXPORT)?;
    let result = results.0.lock().map_err(|_| "Verified results are unavailable")?;
    let path = &result.as_ref().ok_or("No verified export")?.output;
    if path.canonicalize().ok().as_ref() != Some(path) || !path.is_dir() {
        return Err("The verified destination is no longer available".into());
    }
    #[cfg(target_os = "windows")]
    let opener = "explorer.exe";
    #[cfg(target_os = "macos")]
    let opener = "/usr/bin/open";
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let opener = "/usr/bin/xdg-open";
    let mut child = std::process::Command::new(opener).arg(path).spawn()
        .map_err(|error| format!("Cannot open destination: {error}"))?;
    std::thread::spawn(move || { let _ = child.wait(); });
    Ok(())
}

#[tauri::command]
async fn export_report(
    window: tauri::WebviewWindow,
    jobs: tauri::State<'_, Jobs>,
    results: tauri::State<'_, Results>,
) -> Result<Option<PathBuf>, String> {
    use tauri_plugin_dialog::{DialogExt, FilePath};

    let job = jobs.acquire(FINISHING_EXPORT)?;
    let results = results.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _job = job;
        let result = results.lock().map_err(|_| "Verified results are unavailable")?;
        let completed = result.as_ref().ok_or("No verified export")?;
        match window.dialog().file().set_parent(&window).set_title("Choose a folder for the report").blocking_pick_folder() {
            Some(FilePath::Path(directory)) => completed.save_report(&directory).map(Some)
                .map_err(|error| format!("Cannot export report: {error}")),
            Some(_) => Err("Choose a local folder".into()),
            None => Ok(None),
        }
    }).await.map_err(|error| format!("Cannot export report: {error}"))?
}

#[tauri::command]
async fn export_execution_log(window: tauri::WebviewWindow, jobs: tauri::State<'_, Jobs>, events: Vec<Value>) -> Result<Option<PathBuf>, String> {
    use tauri_plugin_dialog::{DialogExt, FilePath};
    let _job = jobs.acquire(FINISHING_EXPORT)?;
    if events.len() > 200 || events.iter().any(|event| event.to_string().len() > 4096) {
        return Err("The execution log is too large.".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let _job = _job;
        match window.dialog().file().set_parent(&window).set_title("Choose a folder for the execution log").blocking_pick_folder() {
            Some(FilePath::Path(directory)) if directory.is_dir() => {
                let directory = directory.canonicalize().map_err(|error| error.to_string())?;
                takeout_helper::copy::persist_execution_log(&directory, &json!({"schema": "takeout-execution/v1", "events": events}))
                    .map(Some).map_err(|error| format!("Cannot save execution log: {error}"))
            }
            Some(_) => Err("Choose an existing local folder".into()),
            None => Ok(None),
        }
    }).await.map_err(|error| format!("Cannot export execution log: {error}"))?
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(Jobs::default())
        .manage(Results::default())
        .manage(ImportedArchives::default())
        .invoke_handler(tauri::generate_handler![inspect_archives, preview_archives, preview, cancel_preview, discard_import, copy_and_verify, pause_export, open_destination, export_report, export_execution_log])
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
    fn execution_log_preserves_existing_files() {
        let (_root, _, output) = fresh("execution-log");
        let original = output.join("takeout-execution.json");
        fs::write(&original, b"keep").unwrap();
        let log = json!({"schema": "takeout-execution/v1", "events": [{"phase": "cancelled"}]});
        let saved = takeout_helper::copy::persist_execution_log(&output, &log).unwrap();
        assert_eq!(saved, output.join("takeout-execution-2.json"));
        assert_eq!(fs::read(original).unwrap(), b"keep");
        assert_eq!(serde_json::from_slice::<Value>(&fs::read(saved).unwrap()).unwrap(), log);
    }

    #[test]
    fn analysis_counts_media_and_metadata_errors_without_writing() {
        let (_root, input, output) = fresh("analysis-counts");
        let files = [("20200102_bad.JPG", "abc"), ("20200102_bad.JPG.json", "{"),
            ("photo.HEIC", "def"), ("clip.MOV", "ghi"), ("clip.MOV.json", r#"{"photoTakenTime":{"timestamp":"1577923200"}}"#),
            ("notes.txt", "ignored")];
        for (name, contents) in files { fs::write(input.join(name), contents).unwrap(); }
        let jobs = Jobs::default();
        let report = analyze(&input, &output, &jobs.start().unwrap(), |_| {}).unwrap();
        assert_eq!(report["photos"], 2);
        assert_eq!(report["videos"], 1);
        assert_eq!(report["analysis_errors"], 1);
        assert_eq!(report["sidecars"], 2);
        for (name, contents) in files { assert_eq!(fs::read(input.join(name)).unwrap(), contents.as_bytes()); }
        assert_eq!(fs::read_dir(&input).unwrap().count(), files.len());
        assert_eq!(fs::read_dir(output).unwrap().count(), 0);
    }

    #[test]
    fn verified_report_export_uses_completed_run_and_keeps_existing_files() {
        let (_root, input, output) = fresh("verified-report");
        let reports = output.join("reports");
        fs::create_dir(&reports).unwrap();
        fs::write(input.join("photo.jpg"), b"abc").unwrap();
        fs::write(output.join("takeout-report.json"), b"old library report").unwrap();
        fs::write(reports.join("takeout-report.json"), b"keep this report").unwrap();
        let mut completed = None;
        export_with_confirmation(&input, &output, "chronological", false, false, |_| {}, |_| true,
            |_, _| true, |result| completed = Some(result)).unwrap();
        let completed = completed.unwrap();
        assert_eq!(completed.output, output.canonicalize().unwrap());
        assert!(completed.save_report(&input).is_err());
        assert_eq!(fs::read_dir(&input).unwrap().count(), 1);
        let exported = completed.save_report(&reports).unwrap();
        assert!(exported.ends_with("takeout-report-2.json"));
        assert_eq!(fs::read(exported).unwrap(), fs::read(output.join("takeout-report-2.json")).unwrap());
        assert_eq!(fs::read(reports.join("takeout-report.json")).unwrap(), b"keep this report");
        assert_eq!(fs::read(output.join("takeout-report.json")).unwrap(), b"old library report");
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
            let mut counters = Vec::new();
            let result = copy::run_with_progress(&input, &output, &layout, false, |boundary| {
                visits += 1;
                if visits == 2 { assert!(jobs.pause_export()); }
                job.continue_export(boundary)
            }, |done, planned| counters.push((done, planned))).unwrap();
            assert!(result.is_none());
            assert_eq!(counters.first(), Some(&(0, total)));
            assert_eq!(counters.last(), Some(&(1, total)));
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
        let result = export_with_confirmation(&input, &output, "albums", false, false, |phase| {
            phases.push(phase);
            if phase == ExportPhase::Verifying {
                assert_eq!(fs::read(&destination).unwrap(), b"abc");
                fs::write(&destination, b"xyz").unwrap();
            }
        }, |_| true, |_, _| true, |_| {});
        assert!(phases.starts_with(&[ExportPhase::Copying]));
        assert!(phases.contains(&ExportPhase::Entries { verifying: false, done: 1, total: 1 }));
        assert!(phases.ends_with(&[
            ExportPhase::Verifying,
            ExportPhase::Entries { verifying: true, done: 0, total: 1 },
            ExportPhase::Entries { verifying: true, done: 1, total: 1 },
        ]));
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
        let export = |confirmed| export_with_confirmation(&input, &output, "albums", false, false, |_| {}, |_| true, |_, _| confirmed, |_| {});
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

    fn tree_snapshot(root: &Path) -> Vec<(String, Vec<u8>, SystemTime)> {
        fn walk(dir: &Path, base: &Path, out: &mut Vec<(String, Vec<u8>, SystemTime)>) {
            for entry in fs::read_dir(dir).unwrap() {
                let entry = entry.unwrap();
                let path = entry.path();
                if path.is_dir() { walk(&path, base, out); }
                else {
                    let rel = path.strip_prefix(base).unwrap().to_string_lossy().into_owned();
                    out.push((rel, fs::read(&path).unwrap(), entry.metadata().unwrap().modified().unwrap()));
                }
            }
        }
        let mut out = Vec::new();
        walk(root, root, &mut out);
        out.sort();
        out
    }

    #[test]
    fn probe_s20_report_export_refuses_source_tree_and_never_touches_source() {
        let (root, input, output) = fresh("s20-source-refusal");
        fs::create_dir_all(input.join("Trip/deeper")).unwrap();
        fs::write(input.join("Trip/photo.jpg"), b"abc").unwrap();
        let before = tree_snapshot(&input);
        let mut completed = None;
        export_with_confirmation(&input, &output, "chronological", false, false, |_| {}, |_| true,
            |_, _| true, |result| completed = Some(result)).unwrap();
        let completed = completed.unwrap();
        for target in [input.clone(), input.join("Trip"), input.join("Trip/deeper")] {
            let error = completed.save_report(&target).unwrap_err().to_string();
            assert!(error.contains("outside the Takeout source"), "{target:?}: {error}");
        }
        let missing = root.0.join("not-created");
        assert!(completed.save_report(&missing).is_err());
        assert!(!missing.exists(), "refused export must not create the folder");
        let external = root.0.join("reports");
        fs::create_dir(&external).unwrap();
        let exported = completed.save_report(&external).unwrap();
        assert!(exported.ends_with("takeout-report.json"));
        assert_eq!(tree_snapshot(&input), before, "source bytes and mtimes must be untouched");
        for dir in [&external, &output] {
            for entry in fs::read_dir(dir).unwrap() {
                let name = entry.unwrap().file_name().to_string_lossy().into_owned();
                assert!(!name.ends_with(".partial"), "staging leftover {name} in {}", dir.display());
            }
        }
    }

    #[test]
    fn probe_s20_paused_export_keeps_verified_results_empty_and_writes_no_report() {
        let (_root, input, output) = fresh("s20-pause-results");
        fs::write(input.join("photo.jpg"), b"abc").unwrap();
        let mut completed = None;
        let result = export_with_confirmation(&input, &output, "chronological", false, false, |_| {},
            |boundary| !matches!(boundary, CopyBoundary::BeforeReport),
            |_, _| true, |result| completed = Some(result)).unwrap();
        assert_eq!(result, json!({"paused": true}));
        assert!(completed.is_none(), "paused export must not register verified results");
        assert!(!output.join("takeout-report.json").exists());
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
        let result = export_with_confirmation(&input, &output, "bogus", false, false, |_| {}, |_| true, |_, _| { asked = true; true }, |_| {});
        assert_eq!(result.unwrap_err(), "Unknown export layout");
        assert!(!asked);
        assert_eq!(fs::read_dir(&output).unwrap().count(), 0);
    }

    #[test]
    fn probe_relative_paths_rejected() {
        let (_root, input, output) = fresh("relative");
        let result = export_with_confirmation(&input, Path::new("relative/out"), "chronological", false, false, |_| {}, |_| true, |_, _| true, |_| {});
        assert_eq!(result.unwrap_err(), "Choose two absolute folder paths");
        let result = export_with_confirmation(Path::new("relative/in"), &output, "chronological", false, false, |_| {}, |_| true, |_, _| true, |_| {});
        assert_eq!(result.unwrap_err(), "Choose two absolute folder paths");
    }

    #[test]
    fn probe_overlap_and_missing_rejected() {
        let (root, input, _output) = fresh("overlap");
        let result = export_with_confirmation(&input, &input, "chronological", false, false, |_| {}, |_| true, |_, _| true, |_| {});
        assert_eq!(result.unwrap_err(), "Choose two existing folders that do not overlap");
        let nested = input.join("out");
        fs::create_dir(&nested).unwrap();
        let result = export_with_confirmation(&input, &nested, "chronological", false, false, |_| {}, |_| true, |_, _| true, |_| {});
        assert!(result.unwrap_err().contains("overlap"));
        let result = export_with_confirmation(&root.0.join("gone"), &input, "chronological", false, false, |_| {}, |_| true, |_, _| true, |_| {});
        assert!(result.unwrap_err().starts_with("Source folder:"));
        let result = export_with_confirmation(&input, &root.0.join("gone"), "chronological", false, false, |_| {}, |_| true, |_, _| true, |_| {});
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
        assert_eq!(export_with_confirmation(&input, &output, "both", false, false, |_| {}, |_| true, |_, _| false, |_| {}).unwrap(), Value::Null);
        assert_eq!(fs::read_dir(&output).unwrap().count(), 0);
        assert_eq!(fs::read(input.join("photo.jpg")).unwrap(), bytes);
    }

    #[test]
    fn probe_success_uses_core_copy_and_verify_same_hash() {
        let (_root, input, output) = fresh("success");
        fs::write(input.join("photo.jpg"), b"abc").unwrap();
        let result = export_with_confirmation(&input, &output, "chronological", false, false, |_| {}, |_| true, |_, _| true, |_| {}).unwrap();
        assert_eq!(result["copied"], 1);
        assert_eq!(result["verified"], 1);
        let (report, clean) = takeout_helper::verify::run(&output).unwrap();
        assert!(clean);
        assert_eq!(report["files"][0]["actual_sha256"], "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(fs::read(input.join("photo.jpg")).unwrap(), b"abc");
    }
}
