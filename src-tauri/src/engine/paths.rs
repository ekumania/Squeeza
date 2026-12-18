//! File paths Ghostscript can open.
//!
//! On Windows, Ghostscript cannot open paths outside the ANSI code page: a Thai
//! file or folder name fails with `/undefinedfilename`. Piping the file through
//! stdin avoids names but is about 20x slower (Ghostscript reads stdin in tiny
//! pieces), so instead each path is turned into one Ghostscript can open:
//!
//! 1. a path that is plain ASCII is used as it is;
//! 2. otherwise its 8.3 short form (`C:\RAYNGA~1\68C0~1.PDF`), when the drive has them;
//! 3. otherwise the file is hard-linked (or, across drives, copied) into an ASCII
//!    work folder, and outputs are written there and moved into place afterwards.
//!
//! macOS and Linux take UTF-8 paths, so there every path is used as it is.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// An input path for Ghostscript; removes its stand-in copy, if one was made, on drop.
pub struct GsInput {
    pub path: PathBuf,
    stand_in: Option<PathBuf>,
}

impl Drop for GsInput {
    fn drop(&mut self) {
        if let Some(p) = &self.stand_in {
            let _ = fs::remove_file(p);
        }
    }
}

/// Where Ghostscript writes, and how the result reaches the real output path.
pub struct GsOutput {
    pub path: PathBuf,
    /// When Ghostscript writes to a stand-in, the real path to move it to afterwards.
    move_to: Option<PathBuf>,
}

impl GsOutput {
    /// Moves a stand-in result into place. Nothing to do when Ghostscript wrote there directly.
    pub fn finish(self) -> io::Result<()> {
        if let Some(dest) = &self.move_to {
            move_file(&self.path, dest)?;
        }
        Ok(())
    }
}

impl Drop for GsOutput {
    fn drop(&mut self) {
        if self.move_to.is_some() {
            let _ = fs::remove_file(&self.path);
        }
    }
}

pub fn input(path: &Path) -> io::Result<GsInput> {
    input_with(path, true)
}

fn input_with(path: &Path, allow_short: bool) -> io::Result<GsInput> {
    if let Some(p) = openable(path, allow_short) {
        return Ok(GsInput { path: p, stand_in: None });
    }
    let stand_in = work_dir()?.join(unique_name("in", "pdf"));
    if fs::hard_link(path, &stand_in).is_err() {
        fs::copy(path, &stand_in)?;
    }
    Ok(GsInput { path: stand_in.clone(), stand_in: Some(stand_in) })
}

/// `path` must have an ASCII file name (Squeeza's temp names do); only its folder may not.
pub fn output(path: &Path) -> io::Result<GsOutput> {
    output_with(path, true)
}

fn output_with(path: &Path, allow_short: bool) -> io::Result<GsOutput> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let name = path.file_name().unwrap_or_default();
    if let Some(dir) = openable(dir, allow_short) {
        return Ok(GsOutput { path: dir.join(name), move_to: None });
    }
    let stand_in = work_dir()?.join(unique_name("out", "pdf"));
    Ok(GsOutput { path: stand_in, move_to: Some(path.to_path_buf()) })
}

/// `-sOutputFile=` treats `%` as a page-number pattern; `%%` is a literal `%`.
pub fn escape_output(path: &Path) -> String {
    path.to_string_lossy().replace('%', "%%")
}

fn is_ascii(p: &Path) -> bool {
    p.to_str().is_some_and(|s| s.is_ascii())
}

/// The path itself, or an equivalent Ghostscript can open; `None` if there is none.
/// The path must exist.
fn openable(p: &Path, allow_short: bool) -> Option<PathBuf> {
    if cfg!(not(windows)) || is_ascii(p) {
        return Some(p.to_path_buf());
    }
    if !allow_short {
        return None;
    }
    short_path(p).filter(|s| is_ascii(s))
}

