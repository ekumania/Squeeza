//! Compressing one PDF with Ghostscript.

pub mod analyze;
pub mod estimate;
pub mod ghostscript;
mod paths;
pub mod split;
pub mod target;

use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::Duration;

/// Numbers that control how hard images are squeezed.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    /// Colour and grey images above this resolution are scaled down to it.
    pub image_dpi: u32,
    /// Black-and-white (1-bit) images, usually scanned text, are scaled down to this.
    pub mono_dpi: u32,
    /// JPEG quality 1–100 for re-encoded images.
    pub jpeg_quality: u8,
    /// Only images at least this many times sharper than the target DPI are scaled down.
    /// 1.5 skips images that are barely over; 1.0 makes size follow DPI smoothly.
    pub downsample_threshold: f32,
}

/// The presets offered in the UI.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum Level {
    /// Light compression, keeps print quality.
    Low,
    /// Good for screen reading and email.
    Medium,
    /// Smallest files; images get visibly softer.
    High,
}

impl Level {
    pub fn settings(self) -> Settings {
        match self {
            Level::Low => Settings { image_dpi: 300, mono_dpi: 600, jpeg_quality: 90, downsample_threshold: 1.5 },
            Level::Medium => Settings { image_dpi: 150, mono_dpi: 300, jpeg_quality: 75, downsample_threshold: 1.5 },
            Level::High => Settings { image_dpi: 72, mono_dpi: 300, jpeg_quality: 60, downsample_threshold: 1.5 },
        }
    }
}

/// Lowest and highest image DPI a user may set by hand.
pub const CUSTOM_DPI: (u32, u32) = (36, 600);

impl Settings {
    /// The user's own image DPI and JPEG quality. Black-and-white images (scanned
    /// text) get twice the DPI, between 300 and 600, as in the presets: below
    /// 300 dpi they turn hard to read long before they save much.
    pub fn custom(image_dpi: u32, jpeg_quality: u8) -> Settings {
        let image_dpi = image_dpi.clamp(CUSTOM_DPI.0, CUSTOM_DPI.1);
        Settings {
            image_dpi,
            mono_dpi: (image_dpi * 2).clamp(300, 600),
            jpeg_quality: jpeg_quality.clamp(1, 100),
            downsample_threshold: 1.5,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub page: u32,
    pub total: Option<u32>,
    /// Which Ghostscript run this is (target-size mode runs several), from 1.
    pub pass: u32,
    /// The most runs this file can take.
    pub passes: u32,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Outcome {
    /// The smaller file was written to `output`.
    #[serde(rename_all = "camelCase")]
    Compressed { output: String, original: u64, compressed: u64 },
    /// The result was not smaller, so nothing was written and the original stays as it is.
    #[serde(rename_all = "camelCase")]
    KeptOriginal { original: u64, attempted: u64 },
    /// Target-size mode: the original is already at or under the target; nothing was written.
    #[serde(rename_all = "camelCase")]
    AlreadySmall { original: u64, target: u64 },
    /// Target-size mode: even the strongest settings stayed above the target.
    /// The smallest result was written to `output`.
    #[serde(rename_all = "camelCase")]
    TargetMissed { output: String, original: u64, compressed: u64, target: u64 },
    /// Target-size mode with splitting: even the strongest settings stayed above
    /// the target, so the file was cut into parts of at most `target` bytes each
    /// (but for single pages bigger than that, flagged `over`).
    #[serde(rename_all = "camelCase")]
    Split { parts: Vec<split::Part>, original: u64, target: u64 },
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(tag = "kind", content = "detail", rename_all = "camelCase")]
pub enum Error {
    GhostscriptNotFound,
    PasswordProtected,
    Cancelled,
    /// Ghostscript failed; carries the end of its output.
    Ghostscript(String),
    Io(String),
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e.to_string())
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::GhostscriptNotFound => write!(f, "Ghostscript not found"),
            Error::PasswordProtected => write!(f, "the PDF is password protected"),
            Error::Cancelled => write!(f, "cancelled"),
            Error::Ghostscript(m) => write!(f, "Ghostscript failed: {m}"),
            Error::Io(m) => write!(f, "{m}"),
        }
    }
}

