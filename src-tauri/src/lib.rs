mod engine;
mod files;

use engine::{Error, Level, Outcome, Progress, Settings};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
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

    /// Forgets `flag`, unless a newer job for the same key has replaced it.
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

/// The Ghostscript picked by hand in Settings, used instead of the one
/// `ghostscript::locate` finds.
#[derive(Default)]
struct GsChoice(Mutex<Option<PathBuf>>);

impl GsChoice {
    fn path(&self) -> Result<PathBuf, Error> {
        let chosen = self.0.lock().unwrap().clone().filter(|p| p.is_file());
        chosen.or_else(engine::ghostscript::locate).ok_or(Error::GhostscriptNotFound)
    }
}

/// Output files being written right now. Their names count as taken although
/// the files do not exist yet, so two jobs writing into one folder never pick
/// the same name.
#[derive(Default)]
struct Writing(Mutex<HashSet<PathBuf>>);

/// How hard to compress, as chosen in the UI.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Mode {
    /// A quality preset.
    Level { level: Level },
    /// The user's own image DPI and JPEG quality (see `Settings::custom`).
    #[serde(rename_all = "camelCase")]
    Custom { image_dpi: u32, jpeg_quality: u8 },
    /// As close under this many bytes as possible. With `split`, a file that
    /// cannot get that small is compressed at `split_level` and cut into parts
    /// of at most this many bytes.
    #[serde(rename_all = "camelCase")]
    Target {
        bytes: u64,
        #[serde(default)]
        split: bool,
        #[serde(default = "default_split_level")]
        split_level: Level,
    },
}

fn default_split_level() -> Level {
    engine::split::SPLIT_LEVEL
}

/// Where compressed files go, from Settings.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct OutputOptions {
    /// One folder for every output; none (or empty) means next to each original.
    folder: Option<String>,
    /// Added to the original's name; none means `_compressed`.
    suffix: Option<String>,
}

impl OutputOptions {
    /// The output path for `input`, held in `writing` until `release`.
    fn reserve(&self, input: &Path, writing: &Writing) -> Result<PathBuf, Error> {
        let dir = match self.folder.as_deref().filter(|f| !f.trim().is_empty()) {
            Some(folder) => {
                let dir = PathBuf::from(folder);
                std::fs::create_dir_all(&dir)?;
                dir
            }
            None => input.parent().map(Path::to_path_buf).unwrap_or_default(),
        };
        let suffix = match &self.suffix {
            Some(s) => engine::clean_suffix(s),
            None => "_compressed".into(),
        };
        let mut taken = writing.0.lock().unwrap();
        let output = engine::output_path_in(&dir, input, &suffix, |p| taken.contains(p));
        taken.insert(output.clone());
        Ok(output)
    }
}