#[cfg(windows)]
fn short_path(p: &Path) -> Option<PathBuf> {
    use std::ffi::OsString;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetShortPathNameW(long: *const u16, short: *mut u16, len: u32) -> u32;
    }

    let wide: Vec<u16> = p.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut buf = vec![0u16; 1024];
    // SAFETY: `wide` is NUL-terminated and `buf` holds `buf.len()` u16s.
    let n = unsafe { GetShortPathNameW(wide.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if n == 0 || n >= buf.len() {
        return None;
    }
    Some(PathBuf::from(OsString::from_wide(&buf[..n])))
}

#[cfg(not(windows))]
fn short_path(_: &Path) -> Option<PathBuf> {
    None
}

/// An ASCII-named folder in the system temp folder for stand-in files.
pub fn work_dir() -> io::Result<PathBuf> {
    let base = std::env::temp_dir();
    let dir = base.join("squeeza");
    fs::create_dir_all(&dir)?;
    openable(&dir, true).ok_or_else(|| {
        io::Error::other(format!("no folder Ghostscript can write to (temp folder is {})", base.display()))
    })
}

pub fn unique_name(kind: &str, ext: &str) -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{kind}-{}-{n}.{ext}", std::process::id())
}

/// Rename, or copy and delete when the two paths are on different drives.
pub fn move_file(from: &Path, to: &Path) -> io::Result<()> {
    if fs::rename(from, to).is_ok() {
        return Ok(());
    }
    fs::copy(from, to)?;
    fs::remove_file(from)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("squeeza-paths-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn ascii_paths_are_used_as_they_are() {
        let d = tmp("ascii");
        let f = d.join("plain.pdf");
        fs::write(&f, b"x").unwrap();
        assert_eq!(input(&f).unwrap().path, f);
        assert_eq!(output(&d.join("out.tmp")).unwrap().path, d.join("out.tmp"));
    }

    /// What Ghostscript is given for a Thai path: on Windows something ASCII
    /// (an 8.3 name or a stand-in), elsewhere the UTF-8 path itself.
    fn openable_for_gs(given: &Path, original: &Path) -> bool {
        if cfg!(windows) { is_ascii(given) } else { given == original }
    }

    #[test]
    fn thai_paths_become_openable_and_stand_ins_are_cleaned_up() {
        let d = tmp("thai").join("โฟลเดอร์ ไทย");
        fs::create_dir_all(&d).unwrap();
        let f = d.join("รายงาน.pdf");
        fs::write(&f, b"%PDF-1.4").unwrap();

        let gs_in = input(&f).unwrap();
        assert!(openable_for_gs(&gs_in.path, &f), "{}", gs_in.path.display());
        assert_eq!(fs::read(&gs_in.path).unwrap(), b"%PDF-1.4");
        let stand_in = gs_in.stand_in.clone();
        drop(gs_in);
        if let Some(s) = stand_in {
            assert!(!s.exists());
        }
        assert!(f.exists(), "the original must never be touched");

        let dest = d.join("result.tmp");
        let gs_out = output(&dest).unwrap();
        assert!(openable_for_gs(&gs_out.path, &dest), "{}", gs_out.path.display());
        fs::write(&gs_out.path, b"out").unwrap();
        gs_out.finish().unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"out");
    }

    /// Drives without 8.3 names: the file goes through a stand-in in the work folder.
    #[test]
    #[cfg(windows)]
    fn without_short_names_stand_ins_are_used() {
        let d = tmp("nosfn").join("ไทย");
        fs::create_dir_all(&d).unwrap();
        let f = d.join("รายงาน.pdf");
        fs::write(&f, b"%PDF-1.4 data").unwrap();

        let gs_in = input_with(&f, false).unwrap();
        let stand_in = gs_in.stand_in.clone().expect("a stand-in is made");
        assert!(is_ascii(&gs_in.path) && gs_in.path != f);
        assert_eq!(fs::read(&gs_in.path).unwrap(), b"%PDF-1.4 data");
        drop(gs_in);
        assert!(!stand_in.exists());
        assert_eq!(fs::read(&f).unwrap(), b"%PDF-1.4 data", "the original must never be touched");

        let dest = d.join("result.tmp");
        let gs_out = output_with(&dest, false).unwrap();
        assert!(is_ascii(&gs_out.path) && gs_out.path != dest);
        fs::write(&gs_out.path, b"out").unwrap();
        let stand_in = gs_out.path.clone();
        gs_out.finish().unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"out");
        assert!(!stand_in.exists());

        // A run that fails before finish() must not leave the stand-in behind.
        let gs_out = output_with(&dest, false).unwrap();
        fs::write(&gs_out.path, b"partial").unwrap();
        let stand_in = gs_out.path.clone();
        drop(gs_out);
        assert!(!stand_in.exists());
    }

    #[test]
    fn percent_signs_are_escaped_for_output() {
        assert_eq!(escape_output(Path::new("C:/a%b/c.pdf")), "C:/a%%b/c.pdf");
    }
}