/// `report.pdf` -> `report_compressed.pdf`, or `report_compressed (2).pdf` if that exists.
/// The app itself goes through `output_path_in`, which can also use another folder.
#[cfg(test)]
pub fn output_path(input: &Path, suffix: &str) -> PathBuf {
    let dir = input.parent().unwrap_or(Path::new("."));
    output_path_in(dir, input, suffix, |_| false)
}

/// Like `output_path`, but in `dir`, also skipping names for which `taken` says
/// yes: files being written right now that do not exist yet (two inputs with
/// the same name, from different folders, compressed at once into one folder).
pub fn output_path_in(dir: &Path, input: &Path, suffix: &str, taken: impl Fn(&Path) -> bool) -> PathBuf {
    let stem = input.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let mut candidate = dir.join(format!("{stem}{suffix}.pdf"));
    let mut n = 2;
    while candidate.exists() || taken(&candidate) || same_file(&candidate, input) {
        candidate = dir.join(format!("{stem}{suffix} ({n}).pdf"));
        n += 1;
    }
    candidate
}

/// Whether `a` names `b` (case-insensitively on Windows), so an empty suffix in
/// the same folder never overwrites the original.
fn same_file(a: &Path, b: &Path) -> bool {
    let canon = |p: &Path| p.canonicalize().ok();
    if cfg!(windows) {
        a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
            || canon(a).is_some_and(|c| Some(c) == canon(b))
    } else {
        a == b || canon(a).is_some_and(|c| Some(c) == canon(b))
    }
}

/// Keeps what is safe in a file name from a user-typed suffix: no path
/// separators or characters Windows forbids, no trailing dots or spaces.
pub fn clean_suffix(suffix: &str) -> String {
    let kept: String = suffix
        .chars()
        .filter(|c| !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') && !c.is_control())
        .collect();
    kept.trim_end_matches(['.', ' ']).to_owned()
}

/// Compresses `input` into `output` (which may be the same path, to overwrite).
///
/// Writes to a hidden temporary file next to `output` first, and only moves it into
/// place when it is smaller than the original. `cancel` is checked several times a
/// second; `on_progress` is called for every page Ghostscript finishes.
pub fn compress(
    gs: &Path,
    input: &Path,
    output: &Path,
    settings: &Settings,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(Progress),
) -> Result<Outcome, Error> {
    let original = fs::metadata(input)?.len();
    let tmp = TempFile::next_to(output);
    let compressed = run_once(gs, input, &tmp.0, settings, None, cancel, |page, total| {
        on_progress(Progress { page, total, pass: 1, passes: 1 })
    })?;
    if compressed >= original {
        return Ok(Outcome::KeptOriginal { original, attempted: compressed });
    }
    tmp.persist(output)?;
    Ok(Outcome::Compressed { output: output.to_string_lossy().into_owned(), original, compressed })
}

/// One Ghostscript run from `input` into `out`. Returns the size of `out`.
/// `on_page(page, total_pages)` is called for every page Ghostscript finishes.
pub(crate) fn run_once(
    gs: &Path,
    input: &Path,
    out: &Path,
    settings: &Settings,
    page_list: Option<&str>,
    cancel: &AtomicBool,
    mut on_page: impl FnMut(u32, Option<u32>),
) -> Result<u64, Error> {
    let gs_in = paths::input(input)?;
    let gs_out = paths::output(out)?;
    let mut cmd = Command::new(gs);
    cmd.args(ghostscript::args(settings, &gs_in.path, &gs_out.path, page_list))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn()?;

    // Progress goes to stdout, most errors to stderr; both feed one channel.
    let (tx, rx) = mpsc::channel();
    forward_lines(child.stdout.take().expect("stdout is piped"), tx.clone());
    forward_lines(child.stderr.take().expect("stderr is piped"), tx);

    let mut total = None;
    let mut pages_done = 0;
    let mut tail: Vec<String> = Vec::new();
    let status = loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Error::Cancelled);
        }
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(line) => {
                match ghostscript::parse_line(&line) {
                    ghostscript::Line::Total(n) => total = Some(n),
                    ghostscript::Line::Page(page) => {
                        pages_done += 1;
                        on_page(page, total)
                    }
                    ghostscript::Line::Other => {
                        tail.push(line);
                        if tail.len() > 20 {
                            tail.remove(0);
                        }
                    }
                }
                continue;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {}
        }
        if let Some(status) = child.try_wait()? {
            // Drain whatever is still buffered.
            for line in rx.try_iter() {
                tail.push(line);
            }
            break status;
        }
    };

    // Ghostscript exits with 0 even when it could not open the file at all
    // (password protected, badly broken): it then writes a PDF with no pages.
    // So a run only counts when every page it announced came through.
    let all_pages = matches!(total, Some(n) if n > 0 && pages_done >= n);
    if !status.success() || !all_pages {
        let text = tail.join("\n");
        if text.to_ascii_lowercase().contains("password") {
            return Err(Error::PasswordProtected);
        }
        let last: Vec<&str> = text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !is_banner(l))
            .collect();
        let start = last.len().saturating_sub(4);
        return Err(Error::Ghostscript(last[start..].join("\n")));
    }

    drop(gs_in);
    gs_out.finish()?;
    let size = fs::metadata(out)?.len();
    if size == 0 || !starts_with_pdf_header(out)? {
        return Err(Error::Ghostscript("Ghostscript produced no PDF".into()));
    }
    Ok(size)
}