fn release(writing: &Writing, output: &Path) {
    writing.0.lock().unwrap().remove(output);
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GsInfo {
    path: String,
    /// `None` when the file does not run as Ghostscript.
    version: Option<String>,
    /// Picked by hand in Settings, rather than found.
    chosen: bool,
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

/// The Ghostscript in use and its version, or null when there is none.
#[tauri::command]
fn ghostscript_info(choice: State<'_, GsChoice>) -> Option<GsInfo> {
    let chosen = choice.0.lock().unwrap().clone();
    let path = choice.path().ok()?;
    Some(GsInfo {
        version: engine::ghostscript::version(&path),
        chosen: chosen.as_ref() == Some(&path),
        path: path.to_string_lossy().into_owned(),
    })
}

/// Uses the Ghostscript at `path` from now on, or the one Squeeza finds by
/// itself when `path` is null. Refuses a file that does not run as Ghostscript.
#[tauri::command]
fn set_ghostscript_path(choice: State<'_, GsChoice>, path: Option<String>) -> Result<Option<GsInfo>, Error> {
    let path = path.filter(|p| !p.trim().is_empty()).map(PathBuf::from);
    if let Some(p) = &path
        && engine::ghostscript::version(p).is_none()
    {
        return Err(Error::GhostscriptNotFound);
    }
    *choice.0.lock().unwrap() = path;
    Ok(ghostscript_info(choice))
}

/// With a password, a decrypted copy of `path` that the engine reads instead
/// (removed when dropped); without one, nothing.
fn unlocked(
    gs: &Path,
    path: &Path,
    password: Option<&str>,
    cancel: &AtomicBool,
) -> Result<Option<engine::unlock::Unlocked>, Error> {
    password.filter(|p| !p.is_empty()).map(|p| engine::unlock::unlock(gs, path, p, cancel)).transpose()
}

/// Puts the size of the file the user gave back into `outcome`, which was
/// worked out on its decrypted copy.
fn with_original(outcome: Outcome, size: u64) -> Outcome {
    match outcome {
        Outcome::Compressed { output, compressed, repaired, .. } => {
            Outcome::Compressed { output, original: size, compressed, repaired }
        }
        Outcome::KeptOriginal { attempted, .. } => Outcome::KeptOriginal { original: size, attempted },
        Outcome::AlreadySmall { target, .. } => Outcome::AlreadySmall { original: size, target },
        Outcome::TargetMissed { output, compressed, target, repaired, .. } => {
            Outcome::TargetMissed { output, original: size, compressed, target, repaired }
        }
        Outcome::Split { parts, target, pages_per_part, repaired, .. } => {
            Outcome::Split { parts, original: size, target, pages_per_part, repaired }
        }
    }
}

/// Compresses one file, by default next to the original as `<name>_compressed.pdf`
/// (or `<name>_compressed_part1.pdf`, … when it is split); `output` can change
/// the folder and the suffix. `pages_per_part` cuts the result into parts of
/// at most that many pages; `password` opens a protected file (the result has
/// none). Sends `compress-progress` events while it runs.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn compress_file(
    app: AppHandle,
    jobs: State<'_, Jobs>,
    choice: State<'_, GsChoice>,
    writing: State<'_, Writing>,
    path: String,
    mode: Mode,
    output: Option<OutputOptions>,
    pages_per_part: Option<u32>,
    password: Option<String>,
) -> Result<Outcome, Error> {
    let gs = choice.path()?;
    let given = PathBuf::from(&path);
    let output = output.unwrap_or_default().reserve(&given, &writing)?;
    let cancel = jobs.start(&path);
    let flag = cancel.clone();

    let event_path = path.clone();
    let out = output.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let report = |progress| {
            let _ = app.emit("compress-progress", ProgressEvent { path: event_path.clone(), progress });
        };
        let copy = unlocked(&gs, &given, password.as_deref(), &cancel)?;
        let input = copy.as_ref().map_or(given.clone(), |c| c.path.clone());
        let outcome = match mode {
            Mode::Level { level } => engine::compress(&gs, &input, &out, &level.settings(), &cancel, report),
            Mode::Custom { image_dpi, jpeg_quality } => {
                engine::compress(&gs, &input, &out, &Settings::custom(image_dpi, jpeg_quality), &cancel, report)
            }
            Mode::Target { bytes, split: false, .. } => {
                engine::target::compress_to_target(&gs, &input, &out, bytes, &cancel, report)
            }
            Mode::Target { bytes, split: true, split_level } => engine::split::compress_to_target_or_split(
                &gs,
                &input,
                &out,
                bytes,
                &split_level.settings(),
                pages_per_part,
                &cancel,
                report,
            ),
        }?;
        let outcome = match pages_per_part {
            Some(n) => engine::split::limit_pages(outcome, &input, &out, n, &cancel, report)?,
            None => outcome,
        };
        Ok(match copy {
            Some(_) => with_original(outcome, std::fs::metadata(&given)?.len()),
            None => outcome,
        })
    })
    .await
    .unwrap_or_else(|e| Err(Error::Io(e.to_string())));

    release(&writing, &output);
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
/// to be split is (at the split level), from which the page works out the number of parts.
#[tauri::command]
async fn estimate_file(
    jobs: State<'_, Jobs>,
    choice: State<'_, GsChoice>,
    path: String,
    mode: Mode,
    password: Option<String>,
) -> Result<engine::estimate::Estimate, Error> {
    let gs = choice.path()?;
    let key = estimate_key(&path);
    let cancel = jobs.start(&key);
    let flag = cancel.clone();

    let given = PathBuf::from(&path);
    let strongest = engine::target::settings_for(engine::target::MIN_DPI);
    let result = tauri::async_runtime::spawn_blocking(move || {
        let copy = unlocked(&gs, &given, password.as_deref(), &cancel)?;
        let input = copy.as_ref().map_or(given.clone(), |c| c.path.clone());
        let mut estimate = estimate_with_mode(&gs, &input, mode, &strongest, &cancel)?;
        if copy.is_some() {
            estimate.original = std::fs::metadata(&given)?.len();
        }
        Ok(estimate)
    })
    .await
    .unwrap_or_else(|e| Err(Error::Io(e.to_string())));

    jobs.finish(&key, &flag);
    result
}

