//! Finding the Ghostscript executable and building its command line.

use super::Settings;
use std::path::{Path, PathBuf};

/// Where to look for Ghostscript, in order:
/// 1. `SQUEEZA_GS` environment variable (handy for tests and odd installs)
/// 2. the copy shipped with Squeeza: `gs\gswin64c.exe` (or `gswin32c.exe` in
///    the 32-bit build) next to the Squeeza executable, or `gs.exe` beside it.
///    The installer and the portable zip both put it there.
/// 3. the standard install folders (`C:\Program Files\gs\gs*\bin`, Homebrew)
/// 4. `PATH`
pub fn locate() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("SQUEEZA_GS").map(PathBuf::from)
        && p.is_file() {
            return Some(p);
        }
    if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf))
        && let Some(p) = bundled(&dir) {
            return Some(p);
        }
    if let Some(p) = standard_install() {
        return Some(p);
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .flat_map(|d| CONSOLE_NAMES.iter().map(move |n| d.join(n)))
        .find(|p| p.is_file())
}

/// The version a Ghostscript executable reports (`gs --version`), or `None`
/// when `path` is not a Ghostscript that runs.
pub fn version(path: &Path) -> Option<String> {
    let mut cmd = std::process::Command::new(path);
    cmd.arg("--version").stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = cmd.output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    // A version is digits and dots, like "10.08.1".
    let looks_right = !text.is_empty() && text.chars().all(|c| c.is_ascii_digit() || c == '.');
    (out.status.success() && looks_right).then_some(text)
}

/// Ghostscript's closing note when it had to repair or skip broken parts of a
/// file. It still exits with 0, and pages may have lost images or text.
pub fn is_repair_notice(line: &str) -> bool {
    line.contains("This file had errors that were repaired or ignored")
}

/// Ghostscript's messages for a file it could not read at all.
pub fn is_unreadable_notice(text: &str) -> bool {
    text.contains("Couldn't initialise file") || text.contains("No pages will be processed")
}

/// Ghostscript's console program names, the build matching Squeeza's own first.
#[cfg(all(windows, target_pointer_width = "64"))]
const CONSOLE_NAMES: &[&str] = &["gswin64c.exe", "gswin32c.exe", "gs.exe"];
#[cfg(all(windows, not(target_pointer_width = "64")))]
const CONSOLE_NAMES: &[&str] = &["gswin32c.exe", "gs.exe"];
#[cfg(not(windows))]
const CONSOLE_NAMES: &[&str] = &["gs"];

/// The Ghostscript shipped beside the Squeeza executable in `exe_dir`.
fn bundled(exe_dir: &Path) -> Option<PathBuf> {
    let in_folder = CONSOLE_NAMES.iter().map(|n| exe_dir.join("gs").join(n));
    let beside = CONSOLE_NAMES.last().map(|n| exe_dir.join(n));
    in_folder.chain(beside).find(|p| p.is_file())
}

#[cfg(windows)]
fn standard_install() -> Option<PathBuf> {
    let mut found = Vec::new();
    // A 32-bit Squeeza sees the 32-bit folder as ProgramFiles; ProgramW6432 is
    // the 64-bit one on 64-bit Windows.
    for root in ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"]
        .into_iter()
        .filter_map(std::env::var_os)
    {
        let Ok(read) = std::fs::read_dir(Path::new(&root).join("gs")) else { continue };
        for entry in read.flatten() {
            let bin = entry.path().join("bin");
            if let Some(exe) = CONSOLE_NAMES.iter().map(|n| bin.join(n)).find(|p| p.is_file()) {
                found.push((version_key(&entry.file_name().to_string_lossy()), exe));
            }
        }
    }
    found.into_iter().max_by(|a, b| a.0.cmp(&b.0)).map(|(_, p)| p)
}

#[cfg(not(windows))]
fn standard_install() -> Option<PathBuf> {
    ["/opt/homebrew/bin/gs", "/usr/local/bin/gs", "/usr/bin/gs"]
        .iter()
        .map(PathBuf::from)
        .find(|p| p.is_file())
}