/// Sends each line of `stream` to `tx` from a background thread.
fn forward_lines(stream: impl std::io::Read + Send + 'static, tx: mpsc::Sender<String>) {
    std::thread::spawn(move || {
        // Read raw lines: a message that is not valid UTF-8 must not end the stream.
        let mut reader = BufReader::new(stream);
        let mut buf = Vec::new();
        while matches!(reader.read_until(b'\n', &mut buf), Ok(n) if n > 0) {
            if tx.send(String::from_utf8_lossy(&buf).trim_end().to_owned()).is_err() {
                break;
            }
            buf.clear();
        }
    });
}

/// Ghostscript's start-up lines, which say nothing about the error.
fn is_banner(line: &str) -> bool {
    line.starts_with("GPL Ghostscript")
        || line.starts_with("Copyright")
        || line.starts_with("This software is supplied")
        || line.starts_with("see the file COPYING")
}

/// A hidden file next to the final output, deleted on drop unless persisted.
/// Being in the same folder makes the final move a cheap rename.
pub(crate) struct TempFile(pub PathBuf);

impl TempFile {
    pub fn next_to(output: &Path) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = output.parent().unwrap_or(Path::new("."));
        TempFile(dir.join(format!(".squeeza-{}-{n}.tmp", std::process::id())))
    }

    /// Moves the file to `dest`, replacing what is there.
    pub fn persist(self, dest: &Path) -> std::io::Result<()> {
        fs::rename(&self.0, dest)
        // `self` drops here; removing the old path then finds nothing, which is fine.
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn starts_with_pdf_header(p: &Path) -> std::io::Result<bool> {
    use std::io::Read;
    let mut buf = [0u8; 5];
    let n = File::open(p)?.read(&mut buf)?;
    Ok(&buf[..n] == b"%PDF-")
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A test folder; tests that need Ghostscript skip themselves when it is missing.
    pub(crate) fn setup(name: &str) -> Option<(PathBuf, PathBuf)> {
        let Some(gs) = ghostscript::locate() else {
            eprintln!("Ghostscript not found, skipping {name}");
            return None;
        };
        let d = std::env::temp_dir().join(format!("squeeza-engine-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        Some((gs, d))
    }

    /// Two pages: vector text, then a noisy 600x800 px colour image drawn at 300 dpi.
    pub(crate) const MIXED_PS: &str = "%!PS
/Helvetica findfont 20 scalefont setfont 72 720 moveto (Squeeza test - digital page) show showpage
/w 600 def /h 800 def /row w 3 mul string def
gsave 72 72 translate 144 192 scale
w h 8 [w 0 0 h neg 0 h] { 0 1 w 3 mul 1 sub { row exch rand -16 bitshift 63 and 128 add put } for row }
false 3 colorimage grestore showpage
";

    pub(crate) fn make_pdf(gs: &Path, dir: &Path, name: &str, ps: &str, extra: &[&str]) -> PathBuf {
        let ps_path = dir.join("in.ps");
        fs::write(&ps_path, ps).unwrap();
        let out = dir.join("made.pdf");
        let status = Command::new(gs)
            .args(["-q", "-dSAFER", "-dBATCH", "-dNOPAUSE", "-sDEVICE=pdfwrite"])
            .args(["-dAutoFilterColorImages=false", "-dColorImageFilter=/FlateEncode", "-dDownsampleColorImages=false"])
            .args(extra)
            .arg(format!("-sOutputFile={}", out.display()))
            .arg(&ps_path)
            .status()
            .unwrap();
        assert!(status.success());
        // Rename in Rust so the final name may contain Thai characters.
        let named = dir.join(name);
        fs::rename(&out, &named).unwrap();
        named
    }

    pub(crate) fn no_temp_files_left(dir: &Path) -> bool {
        fs::read_dir(dir).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().ends_with(".tmp"))
    }

    #[test]
    fn compresses_image_pages_and_reports_progress() {
        let Some((gs, d)) = setup("basic") else { return };
        let input = make_pdf(&gs, &d, "mixed.pdf", MIXED_PS, &[]);
        let output = output_path(&input, "_compressed");
        let mut seen = Vec::new();
        let outcome = compress(&gs, &input, &output, &Level::Medium.settings(), &AtomicBool::new(false), |p| seen.push(p))
            .unwrap();
        let Outcome::Compressed { original, compressed, .. } = outcome else { panic!("{outcome:?}") };
        assert!(compressed * 3 < original, "{original} -> {compressed}");
        assert!(starts_with_pdf_header(&output).unwrap());
        assert_eq!(seen.last(), Some(&Progress { page: 2, total: Some(2), pass: 1, passes: 1 }));
        assert!(no_temp_files_left(&d));
    }

    #[test]
    fn stronger_levels_give_smaller_files() {
        let Some((gs, d)) = setup("levels") else { return };
        let input = make_pdf(&gs, &d, "mixed.pdf", MIXED_PS, &[]);
        let size = |level: Level| {
            let out = output_path(&input, &format!("_{level:?}"));
            match compress(&gs, &input, &out, &level.settings(), &AtomicBool::new(false), |_| {}).unwrap() {
                Outcome::Compressed { compressed, .. } => compressed,
                other => panic!("{other:?}"),
            }
        };
        let (low, medium, high) = (size(Level::Low), size(Level::Medium), size(Level::High));
        assert!(low > medium && medium > high, "low {low}, medium {medium}, high {high}");
    }

    #[test]
    fn handles_thai_file_names() {
        let Some((gs, d)) = setup("thai") else { return };
        let input = make_pdf(&gs, &d, "รายงาน ประจำปี.pdf", MIXED_PS, &[]);
        let output = output_path(&input, "_บีบแล้ว");
        let outcome = compress(&gs, &input, &output, &Level::Medium.settings(), &AtomicBool::new(false), |_| {});
        assert!(matches!(outcome, Ok(Outcome::Compressed { .. })), "{outcome:?}");
        assert!(output.ends_with("รายงาน ประจำปี_บีบแล้ว.pdf"));
        assert!(output.is_file());
    }

    #[test]
    fn keeps_original_when_result_is_not_smaller() {
        let Some((gs, d)) = setup("tiny") else { return };
        // A minimal hand-written PDF; Ghostscript's rewrite adds metadata and comes out bigger.
        let tiny = b"%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 200]>>endobj\ntrailer<</Root 1 0 R>>\n%%EOF\n";
        let input = d.join("tiny.pdf");
        fs::write(&input, tiny).unwrap();
        let output = output_path(&input, "_compressed");
        let outcome = compress(&gs, &input, &output, &Level::Medium.settings(), &AtomicBool::new(false), |_| {}).unwrap();
        assert!(matches!(outcome, Outcome::KeptOriginal { .. }), "{outcome:?}");
        assert!(!output.exists());
        assert!(no_temp_files_left(&d));
    }

    #[test]
    fn reports_password_protected_files() {
        let Some((gs, d)) = setup("password") else { return };
        let input = make_pdf(&gs, &d, "locked.pdf", MIXED_PS, &["-sOwnerPassword=owner", "-sUserPassword=user"]);
        let output = output_path(&input, "_compressed");
        let outcome = compress(&gs, &input, &output, &Level::Medium.settings(), &AtomicBool::new(false), |_| {});
        assert_eq!(outcome, Err(Error::PasswordProtected));
        assert!(no_temp_files_left(&d));
    }

    #[test]
    fn reports_broken_files() {
        let Some((gs, d)) = setup("broken") else { return };
        let input = d.join("broken.pdf");
        fs::write(&input, b"%PDF-1.4\nthis is not really a pdf\n").unwrap();
        let output = output_path(&input, "_compressed");
        let outcome = compress(&gs, &input, &output, &Level::Medium.settings(), &AtomicBool::new(false), |_| {});
        assert!(matches!(outcome, Err(Error::Ghostscript(_))), "{outcome:?}");
        assert!(!output.exists());
        assert!(no_temp_files_left(&d));
    }

    #[test]
    fn cancel_stops_and_cleans_up() {
        let Some((gs, d)) = setup("cancel") else { return };
        let input = make_pdf(&gs, &d, "mixed.pdf", MIXED_PS, &[]);
        let output = output_path(&input, "_compressed");
        let outcome = compress(&gs, &input, &output, &Level::Medium.settings(), &AtomicBool::new(true), |_| {});
        assert_eq!(outcome, Err(Error::Cancelled));
        assert!(!output.exists());
        assert!(no_temp_files_left(&d));
    }

    #[test]
    fn output_names_do_not_overwrite() {
        let d = std::env::temp_dir().join(format!("squeeza-engine-names-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        let input = d.join("a.pdf");
        assert_eq!(output_path(&input, "_compressed"), d.join("a_compressed.pdf"));
        fs::write(d.join("a_compressed.pdf"), b"x").unwrap();
        assert_eq!(output_path(&input, "_compressed"), d.join("a_compressed (2).pdf"));

        // Names being written right now are skipped too.
        let taken = d.join("a_compressed (2).pdf");
        assert_eq!(output_path_in(&d, &input, "_compressed", |p| p == taken), d.join("a_compressed (3).pdf"));

        // An empty suffix in the original's own folder never lands on the original.
        fs::write(&input, b"%PDF-").unwrap();
        assert_eq!(output_path(&input, ""), d.join("a (2).pdf"));
        // In another folder it keeps the plain name.
        let other = d.join("out");
        fs::create_dir_all(&other).unwrap();
        assert_eq!(output_path_in(&other, &input, "", |_| false), other.join("a.pdf"));
    }

    #[test]
    fn suffixes_lose_unsafe_characters() {
        assert_eq!(clean_suffix("_small"), "_small");
        assert_eq!(clean_suffix(" ย่อ"), " ย่อ");
        assert_eq!(clean_suffix("../x:y*?"), "..xy");
        assert_eq!(clean_suffix("_v2. "), "_v2");
    }

    #[test]
    fn custom_settings_stay_in_range() {
        let s = Settings::custom(150, 75);
        assert_eq!((s.image_dpi, s.mono_dpi, s.jpeg_quality), (150, 300, 75));
        let s = Settings::custom(1000, 0);
        assert_eq!((s.image_dpi, s.mono_dpi, s.jpeg_quality), (600, 600, 1));
        assert_eq!(Settings::custom(10, 50).image_dpi, 36);
    }
}