fn estimate_with_mode(
    gs: &Path,
    input: &Path,
    mode: Mode,
    strongest: &Settings,
    cancel: &AtomicBool,
) -> Result<engine::estimate::Estimate, Error> {
    match mode {
        Mode::Level { level } => engine::estimate::estimate(gs, input, &level.settings(), cancel),
        Mode::Custom { image_dpi, jpeg_quality } => {
            engine::estimate::estimate(gs, input, &Settings::custom(image_dpi, jpeg_quality), cancel)
        }
        Mode::Target { split: false, .. } => engine::estimate::estimate(gs, input, strongest, cancel),
        Mode::Target { split: true, split_level, .. } => {
            engine::estimate::estimate_split(gs, input, strongest, &split_level.settings(), cancel)
        }
    }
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
        .manage(GsChoice::default())
        .manage(Writing::default())
        .invoke_handler(tauri::generate_handler![
            collect_files,
            ghostscript_info,
            set_ghostscript_path,
            compress_file,
            cancel_compress,
            estimate_file,
            cancel_estimate
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_read_from_the_page() {
        let m: Mode = serde_json::from_str(r#"{"kind":"custom","imageDpi":120,"jpegQuality":70}"#).unwrap();
        assert!(matches!(m, Mode::Custom { image_dpi: 120, jpeg_quality: 70 }));
        let m: Mode = serde_json::from_str(r#"{"kind":"target","bytes":5,"split":true,"splitLevel":"high"}"#).unwrap();
        assert!(matches!(m, Mode::Target { bytes: 5, split: true, split_level: Level::High }));
        // Older pages send no split level.
        let m: Mode = serde_json::from_str(r#"{"kind":"target","bytes":5}"#).unwrap();
        assert!(matches!(m, Mode::Target { split: false, split_level: Level::Medium, .. }));
    }

    #[test]
    fn outputs_go_where_settings_say_and_never_clash() {
        let d = std::env::temp_dir().join(format!("squeeza-lib-out-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("a")).unwrap();
        std::fs::create_dir_all(d.join("b")).unwrap();
        let writing = Writing::default();

        // Default: next to the original.
        let next_to = OutputOptions::default().reserve(&d.join("a").join("x.pdf"), &writing).unwrap();
        assert_eq!(next_to, d.join("a").join("x_compressed.pdf"));

        // One output folder (made when missing): two x.pdf at once get two names.
        let opts = OutputOptions { folder: Some(d.join("out").to_string_lossy().into()), suffix: Some("_s".into()) };
        let first = opts.reserve(&d.join("a").join("x.pdf"), &writing).unwrap();
        let second = opts.reserve(&d.join("b").join("x.pdf"), &writing).unwrap();
        assert_eq!(first, d.join("out").join("x_s.pdf"));
        assert_eq!(second, d.join("out").join("x_s (2).pdf"));
        assert!(d.join("out").is_dir());

        release(&writing, &first);
        assert_eq!(opts.reserve(&d.join("b").join("x.pdf"), &writing).unwrap(), first);
    }
}
