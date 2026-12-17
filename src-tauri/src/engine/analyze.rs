//! A quick look inside a PDF without compressing it: how many pages, how many
//! bytes each page brings, which pages are scans, and whether any image is JBIG2.

use lopdf::{Dictionary, Document, Object, ObjectId};
use serde::Serialize;
use std::collections::HashSet;
use std::path::Path;

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Analysis {
    pub pages: u32,
    /// Bytes each page brings: its content streams plus images first used on it.
    #[serde(skip)]
    pub page_bytes: Vec<u64>,
    /// Pages that are essentially one big picture (a scanned sheet).
    #[serde(skip)]
    pub scanned: Vec<bool>,
    pub scanned_pages: u32,
    /// For scanned pages, the scan's resolution: its pixels spread over the page size.
    #[serde(skip)]
    pub scan_dpi: Vec<Option<f64>>,
    /// Some images use JBIG2, which Ghostscript cannot write: they are re-encoded
    /// to a bigger format, so these files often shrink little or not at all.
    pub jbig2: bool,
    /// Bytes of embedded font programs. Every part of a split file carries the
    /// fonts its pages use, so this is most of what a part costs besides pages.
    #[serde(skip)]
    pub font_bytes: u64,
}

/// What a PDF of a few pages and no fonts takes: header, catalog, page tree,
/// info, cross-reference table.
pub const BARE_PDF_BYTES: u64 = 2_000;

impl Analysis {
    /// File bytes not tied to any one page: fonts, shared images, structure.
    pub fn shared_bytes(&self, file_size: u64) -> u64 {
        file_size.saturating_sub(self.page_bytes.iter().sum())
    }

    /// What every part of a split file carries besides its pages, at most.
    pub fn part_overhead(&self) -> u64 {
        self.font_bytes + BARE_PDF_BYTES
    }

    /// The bytes of the biggest page.
    pub fn biggest_page(&self) -> u64 {
        self.page_bytes.iter().copied().max().unwrap_or(0)
    }
}

/// Sum of the embedded font programs, each counted once.
fn font_bytes(doc: &Document) -> u64 {
    let mut seen = HashSet::new();
    let mut total = 0;
    for object in doc.objects.values() {
        let Ok(dict) = object.as_dict() else { continue };
        if !dict.get(b"Type").and_then(Object::as_name).is_ok_and(|t| t == b"FontDescriptor") {
            continue;
        }
        for key in [&b"FontFile"[..], b"FontFile2", b"FontFile3"] {
            if let Ok(id) = dict.get(key).and_then(Object::as_reference)
                && seen.insert(id)
            {
                total += doc.get_object(id).and_then(Object::as_stream).map_or(0, |s| s.content.len() as u64);
            }
        }
    }
    total
}

/// A scanned page: one image holds at least this share of the page's bytes…
const SCAN_BYTE_SHARE: f64 = 0.7;
/// …and has at least this many pixels (about A4 at 100 dpi).
const SCAN_MIN_PIXELS: i64 = 800 * 1100;

/// `None` when the file cannot be read this way (broken, encrypted, unusual);
/// callers then estimate without the page breakdown.
pub fn analyze(path: &Path) -> Option<Analysis> {
    analyze_doc(&Document::load(path).ok()?)
}

/// Like `analyze`, for a document already loaded. `None` when it is encrypted.
pub fn analyze_doc(doc: &Document) -> Option<Analysis> {
    if doc.is_encrypted() {
        return None;
    }
    let pages = doc.get_pages();
    let mut seen_images: HashSet<ObjectId> = HashSet::new();
    let mut page_bytes = Vec::with_capacity(pages.len());
    let mut scanned = Vec::with_capacity(pages.len());
    let mut scan_dpi = Vec::with_capacity(pages.len());
    let mut jbig2 = false;

    for &page_id in pages.values() {
        let content: u64 = doc
            .get_page_contents(page_id)
            .into_iter()
            .filter_map(|id| doc.get_object(id).ok()?.as_stream().ok().map(|s| s.content.len() as u64))
            .sum();

        let mut images_bytes = 0u64;
        let mut biggest_image = (0u64, 0i64); // (bytes, pixels)
        for image in doc.get_page_images(page_id).unwrap_or_default() {
            let bytes = image.content.len() as u64;
            if image.filters.iter().flatten().any(|f| f == "JBIG2Decode") {
                jbig2 = true;
            }
            if seen_images.insert(image.id) {
                images_bytes += bytes;
            }
            if bytes > biggest_image.0 {
                biggest_image = (bytes, image.width * image.height);
            }
        }

        let total = content + images_bytes;
        let is_scan = total > 0
            && biggest_image.0 as f64 >= total as f64 * SCAN_BYTE_SHARE
            && biggest_image.1 >= SCAN_MIN_PIXELS;
        page_bytes.push(total);
        scanned.push(is_scan);
        scan_dpi.push(if is_scan { page_inches(doc, page_id).map(|(w, h)| (biggest_image.1 as f64 / (w * h)).sqrt()) } else { None });
    }

    Some(Analysis {
        pages: pages.len() as u32,
        scanned_pages: scanned.iter().filter(|s| **s).count() as u32,
        page_bytes,
        scanned,
        scan_dpi,
        jbig2,
        font_bytes: font_bytes(doc),
    })
}

