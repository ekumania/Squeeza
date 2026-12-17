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

/// How hard to compress, as chosen in the UI.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Mode {
    /// A quality preset.
    Level { level: Level },
    /// As close under this many bytes as possible.
    Target { bytes: u64 },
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

/// Compresses one file next to the original as `<name>_compressed.pdf`.
/// Sends `compress-progress` events while it runs.
#[tauri::command]
async fn compress_file(
    app: AppHandle,
    jobs: State<'_, Jobs>,
    path: String,
    mode: Mode,
) -> Result<Outcome, Error> {
    let gs = engine::ghostscript::locate().ok_or(Error::GhostscriptNotFound)?;
    let cancel = Arc::new(AtomicBool::new(false));
    jobs.0.lock().unwrap().insert(path.clone(), cancel.clone());

    let input = PathBuf::from(&path);
    let output = engine::output_path(&input, "_compressed");
    let event_path = path.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let report = |progress| {
            let _ = app.emit("compress-progress", ProgressEvent { path: event_path.clone(), progress });
        };
        match mode {
            Mode::Level { level } => engine::compress(&gs, &input, &output, &level.settings(), &cancel, report),
            Mode::Target { bytes } => {
                engine::target::compress_to_target(&gs, &input, &output, bytes, &cancel, report)
            }
        }
    })
    .await
    .unwrap_or_else(|e| Err(Error::Io(e.to_string())));

    jobs.0.lock().unwrap().remove(&path);
    result
}

#[tauri::command]
fn cancel_compress(jobs: State<'_, Jobs>, path: String) {
    if let Some(flag) = jobs.0.lock().unwrap().get(&path) {
        flag.store(true, Ordering::Relaxed);
    }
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
            cancel_compress
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
