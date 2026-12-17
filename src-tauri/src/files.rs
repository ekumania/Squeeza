//! Turning dropped or picked paths into a list of files for the queue.

use serde::Serialize;
use std::collections::HashSet;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Debug, Serialize, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FileEntry {
    pub path: String,
    pub name: String,
    pub size: u64,
    /// "pdf" when the file starts with a PDF header; otherwise why it was rejected.
    pub kind: FileKind,
}

#[derive(Debug, Serialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum FileKind {
    Pdf,
    NotPdf,
    Unreadable,
}

/// Expands folders (one level, or all levels when `recursive`), keeps every
/// plain file, drops duplicates, and tags each file as PDF or not.
/// Files inside folders are only kept when they have a `.pdf` extension, so a
/// folder full of photos does not flood the list with "not a PDF" rows.
pub fn collect(paths: &[String], recursive: bool) -> Vec<FileEntry> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for p in paths {
        let path = PathBuf::from(p);
        if path.is_dir() {
            let mut found = Vec::new();
            walk_dir(&path, recursive, &mut found);
            found.sort();
            for f in found {
                push(&f, &mut seen, &mut out);
            }
        } else {
            push(&path, &mut seen, &mut out);
        }
    }
    out
}

fn walk_dir(dir: &Path, recursive: bool, found: &mut Vec<PathBuf>) {
    let Ok(read) = std::fs::read_dir(dir) else { return };
    for entry in read.flatten() {
        let p = entry.path();
        if p.is_dir() {
            if recursive {
                walk_dir(&p, recursive, found);
            }
        } else if has_pdf_extension(&p) {
            found.push(p);
        }
    }
}

fn has_pdf_extension(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
}

fn push(path: &Path, seen: &mut HashSet<PathBuf>, out: &mut Vec<FileEntry>) {
    let key = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if !seen.insert(key) {
        return;
    }
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    out.push(FileEntry {
        path: path.to_string_lossy().into_owned(),
        name: path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        size,
        kind: sniff(path),
    });
}

/// A PDF may have a few junk bytes before `%PDF-`; readers accept it within the first 1 KiB.
fn sniff(path: &Path) -> FileKind {
    let Ok(mut f) = File::open(path) else { return FileKind::Unreadable };
    let mut buf = [0u8; 1024];
    let Ok(n) = f.read(&mut buf) else { return FileKind::Unreadable };
    if buf[..n].windows(5).any(|w| w == b"%PDF-") {
        FileKind::Pdf
    } else {
        FileKind::NotPdf
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("squeeza-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn tags_pdf_and_non_pdf_and_dedupes() {
        let d = tmp("tags");
        fs::write(d.join("a.pdf"), b"%PDF-1.7\n...").unwrap();
        fs::write(d.join("fake.pdf"), b"hello").unwrap();
        fs::write(d.join("note.txt"), b"hello").unwrap();
        let a = d.join("a.pdf").to_string_lossy().into_owned();
        let list = collect(
            &[a.clone(), a, d.join("fake.pdf").to_string_lossy().into_owned(),
              d.join("note.txt").to_string_lossy().into_owned()],
            false,
        );
        let kinds: Vec<_> = list.iter().map(|e| (e.name.as_str(), e.kind)).collect();
        assert_eq!(kinds, vec![("a.pdf", FileKind::Pdf), ("fake.pdf", FileKind::NotPdf), ("note.txt", FileKind::NotPdf)]);
    }

    #[test]
    fn folders_keep_only_pdf_files_and_recurse_on_request() {
        let d = tmp("dirs");
        fs::create_dir_all(d.join("sub")).unwrap();
        fs::write(d.join("top.PDF"), b"%PDF-1.4").unwrap();
        fs::write(d.join("photo.jpg"), b"x").unwrap();
        fs::write(d.join("sub").join("deep.pdf"), b"%PDF-1.4").unwrap();
        let dir = d.to_string_lossy().into_owned();
        let names = |r| collect(std::slice::from_ref(&dir), r).into_iter().map(|e| e.name).collect::<Vec<_>>();
        assert_eq!(names(false), vec!["top.PDF"]);
        let mut deep = names(true);
        deep.sort();
        assert_eq!(deep, vec!["deep.pdf", "top.PDF"]);
    }
}
