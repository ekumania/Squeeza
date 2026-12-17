//! Compressing one PDF with Ghostscript.

pub mod ghostscript;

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
            Level::Low => Settings { image_dpi: 300, mono_dpi: 600, jpeg_quality: 90 },
            Level::Medium => Settings { image_dpi: 150, mono_dpi: 300, jpeg_quality: 75 },
            Level::High => Settings { image_dpi: 72, mono_dpi: 300, jpeg_quality: 60 },
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub page: u32,
    pub total: Option<u32>,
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
pub fn output_path(input: &Path, suffix: &str) -> PathBuf {
    let dir = input.parent().unwrap_or(Path::new("."));
    let stem = input.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let mut candidate = dir.join(format!("{stem}{suffix}.pdf"));
    let mut n = 2;
    while candidate.exists() {
        candidate = dir.join(format!("{stem}{suffix} ({n}).pdf"));
        n += 1;
    }
    candidate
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
    let tmp = temp_path(output);
    let _cleanup = RemoveOnDrop(&tmp);

    let mut cmd = Command::new(gs);
    cmd.args(ghostscript::args(settings))
        .stdin(Stdio::from(File::open(input)?))
        .stdout(Stdio::from(File::create(&tmp)?))
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn()?;

    let (tx, rx) = mpsc::channel();
    let stderr = child.stderr.take().expect("stderr is piped");
    std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });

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
                        on_progress(Progress { page, total })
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

    let compressed = fs::metadata(&tmp)?.len();
    if compressed == 0 || !starts_with_pdf_header(&tmp)? {
        return Err(Error::Ghostscript("Ghostscript produced no PDF".into()));
    }
    if compressed >= original {
        return Ok(Outcome::KeptOriginal { original, attempted: compressed });
    }
    fs::rename(&tmp, output)?;
    Ok(Outcome::Compressed { output: output.to_string_lossy().into_owned(), original, compressed })
}

/// Ghostscript's start-up lines, which say nothing about the error.
fn is_banner(line: &str) -> bool {
    line.starts_with("GPL Ghostscript")
        || line.starts_with("Copyright")
        || line.starts_with("This software is supplied")
        || line.starts_with("see the file COPYING")
}

fn temp_path(output: &Path) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = output.parent().unwrap_or(Path::new("."));
    dir.join(format!(".squeeza-{}-{n}.tmp", std::process::id()))
}

fn starts_with_pdf_header(p: &Path) -> std::io::Result<bool> {
    use std::io::Read;
    let mut buf = [0u8; 5];
    let n = File::open(p)?.read(&mut buf)?;
    Ok(&buf[..n] == b"%PDF-")
}

struct RemoveOnDrop<'a>(&'a Path);

impl Drop for RemoveOnDrop<'_> {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A test folder; tests that need Ghostscript skip themselves when it is missing.
    fn setup(name: &str) -> Option<(PathBuf, PathBuf)> {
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
    const MIXED_PS: &str = "%!PS
/Helvetica findfont 20 scalefont setfont 72 720 moveto (Squeeza test - digital page) show showpage
/w 600 def /h 800 def /row w 3 mul string def
gsave 72 72 translate 144 192 scale
w h 8 [w 0 0 h neg 0 h] { 0 1 w 3 mul 1 sub { row exch rand -16 bitshift 63 and 128 add put } for row }
false 3 colorimage grestore showpage
";

    fn make_pdf(gs: &Path, dir: &Path, name: &str, ps: &str, extra: &[&str]) -> PathBuf {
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

    fn no_temp_files_left(dir: &Path) -> bool {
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
        assert_eq!(seen.last(), Some(&Progress { page: 2, total: Some(2) }));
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
    }
}