/// The page's MediaBox in inches, looked up through the page tree if inherited.
fn page_inches(doc: &Document, page_id: ObjectId) -> Option<(f64, f64)> {
    let mut node: &Dictionary = doc.get_dictionary(page_id).ok()?;
    for _ in 0..32 {
        if let Ok(b) = node.get(b"MediaBox").and_then(|o| doc.dereference(o)).and_then(|(_, o)| o.as_array()) {
            let n: Vec<f64> = b.iter().filter_map(|v| v.as_float_f64().ok()).collect();
            if let [x0, y0, x1, y1] = n[..] {
                let (w, h) = ((x1 - x0).abs() / 72.0, (y1 - y0).abs() / 72.0);
                return (w > 0.0 && h > 0.0).then_some((w, h));
            }
            return None;
        }
        node = node.get(b"Parent").and_then(Object::as_reference).and_then(|id| doc.get_dictionary(id)).ok()?;
    }
    None
}

/// Up to `max` page numbers (1-based) spread evenly over `pages`, first and last included.
pub fn spread(pages: &[u32], max: usize) -> Vec<u32> {
    if pages.len() <= max {
        return pages.to_vec();
    }
    if max <= 1 {
        return pages.iter().take(max).copied().collect();
    }
    let mut picked: Vec<u32> = (0..max)
        .map(|i| pages[(i * (pages.len() - 1) + (max - 1) / 2) / (max - 1)])
        .collect();
    picked.dedup();
    picked
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::tests::{make_pdf, setup};

    /// Page 1 text, pages 2 and 3 big noisy images (different seeds, so not deduplicated).
    pub(crate) const SCAN_AND_TEXT_PS: &str = "%!PS
/Helvetica findfont 20 scalefont setfont 72 720 moveto (Digital page) show showpage
/scan { srand /w 1000 def /h 1300 def /row w 3 mul string def
  gsave 0 0 translate 612 792 scale
  w h 8 [w 0 0 h neg 0 h] { 0 1 w 3 mul 1 sub { row exch rand -16 bitshift 63 and 128 add put } for row }
  false 3 colorimage grestore showpage } def
1 scan 2 scan
";

    #[test]
    fn finds_pages_scans_and_bytes() {
        let Some((gs, d)) = setup("analyze") else { return };
        let input = make_pdf(&gs, &d, "mixed.pdf", SCAN_AND_TEXT_PS, &[]);
        let a = analyze(&input).expect("readable");
        assert_eq!(a.pages, 3);
        assert_eq!(a.scanned, vec![false, true, true]);
        assert_eq!(a.scanned_pages, 2);
        // 1000 px across 8.5 in, 1300 px down 11 in: about 118 dpi.
        let dpi = a.scan_dpi[1].expect("scan has a resolution");
        assert!((dpi - 118.0).abs() < 3.0, "{dpi}");
        assert_eq!(a.scan_dpi[0], None);
        assert!(!a.jbig2);
        assert!(a.page_bytes[1] > 100 * a.page_bytes[0], "{:?}", a.page_bytes);
        let size = std::fs::metadata(&input).unwrap().len();
        assert!(a.shared_bytes(size) < size / 10);
    }

    #[test]
    fn unreadable_files_give_none() {
        let d = std::env::temp_dir().join(format!("squeeza-analyze-bad-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("bad.pdf");
        std::fs::write(&f, b"%PDF-1.4 nothing here").unwrap();
        assert_eq!(analyze(&f), None);
    }

    #[test]
    fn spread_picks_even_pages() {
        assert_eq!(spread(&[1, 2, 3], 5), vec![1, 2, 3]);
        let pages: Vec<u32> = (1..=100).collect();
        let s = spread(&pages, 4);
        assert_eq!(s.len(), 4);
        assert_eq!((s[0], s[3]), (1, 100));
        assert!(s.windows(2).all(|w| w[0] < w[1]));
    }
}