/// "gs10.08.1" -> [10, 8, 1], so gs10 sorts above gs9.
#[cfg_attr(not(windows), allow(dead_code))]
fn version_key(dir_name: &str) -> Vec<u32> {
    dir_name
        .trim_start_matches(|c: char| !c.is_ascii_digit())
        .split('.')
        .map(|part| part.parse().unwrap_or(0))
        .collect()
}

/// JPEG quality 1–100 (like most image apps) to the QFactor Ghostscript wants,
/// using libjpeg's own quality scale: 50 -> 1.0, 75 -> 0.5, 90 -> 0.2.
pub fn qfactor(quality: u8) -> f32 {
    let q = quality.clamp(1, 100) as f32;
    let scale = if q < 50.0 { 5000.0 / q } else { 200.0 - 2.0 * q };
    (scale / 100.0).max(0.01)
}

/// Arguments for one run from `input` to `output`, both paths Ghostscript can open
/// (see `paths`).
/// `page_list` ("1,5,9") limits the run to those pages; `None` means all of them.
pub fn args(s: &Settings, input: &Path, output: &Path, page_list: Option<&str>) -> Vec<String> {
    let q = qfactor(s.jpeg_quality);
    let dict = |samples: &str| format!("<< /QFactor {q:.2} /Blend 1 /HSamples {samples} /VSamples {samples} >>");
    let color = dict("[2 1 1 2]");
    let gray = dict("[1 1 1 1]");
    let mut a: Vec<String> = [
        "-dSAFER",
        "-dBATCH",
        "-dNOPAUSE",
        "-sDEVICE=pdfwrite",
        "-dCompatibilityLevel=1.5",
        "-dPDFSETTINGS=/ebook",
        "-dDetectDuplicateImages=true",
        "-dCompressFonts=true",
        "-dSubsetFonts=true",
        // Re-encode every photo-like image as JPEG at our quality. Left on auto,
        // Ghostscript often keeps images lossless and the quality setting does nothing.
        "-dAutoFilterColorImages=false",
        "-dAutoFilterGrayImages=false",
        "-dColorImageFilter=/DCTEncode",
        "-dGrayImageFilter=/DCTEncode",
        "-dPassThroughJPEGImages=false",
        "-dPassThroughJPXImages=false",
        "-dDownsampleColorImages=true",
        "-dDownsampleGrayImages=true",
        "-dDownsampleMonoImages=true",
        "-dColorImageDownsampleType=/Bicubic",
        "-dGrayImageDownsampleType=/Bicubic",
        // Black-and-white scans: plain subsampling keeps text edges crisp.
        "-dMonoImageDownsampleType=/Subsample",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    a.push(format!("-dColorImageResolution={}", s.image_dpi));
    a.push(format!("-dGrayImageResolution={}", s.image_dpi));
    a.push(format!("-dMonoImageResolution={}", s.mono_dpi));
    // Images are only scaled down when they are this many times sharper than the target DPI.
    for kind in ["Color", "Gray", "Mono"] {
        a.push(format!("-d{kind}ImageDownsampleThreshold={:.2}", s.downsample_threshold));
    }
    if let Some(list) = page_list {
        a.push(format!("-sPageList={list}"));
    }
    a.push(format!("-sOutputFile={}", super::paths::escape_output(output)));
    a.push("-c".into());
    a.push(format!(
        "<< /ColorImageDict {color} /ColorACSImageDict {color} /GrayImageDict {gray} /GrayACSImageDict {gray} >> setdistillerparams"
    ));
    a.push("-f".into());
    a.push(input.to_string_lossy().into_owned());
    a
}

/// Arguments to open a password-protected `input` and write it unprotected,
/// changing as little as Ghostscript allows: no image is scaled, JPEGs pass
/// through as they are, and other images are stored losslessly.
pub fn unlock_args(password: &str, input: &Path, output: &Path) -> Vec<String> {
    let mut a: Vec<String> = [
        "-dSAFER",
        "-dBATCH",
        "-dNOPAUSE",
        "-sDEVICE=pdfwrite",
        "-dPDFSETTINGS=/default",
        "-dDownsampleColorImages=false",
        "-dDownsampleGrayImages=false",
        "-dDownsampleMonoImages=false",
        "-dAutoFilterColorImages=false",
        "-dAutoFilterGrayImages=false",
        "-dColorImageFilter=/FlateEncode",
        "-dGrayImageFilter=/FlateEncode",
        "-dPassThroughJPEGImages=true",
        "-dPassThroughJPXImages=true",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    a.push(format!("-sPDFPassword={password}"));
    a.push(format!("-sOutputFile={}", super::paths::escape_output(output)));
    a.push("-f".into());
    a.push(input.to_string_lossy().into_owned());
    a
}

/// What a line of Ghostscript output says about progress.
#[derive(Debug, PartialEq)]
pub enum Line {
    /// "Processing pages 1 through 12." -> 12 pages in total
    Total(u32),
    /// "Page 3"
    Page(u32),
    Other,
}

pub fn parse_line(line: &str) -> Line {
    let line = line.trim();
    if let Some(rest) = line.strip_prefix("Processing pages ") {
        let rest = rest.trim_end_matches('.');
        // "1 through 12" for a whole file, "2,5,9" with -sPageList.
        let nums: Vec<u32> = rest.split(" through ").filter_map(|n| n.trim().parse().ok()).collect();
        if let [first, last] = nums[..] {
            return Line::Total(last.saturating_sub(first) + 1);
        }
        let listed: Option<Vec<u32>> = rest.split(',').map(|n| n.trim().parse().ok()).collect();
        if let Some(listed) = listed.filter(|l| !l.is_empty()) {
            return Line::Total(listed.len() as u32);
        }
    } else if let Some(n) = line.strip_prefix("Page ").and_then(|n| n.parse().ok()) {
        return Line::Page(n);
    }
    Line::Other
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_bundled_copy_in_its_folder_first() {
        let dir = std::env::temp_dir().join(format!("squeeza-gs-bundled-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("gs")).unwrap();
        assert_eq!(bundled(&dir), None);
        // Elsewhere the program is called gs, like the folder.
        if cfg!(windows) {
            let beside = dir.join(CONSOLE_NAMES.last().unwrap());
            std::fs::write(&beside, b"").unwrap();
            assert_eq!(bundled(&dir), Some(beside));
        }
        let in_folder = dir.join("gs").join(CONSOLE_NAMES[0]);
        std::fs::write(&in_folder, b"").unwrap();
        assert_eq!(bundled(&dir), Some(in_folder));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn versions_sort_numerically() {
        assert!(version_key("gs10.08.1") > version_key("gs9.56.1"));
        assert_eq!(version_key("gs10.08.1"), vec![10, 8, 1]);
    }

    #[test]
    fn version_tells_ghostscript_apart() {
        assert_eq!(version(Path::new("no-such-ghostscript.exe")), None);
        if let Some(gs) = locate() {
            let v = version(&gs).expect("the Ghostscript found reports a version");
            assert!(v.starts_with(char::is_numeric), "{v}");
        }
    }

    #[test]
    fn quality_maps_to_libjpeg_scale() {
        assert!((qfactor(50) - 1.0).abs() < 1e-6);
        assert!((qfactor(75) - 0.5).abs() < 1e-6);
        assert!((qfactor(90) - 0.2).abs() < 1e-6);
        assert!(qfactor(100) > 0.0);
        assert!(qfactor(10) > qfactor(40));
    }

    #[test]
    fn reads_progress_lines() {
        assert_eq!(parse_line("Processing pages 1 through 12."), Line::Total(12));
        assert_eq!(parse_line("Processing pages 3 through 4."), Line::Total(2));
        assert_eq!(parse_line("Processing pages 2,5."), Line::Total(2));
        assert_eq!(parse_line("Processing pages 7."), Line::Total(1));
        assert_eq!(parse_line("Page 7\r"), Line::Page(7));
        assert_eq!(parse_line("GPL Ghostscript 10.08.1"), Line::Other);
    }
}
