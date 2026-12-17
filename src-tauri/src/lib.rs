mod engine;
mod files;

use engine::{Error, Level, Outcome, Progress};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, State};

/// Cancel flags for files being compressed right now, keyed by input path.
#[derive(Default)]
struct Jobs(Mutex<HashMap<String, Arc<AtomicBool>>>);

impl Jobs {
    fn start(&self, key: &str) -> Arc<AtomicBool> {
        let flag = Arc::new(AtomicBool::new(false));
        self.0.lock().unwrap().insert(key.to_owned(), flag.clone());
        flag
    }

    /// Forgets lag, unless a newer job for the same key has replaced it.
    fn finish(&self, key: &str, flag: &Arc<AtomicBool>) {
        let mut map = self.0.lock().unwrap();
        if map.get(key).is_some_and(|f| Arc::ptr_eq(f, flag)) {
            map.remove(key);
        }
    }

    fn cancel(&self, key: &str) {
        if let Some(flag) = self.0.lock().unwrap().get(key) {
            flag.store(true, Ordering::Relaxed);
        }
    }
}

/// How hard to compress, as chosen in the UI.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Mode {
    /// A quality preset.
    Level { level: Level },
    /// As close under this many bytes as possible. With `split`, a file that
    /// cannot get that small is cut into parts of at most this many bytes.
    Target {
        bytes: u64,
        #[serde(default)]
        split: bool,
    },
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ProgressEvent {
    path: String,
    #[serde(flatten)]
    progress: Progress,
}

/// Expands dropped/picked paths (files or folders) into queue entries.
#[tauri::command]
fn collect_files(paths: Vec<String>, recursive: bool) -> Vec<files::FileEntry> {
    files::collect(&paths, recursive)
}

/// Where Ghostscript was found, or null when it is missing.
#[tauri::command]
fn ghostscript_path() -> Option<String> {
    engine::ghostscript::locate().map(|p| p.to_string_lossy().into_owned())
}

/// Compresses one file next to the original as `<name>_compressed.pdf`
/// (or `<name>_compressed_part1.pdf`, … when it is split).
/// Sends `compress-progress` events while it runs.
#[tauri::command]
async fn compress_file(
    app: AppHandle,
    jobs: State<'_, Jobs>,
    path: String,
    mode: Mode,
) -> Result<Outcome, Error> {
    let gs = engine::ghostscript::locate().ok_or(Error::GhostscriptNotFound)?;
    let cancel = jobs.start(&path);
    let flag = cancel.clone();

    let input = PathBuf::from(&path);
    let output = engine::output_path(&input, "_compressed");
    let event_path = path.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let report = |progress| {
            let _ = app.emit("compress-progress", ProgressEvent { path: event_path.clone(), progress });
        };
        match mode {
            Mode::Level { level } => engine::compress(&gs, &input, &output, &level.settings(), &cancel, report),
            Mode::Target { bytes, split: false } => {
                engine::target::compress_to_target(&gs, &input, &output, bytes, &cancel, report)
            }
            Mode::Target { bytes, split: true } => {
                engine::split::compress_to_target_or_split(&gs, &input, &output, bytes, &cancel, report)
            }
        }
    })
    .await
    .unwrap_or_else(|e| Err(Error::Io(e.to_string())));

    jobs.finish(&path, &flag);
    result
}

#[tauri::command]
fn cancel_compress(jobs: State<'_, Jobs>, path: String) {
    jobs.cancel(&path);
}

/// Estimates are tracked apart from compressions of the same file.
fn estimate_key(path: &str) -> String {
    format!("estimate:{path}")
}

/// The expected size after compressing with `mode`, without touching the file.
/// For a target size, the estimate is the smallest the file can get (the
/// strongest settings), which tells whether the target is reachable. With
/// splitting on, `splitEstimated` and `splitOverhead` also say how big the file
/// to be split is, from which the page works out the number of parts.
#[tauri::command]
async fn estimate_file(jobs: State<'_, Jobs>, path: String, mode: Mode) -> Result<engine::estimate::Estimate, Error> {
    let gs = engine::ghostscript::locate().ok_or(Error::GhostscriptNotFound)?;
    let key = estimate_key(&path);
    let cancel = jobs.start(&key);
    let flag = cancel.clone();

    let input = PathBuf::from(&path);
    let strongest = engine::target::settings_for(engine::target::MIN_DPI);
    let result = tauri::async_runtime::spawn_blocking(move || match mode {
        Mode::Level { level } => engine::estimate::estimate(&gs, &input, &level.settings(), &cancel),
        Mode::Target { split: false, .. } => engine::estimate::estimate(&gs, &input, &strongest, &cancel),
        Mode::Target { split: true, .. } => {
            let split_level = engine::split::SPLIT_LEVEL.settings();
            engine::estimate::estimate_split(&gs, &input, &strongest, &split_level, &cancel)
        }
    })
    .await
    .unwrap_or_else(|e| Err(Error::Io(e.to_string())));

    jobs.finish(&key, &flag);
    result
}

#[tauri::command]
fn cancel_estimate(jobs: State<'_, Jobs>, path: String) {
    jobs.cancel(&estimate_key(&path));
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .manage(Jobs::default())
        .invoke_handler(tauri::generate_handler![
            collect_files,
            ghostscript_path,
            compress_file,
            cancel_compress,
            estimate_file,
            cancel_estimate
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
