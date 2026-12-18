//! Splitting an already compressed PDF into several files, each at most a given size.
//!
//! Pages are cut apart with lopdf; images are not touched again, so splitting
//! costs no quality and takes about as long as writing the files.
//!
//! Each part is guessed from the per-page byte counts of `analyze`, then built
//! and measured. Parts that come out too big lose pages; parts that come out
//! well under the limit gain pages, a couple of times at most. A part of one
//! page that is still too big is kept and flagged `over`.

use super::analyze::{analyze_doc, Analysis};
use super::target::{settings_for, MIN_DPI};
use super::{run, Error, Level, Outcome, Progress, Settings, TempFile};
use lopdf::{Dictionary, Document, Object, ObjectId};
use serde::Serialize;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Part {
    pub output: String,
    pub size: u64,
    /// First and last page of the original file in this part, from 1.
    pub pages: (u32, u32),
    /// A single page bigger than the limit on its own.
    pub over: bool,
}

/// Where each guess aims, as a share of the limit.
const AIM: f64 = 0.97;
/// A part under this share of the limit tries to take more pages.
const GROW_BELOW: f64 = 0.9;
/// How many times one part may grow after its first build.
const MAX_GROWS: u32 = 2;

/// Catalog entries that point at pages or carry page numbers; after a split
/// they would point at pages that are gone or count from the wrong page.
const CATALOG_DROPS: [&[u8]; 6] = [b"Outlines", b"PageLabels", b"OpenAction", b"StructTreeRoot", b"MarkInfo", b"PageMode"];
/// Page attributes a page may inherit from the nodes above it in the page tree.
const INHERITED: [&[u8]; 4] = [b"Resources", b"MediaBox", b"CropBox", b"Rotate"];

/// How many runs a file that gets split takes: the compression at `SPLIT_LEVEL`
/// and the split itself. One more, at the strongest settings, when some page
/// is too big for a part even at `SPLIT_LEVEL` (see `compress_to_target_or_split`).
const SPLIT_PASSES: u32 = 2;
/// Splitting gets the file under the target without squeezing every image to
/// 36 dpi, which is barely readable.
pub const SPLIT_LEVEL: Level = Level::Medium;

/// Target-size mode with splitting: compresses once at `split_settings` and, if
/// the result is still above `target`, splits it into parts of at most
/// `target` bytes, named after `output` (see `split`). Unlike
/// `target::compress_to_target` it never searches for the strongest settings
/// that fit: a file is either compressed at `SPLIT_LEVEL` or split.
///
/// The one exception is a page too big for a part even at `SPLIT_LEVEL` (sharp
/// scans): then the file is also compressed at the strongest settings, and that
/// version is used instead, whole if it fits the target, otherwise split.
#[allow(clippy::too_many_arguments)]
pub fn compress_to_target_or_split(
    gs: &Path,
    input: &Path,
    output: &Path,
    target: u64,
    split_settings: &Settings,
    max_pages: Option<u32>,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(Progress),
) -> Result<Outcome, Error> {
    let original = fs::metadata(input)?.len();
    if original <= target {
        return Ok(Outcome::AlreadySmall { original, target });
    }
    let mut passes = SPLIT_PASSES;

    // Pass 1: compress once at the split level.
    let medium = TempFile::next_to(output);
    let first = run(gs, input, &medium.0, split_settings, None, cancel, |page, total| {
        on_progress(Progress::run(page, total, 1, passes))
    })?;
    let mut repaired = first.repaired;
    if first.size <= target {
        return keep_whole(medium, output, original, first.size, repaired);
    }
    // Ghostscript can make some files bigger: never split those.
    let medium = (first.size < original).then(|| Loaded::open(&medium.0)).transpose()?;

    let source = match medium {
        Some(m) if fits(&m.analysis, target) => m,
        medium => {
            // Some page would not fit in a part: try the strongest settings,
            // which come closest.
            passes += 1;
            let strongest = TempFile::next_to(output);
            let second = run(gs, input, &strongest.0, &settings_for(MIN_DPI), None, cancel, |page, total| {
                on_progress(Progress::run(page, total, 2, passes))
            })?;
            repaired |= second.repaired;
            if second.size <= target {
                return keep_whole(strongest, output, original, second.size, repaired);
            }
            match medium {
                _ if second.size < original => Loaded::open(&strongest.0)?,
                Some(m) => m,
                None => Loaded::open(input)?,
            }
        }
    };

    // Last pass: split.
    let parts = split_loaded(source, output, target, max_pages, cancel, |page, total| {
        on_progress(Progress { page, total: Some(total), pass: passes, passes, splitting: true })
    })?;
    Ok(Outcome::Split { parts, original, target: Some(target), pages_per_part: max_pages, repaired })
}

fn keep_whole(file: TempFile, output: &Path, original: u64, compressed: u64, repaired: bool) -> Result<Outcome, Error> {
    file.persist(output)?;
    Ok(Outcome::Compressed { output: output.to_string_lossy().into_owned(), original, compressed, repaired })
}

/// Cuts what `outcome` left into parts of at most `max_pages` pages, when it
/// has more: the compressed file (which is then removed), or, when the
/// original was kept (not smaller, already small enough), the original itself,
/// which stays. Parts are named after `output`. A split result is returned as it is.
pub fn limit_pages(
    outcome: Outcome,
    input: &Path,
    output: &Path,
    max_pages: u32,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(Progress),
) -> Result<Outcome, Error> {
    let max_pages = max_pages.max(1);
    let (source, original, target, repaired, remove) = match &outcome {
        Outcome::Compressed { output, original, repaired, .. } => (PathBuf::from(output), *original, None, *repaired, true),
        Outcome::TargetMissed { output, original, target, repaired, .. } => {
            (PathBuf::from(output), *original, Some(*target), *repaired, true)
        }
        Outcome::KeptOriginal { original, .. } => (input.to_path_buf(), *original, None, false, false),
        Outcome::AlreadySmall { original, target } => (input.to_path_buf(), *original, Some(*target), false, false),
        Outcome::Split { .. } => return Ok(outcome),
    };
    let loaded = Loaded::open(&source)?;
    if loaded.analysis.pages <= max_pages {
        return Ok(outcome);
    }
    let parts = split_loaded(loaded, output, u64::MAX, Some(max_pages), cancel, |page, total| {
        on_progress(Progress { page, total: Some(total), pass: 1, passes: 1, splitting: true })
    })?;
    if remove {
        let _ = fs::remove_file(&source);
    }
    Ok(Outcome::Split { parts, original, target, pages_per_part: Some(max_pages), repaired })
}
/// Splits `source` into parts of at most `limit` bytes, named after `base`:
/// `report_compressed.pdf` gives `report_compressed_part1.pdf`, `_part2`, …
/// (or `_part1 (2).pdf`, … when any of those names is taken).
///
/// Nothing is written next to `base` until every part is done, so a cancel or
/// an error leaves no partial set behind. `on_part(last_page, pages)` is
/// called after each part.
#[cfg(test)]
pub fn split(
    source: &Path,
    base: &Path,
    limit: u64,
    cancel: &AtomicBool,
    on_part: impl FnMut(u32, u32),
) -> Result<Vec<Part>, Error> {
    split_loaded(Loaded::open(source)?, base, limit, None, cancel, on_part)
}

/// Whether every page of the file fits in a part of `limit` bytes, with what each part carries besides.
pub fn fits(analysis: &Analysis, limit: u64) -> bool {
    analysis.biggest_page() + analysis.part_overhead() <= (limit as f64 * AIM) as u64
}

/// A PDF read for splitting.
struct Loaded {
    doc: Document,
    analysis: Analysis,
}

impl Loaded {
    fn open(path: &Path) -> Result<Self, Error> {
        let mut doc = Document::load(path).map_err(|e| Error::Io(format!("cannot read the compressed PDF: {e}")))?;
        // Files locked only against changes open with an empty password.
        if doc.is_encrypted() {
            let _ = doc.decrypt("");
        }
        let analysis = analyze_doc(&doc).ok_or_else(|| Error::Io("the compressed PDF is encrypted".into()))?;
        Ok(Loaded { doc, analysis })
    }
}

/// Splits `source` into parts of at most `limit` bytes (`u64::MAX` for no
/// limit) and, with `max_pages`, at most that many pages.
fn split_loaded(
    source: Loaded,
    base: &Path,
    limit: u64,
    max_pages: Option<u32>,
    cancel: &AtomicBool,
    mut on_part: impl FnMut(u32, u32),
) -> Result<Vec<Part>, Error> {
    let Loaded { mut doc, analysis } = source;
    if let Ok(catalog) = doc.catalog_mut() {
        for key in CATALOG_DROPS {
            catalog.remove(key);
        }
    }
    let page_ids: Vec<ObjectId> = doc.get_pages().into_values().collect();
    let total = page_ids.len() as u32;
    let page_bytes = &analysis.page_bytes;
    // What each part carries besides its pages. Starts from the fonts, then
    // follows what the parts actually measure.
    let mut overhead = analysis.part_overhead();
    let sum = |first: u32, last: u32| -> u64 { page_bytes[first as usize - 1..last as usize].iter().sum() };
    // The last page of a part from `first` whose guessed size stays within the aim.
    let guess = |first: u32, overhead: u64| -> u32 {
        let budget = (limit as f64 * AIM) as u64;
        let page_cap = max_pages.map_or(total, |m| (first + m.max(1) - 1).min(total));
        let mut size = overhead + page_bytes[first as usize - 1];
        let mut last = first;
        while last < page_cap && size.saturating_add(page_bytes[last as usize]) <= budget {
            size += page_bytes[last as usize];
            last += 1;
        }
        last
    };

    let mut parts: Vec<(TempFile, Part)> = Vec::new();
    let mut first = 1;
    while first <= total {
        let mut last = guess(first, overhead);
        // The longest run of pages known to fit, and the shortest known not to.
        let mut fits: Option<(u32, Vec<u8>)> = None;
        let mut too_big: Option<u32> = None;
        let mut grows = 0;
        let (last, bytes) = loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(Error::Cancelled);
            }
            let bytes = build(&doc, &page_ids, first, last)?;
            let size = bytes.len() as u64;
            overhead = size.saturating_sub(sum(first, last));
            #[cfg(test)]
            eprintln!("  pages {first}-{last}: {size} bytes");

            let next = if size <= limit {
                let small = (size as f64) < limit as f64 * GROW_BELOW;
                fits = Some((last, bytes));
                let ceiling = too_big.map_or(total, |t| t - 1);
                let more = guess(first, overhead).min(ceiling);
                if small && grows < MAX_GROWS && more > last {
                    grows += 1;
                    more
                } else {
                    break fits.take().expect("just set");
                }
            } else if last == first {
                break (last, bytes);
            } else {
                too_big = Some(last);
                let count = last - first + 1;
                let scaled = (count as f64 * limit as f64 / size as f64 * 0.98) as u32;
                let floor = fits.as_ref().map_or(first, |(l, _)| *l + 1);
                let shorter = first + scaled.clamp(1, count - 1) - 1;
                if shorter < floor {
                    // Already measured: the run that fits is the best there is.
                    break fits.take().expect("a run under `floor` fits");
                }
                shorter
            };
            last = next;
        };

        let tmp = TempFile::next_to(base);
        fs::write(&tmp.0, &bytes)?;
        let size = bytes.len() as u64;
        parts.push((tmp, Part { output: String::new(), size, pages: (first, last), over: size > limit }));
        on_part(last, total);
        first = last + 1;
    }

    let names = part_paths(base, parts.len());
    let mut done: Vec<Part> = Vec::with_capacity(parts.len());
    for ((tmp, mut part), name) in parts.into_iter().zip(names) {
        if let Err(e) = tmp.persist(&name) {
            // Take back the parts already moved into place: half a set is no use.
            for p in &done {
                let _ = fs::remove_file(&p.output);
            }
            return Err(e.into());
        }
        part.output = name.to_string_lossy().into_owned();
        done.push(part);
    }
    Ok(done)
}

/// The pages `first..=last` of `doc` as a PDF of their own, with everything
/// only the other pages used left out.
fn build(doc: &Document, page_ids: &[ObjectId], first: u32, last: u32) -> Result<Vec<u8>, Error> {
    let keep = &page_ids[first as usize - 1..last as usize];
    let gone: HashSet<ObjectId> =
        page_ids.iter().enumerate().filter(|(i, _)| *i + 1 < first as usize || *i + 1 > last as usize).map(|(_, id)| *id).collect();

    let mut part = doc.clone();
    let root_pages = part
        .catalog()
        .and_then(|c| c.get(b"Pages"))
        .and_then(Object::as_reference)
        .map_err(|e| Error::Io(format!("the compressed PDF has no page tree: {e}")))?;

    // A flat page tree: every kept page hangs straight off the root, carrying
    // what it used to inherit from the nodes in between.
    for &id in keep {
        let inherited = inherited_attributes(&part, id);
        if let Ok(page) = part.get_dictionary_mut(id) {
            for (key, value) in inherited {
                page.set(key, value);
            }
            page.set("Parent", Object::Reference(root_pages));
        }
    }
    let pages = part.get_dictionary_mut(root_pages).map_err(|e| Error::Io(e.to_string()))?;
    pages.set("Kids", keep.iter().map(|id| Object::Reference(*id)).collect::<Vec<_>>());
    pages.set("Count", keep.len() as i64);

    // Links, form fields and the like that point at pages now gone would keep
    // those pages, and everything on them, in the file.
    part.traverse_objects(|o| {
        if matches!(o, Object::Reference(id) if gone.contains(id)) {
            *o = Object::Null;
        }
    });
    for &id in keep {
        drop_dead_links(&mut part, id);
    }
    prune_form_fields(&mut part, keep);
    part.prune_objects();

    let mut bytes = Vec::new();
    part.save_modern(&mut bytes).map_err(|e| Error::Io(format!("cannot write a part: {e}")))?;
    Ok(bytes)
}

/// Keeps in the document's form (AcroForm) only the fields with a widget on
/// one of `keep`, and drops the form when none is left. Otherwise the fields
/// of pages cut off, with their appearances, would stay in every part.
fn prune_form_fields(doc: &mut Document, keep: &[ObjectId]) {
    let mut on_pages: HashSet<ObjectId> = HashSet::new();
    for &page in keep {
        let annots = match doc.get_dictionary(page).and_then(|p| p.get(b"Annots")) {
            Ok(Object::Array(a)) => a.clone(),
            Ok(Object::Reference(id)) => doc.get_object(*id).and_then(Object::as_array).cloned().unwrap_or_default(),
            _ => Vec::new(),
        };
        on_pages.extend(annots.iter().filter_map(|a| a.as_reference().ok()));
    }

    let Ok(form_ref) = doc.catalog().and_then(|c| c.get(b"AcroForm")).cloned() else { return };
    let form = match &form_ref {
        Object::Reference(id) => doc.get_dictionary(*id).ok().cloned(),
        Object::Dictionary(d) => Some(d.clone()),
        _ => None,
    };
    let Some(mut form) = form else { return };
    let fields = match form.get(b"Fields") {
        Ok(Object::Array(a)) => a.clone(),
        Ok(Object::Reference(id)) => doc.get_object(*id).and_then(Object::as_array).cloned().unwrap_or_default(),
        _ => Vec::new(),
    };
    let kept: Vec<Object> = fields.into_iter().filter(|f| keep_field(doc, f, &on_pages, 0)).collect();

    if kept.is_empty() {
        if let Ok(catalog) = doc.catalog_mut() {
            catalog.remove(b"AcroForm");
        }
        return;
    }
    form.set("Fields", kept);
    match form_ref {
        Object::Reference(id) => {
            doc.objects.insert(id, Object::Dictionary(form));
        }
        _ => {
            if let Ok(catalog) = doc.catalog_mut() {
                catalog.set("AcroForm", form);
            }
        }
    }
}

/// Whether a field stays: it is a widget on a kept page itself, or some of
/// its kids are (and then only those kids stay).
fn keep_field(doc: &mut Document, field: &Object, on_pages: &HashSet<ObjectId>, depth: u32) -> bool {
    let Ok(id) = field.as_reference() else { return false };
    if on_pages.contains(&id) {
        return true;
    }
    if depth > 32 {
        return false;
    }
    let kids = match doc.get_dictionary(id).and_then(|d| d.get(b"Kids")) {
        Ok(Object::Array(a)) => a.clone(),
        _ => return false,
    };
    let kept: Vec<Object> = kids.into_iter().filter(|k| keep_field(doc, k, on_pages, depth + 1)).collect();
    if kept.is_empty() {
        return false;
    }
    if let Ok(d) = doc.get_dictionary_mut(id) {
        d.set("Kids", kept);
    }
    true
}

/// Inheritable attributes the page lacks itself but gets from a node above it.
fn inherited_attributes(doc: &Document, page: ObjectId) -> Vec<(Vec<u8>, Object)> {
    let Ok(dict) = doc.get_dictionary(page) else { return Vec::new() };
    let mut missing: Vec<&[u8]> = INHERITED.iter().copied().filter(|k| !dict.has(k)).collect();
    let mut found = Vec::new();
    let mut node: &Dictionary = dict;
    for _ in 0..32 {
        let Ok(parent) = node.get(b"Parent").and_then(Object::as_reference).and_then(|id| doc.get_dictionary(id)) else {
            break;
        };
        missing.retain(|k| match parent.get(k) {
            Ok(v) => {
                found.push((k.to_vec(), v.clone()));
                false
            }
            Err(_) => true,
        });
        if missing.is_empty() {
            break;
        }
        node = parent;
    }
    found
}

/// Removes link annotations from `page` whose destination page was cut off.
fn drop_dead_links(doc: &mut Document, page: ObjectId) {
    let annots = match doc.get_dictionary(page).and_then(|p| p.get(b"Annots")) {
        Ok(Object::Array(a)) => a.clone(),
        Ok(Object::Reference(id)) => match doc.get_object(*id).and_then(Object::as_array) {
            Ok(a) => a.clone(),
            Err(_) => return,
        },
        _ => return,
    };
    let kept: Vec<Object> = annots.into_iter().filter(|a| !is_dead_link(doc, a)).collect();
    if let Ok(p) = doc.get_dictionary_mut(page) {
        if kept.is_empty() {
            p.remove(b"Annots");
        } else {
            p.set("Annots", kept);
        }
    }
}

fn is_dead_link(doc: &Document, annot: &Object) -> bool {
    let dict = match annot {
        Object::Reference(id) => doc.get_dictionary(*id),
        other => other.as_dict(),
    };
    let Ok(dict) = dict else { return annot == &Object::Null };
    if !dict.get(b"Subtype").and_then(Object::as_name).is_ok_and(|n| n == b"Link") {
        return false;
    }
    let dest = dict.get(b"Dest").ok().or_else(|| {
        let action = dict.get(b"A").ok().and_then(|a| doc.dereference(a).ok()).and_then(|(_, a)| a.as_dict().ok())?;
        action.get(b"S").and_then(Object::as_name).is_ok_and(|s| s == b"GoTo").then(|| action.get(b"D").ok())?
    });
    matches!(dest, Some(Object::Array(d)) if d.first().is_none_or(|p| p == &Object::Null))
}

/// `count` free names for the parts, all with the same `(n)` mark if one is needed.
fn part_paths(base: &Path, count: usize) -> Vec<PathBuf> {
    let dir = base.parent().unwrap_or(Path::new("."));
    let stem = base.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let names = |mark: String| -> Vec<PathBuf> {
        (1..=count).map(|k| dir.join(format!("{stem}_part{k}{mark}.pdf"))).collect()
    };
    let mut candidate = names(String::new());
    let mut n = 2;
    while candidate.iter().any(|p| p.exists()) {
        candidate = names(format!(" ({n})"));
        n += 1;
    }
    candidate
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::engine::run_once;
    use crate::engine::tests::{make_pdf, no_temp_files_left, setup, MIXED_PS};
    use std::process::Command;

    /// 30 pages: every fifth is text, the rest noisy images (each its own seed, so
    /// Ghostscript cannot share them). Two bookmarks, and a link on page 1 to page 30.
    pub(crate) const BOOK_PS: &str = "%!PS
/scan { srand /w 200 def /h 260 def /row w 3 mul string def
  gsave 612 792 scale
  w h 8 [w 0 0 h neg 0 h] { 0 1 w 3 mul 1 sub { row exch rand -16 bitshift 63 and 128 add put } for row }
  false 3 colorimage grestore } def
[/Title (Start) /Page 1 /OUT pdfmark
[/Title (Middle) /Page 15 /OUT pdfmark
1 1 30 { /p exch def
  p 1 eq { [/Rect [72 72 300 100] /Page 30 /View [/XYZ null null null] /Subtype /Link /ANN pdfmark } if
  p 5 mod 0 eq { /Helvetica findfont 20 scalefont setfont 72 720 moveto (Text page) show } { p scan } ifelse
  showpage } for
";

    fn book(name: &str) -> Option<(PathBuf, PathBuf, PathBuf)> {
        let (gs, d) = setup(name)?;
        let input = make_pdf(&gs, &d, "book.pdf", BOOK_PS, &[]);
        Some((gs, d, input))
    }

    /// Ghostscript reads the file through without complaint.
    fn opens_cleanly(gs: &Path, file: &Path) -> bool {
        // Through `paths::input`, as the engine does: on Windows Ghostscript
        // cannot open names outside the ANSI code page, such as Thai ones.
        let openable = crate::engine::paths::input(file).unwrap();
        let out =
            Command::new(gs).args(["-q", "-dBATCH", "-dNOPAUSE", "-sDEVICE=nullpage"]).arg(&openable.path).output().unwrap();
        let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        out.status.success() && !text.contains("rror")
    }

    /// Parts cover every page once, in order.
    fn covers_all_pages(parts: &[Part], total: u32) -> bool {
        let mut next = 1;
        for p in parts {
            if p.pages.0 != next || p.pages.1 < p.pages.0 {
                return false;
            }
            next = p.pages.1 + 1;
        }
        next == total + 1
    }

    #[test]
    fn every_part_fits_and_all_pages_are_kept() {
        let Some((gs, d, input)) = book("split") else { return };
        let original = fs::metadata(&input).unwrap().len();
        let limit = 600_000;
        let base = d.join("หนังสือ เล่มหนึ่ง_compressed.pdf");
        let mut reported = Vec::new();
        let parts = split(&input, &base, limit, &AtomicBool::new(false), |page, total| reported.push((page, total))).unwrap();

        assert!(parts.len() >= 2, "{parts:?}");
        assert!(covers_all_pages(&parts, 30), "{parts:?}");
        // Little is wasted: no more parts than the bytes need, plus one.
        assert!(parts.len() as u64 <= original.div_ceil(limit * 85 / 100) + 1, "{original} bytes -> {parts:?}");
        assert_eq!(reported.last(), Some(&(30, 30)));
        for (k, part) in parts.iter().enumerate() {
            let path = Path::new(&part.output);
            assert!(path.ends_with(format!("หนังสือ เล่มหนึ่ง_compressed_part{}.pdf", k + 1)), "{}", part.output);
            assert_eq!(fs::metadata(path).unwrap().len(), part.size);
            assert!(part.size <= limit && !part.over, "{part:?}");
            let doc = Document::load(path).unwrap();
            assert_eq!(doc.get_pages().len() as u32, part.pages.1 - part.pages.0 + 1, "{part:?}");
            assert!(!doc.catalog().unwrap().has(b"Outlines"));
            if k == 0 {
                // The link to page 30 goes, or it would pull page 30 into this part.
                let first = *doc.get_pages().get(&1).unwrap();
                assert!(!doc.get_dictionary(first).unwrap().has(b"Annots"));
            }
            assert!(opens_cleanly(&gs, path), "{}", part.output);
        }
        assert!(no_temp_files_left(&d));
    }

    #[test]
    fn a_page_bigger_than_the_limit_gets_a_part_of_its_own() {
        let Some((gs, d, input)) = book("split-over") else { return };
        // Every image page is bigger than this; the text pages are far smaller.
        let limit = 60_000;
        let base = d.join("book_compressed.pdf");
        let parts = split(&input, &base, limit, &AtomicBool::new(false), |_, _| {}).unwrap();
        assert!(covers_all_pages(&parts, 30), "{parts:?}");
        assert!(parts.iter().any(|p| p.over), "{parts:?}");
        for part in &parts {
            if part.over {
                assert_eq!(part.pages.0, part.pages.1, "{part:?}");
                assert!(part.size > limit);
            } else {
                assert!(part.size <= limit, "{part:?}");
            }
            assert!(opens_cleanly(&gs, Path::new(&part.output)), "{}", part.output);
        }
    }

    #[test]
    fn taken_names_move_the_whole_set_aside() {
        let Some((_, d, input)) = book("split-names") else { return };
        let base = d.join("book_compressed.pdf");
        fs::write(d.join("book_compressed_part2.pdf"), b"someone else's").unwrap();
        let parts = split(&input, &base, 1_500_000, &AtomicBool::new(false), |_, _| {}).unwrap();
        assert!(parts.len() >= 2);
        for (k, part) in parts.iter().enumerate() {
            assert!(part.output.ends_with(&format!("book_compressed_part{} (2).pdf", k + 1)), "{}", part.output);
        }
        assert_eq!(fs::read(d.join("book_compressed_part2.pdf")).unwrap(), b"someone else's");
    }

    /// The size the strongest settings give: targets below it cannot be reached.
    fn size_at(gs: &Path, d: &Path, input: &Path, settings: &super::super::Settings) -> u64 {
        let tmp = TempFile::next_to(&d.join("x.pdf"));
        run_once(gs, input, &tmp.0, settings, None, &AtomicBool::new(false), |_, _| {}).unwrap()
    }

    /// Runs `compress_to_target_or_split`, noting each (pass, passes) reported.
    fn run_or_split(gs: &Path, input: &Path, output: &Path, target: u64) -> (Outcome, Vec<(u32, u32)>) {
        let mut passes = Vec::new();
        let outcome = compress_to_target_or_split(gs, input, output, target, &SPLIT_LEVEL.settings(), None, &AtomicBool::new(false), |p| {
            if passes.last() != Some(&(p.pass, p.passes)) {
                passes.push((p.pass, p.passes));
            }
        })
        .unwrap();
        (outcome, passes)
    }

    #[test]
    fn unreachable_target_compresses_once_then_splits() {
        let Some((gs, d, input)) = book("or-split") else { return };
        let target = size_at(&gs, &d, &input, &SPLIT_LEVEL.settings()) / 3;
        let output = crate::engine::output_path(&input, "_compressed");
        let (outcome, passes) = run_or_split(&gs, &input, &output, target);
        let Outcome::Split { parts, original, target: t, pages_per_part, .. } = outcome else { panic!("{outcome:?}") };
        assert_eq!((original, t, pages_per_part), (fs::metadata(&input).unwrap().len(), Some(target), None));
        assert_eq!(passes, vec![(1, 2), (2, 2)], "one compression, then the split");
        assert!(parts.len() >= 3, "{parts:?}");
        assert!(covers_all_pages(&parts, 30), "{parts:?}");
        for (k, part) in parts.iter().enumerate() {
            assert!(part.size <= target && !part.over, "{part:?}");
            assert!(part.output.ends_with(&format!("book_compressed_part{}.pdf", k + 1)), "{}", part.output);
            assert!(opens_cleanly(&gs, Path::new(&part.output)));
        }
        assert!(!output.exists(), "no unsplit file is written");
        assert!(no_temp_files_left(&d));
    }

    #[test]
    fn a_file_that_fits_at_the_split_level_is_compressed_once() {
        let Some((gs, d)) = setup("or-split-reach") else { return };
        let input = make_pdf(&gs, &d, "mixed.pdf", MIXED_PS, &[]);
        let medium = size_at(&gs, &d, &input, &SPLIT_LEVEL.settings());
        let target = medium + medium / 10;
        assert!(target < fs::metadata(&input).unwrap().len());
        let output = crate::engine::output_path(&input, "_compressed");
        let (outcome, passes) = run_or_split(&gs, &input, &output, target);
        let Outcome::Compressed { compressed, .. } = outcome else { panic!("{outcome:?}") };
        assert_eq!(compressed, medium, "kept at the split level, not squeezed further");
        assert_eq!(passes, vec![(1, 2)]);
        assert!(output.is_file());
        assert!(no_temp_files_left(&d));
    }

    #[test]
    fn a_page_too_big_at_the_split_level_falls_back_to_the_strongest_settings() {
        let Some((gs, d)) = setup("or-split-fallback") else { return };
        let input = make_pdf(&gs, &d, "mixed.pdf", MIXED_PS, &[]);
        let strongest = size_at(&gs, &d, &input, &settings_for(MIN_DPI));
        let target = strongest + strongest / 5;
        let medium = Loaded::open(&{
            let tmp = TempFile::next_to(&d.join("m.pdf"));
            run_once(&gs, &input, &tmp.0, &SPLIT_LEVEL.settings(), None, &AtomicBool::new(false), |_, _| {}).unwrap();
            let kept = d.join("medium.pdf");
            fs::copy(&tmp.0, &kept).unwrap();
            kept
        })
        .unwrap();
        assert!(!fits(&medium.analysis, target), "the image page must not fit at the split level");
        fs::remove_file(d.join("medium.pdf")).unwrap();

        let output = crate::engine::output_path(&input, "_compressed");
        let (outcome, passes) = run_or_split(&gs, &input, &output, target);
        let Outcome::Compressed { compressed, .. } = outcome else { panic!("{outcome:?}") };
        // Two runs of the same file can differ by a byte or so.
        assert!(compressed.abs_diff(strongest) < 64, "{compressed} vs {strongest}");
        // The extra run is only known to be needed once pass 1 is done.
        assert_eq!(passes, vec![(1, 2), (2, 3)]);
        assert!(no_temp_files_left(&d));
    }

    #[test]
    fn small_files_are_left_alone() {
        let Some((gs, d, input)) = book("or-split-small") else { return };
        let output = crate::engine::output_path(&input, "_compressed");
        let outcome = compress_to_target_or_split(&gs, &input, &output, 50_000_000, &SPLIT_LEVEL.settings(), None, &AtomicBool::new(false), |_| {});
        assert!(matches!(outcome, Ok(Outcome::AlreadySmall { .. })), "{outcome:?}");
        assert!(no_temp_files_left(&d));
    }

    #[test]
    fn cancelling_compress_or_split_leaves_nothing_behind() {
        let Some((gs, d, input)) = book("or-split-cancel") else { return };
        let output = crate::engine::output_path(&input, "_compressed");
        let outcome = compress_to_target_or_split(&gs, &input, &output, 10_000, &SPLIT_LEVEL.settings(), None, &AtomicBool::new(true), |_| {});
        assert_eq!(outcome, Err(Error::Cancelled));
        assert!(fs::read_dir(&d).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().contains("_compressed")));
        assert!(no_temp_files_left(&d));
    }

    #[test]
    fn cancel_leaves_nothing_behind() {
        let Some((_, d, input)) = book("split-cancel") else { return };
        let base = d.join("book_compressed.pdf");
        let result = split(&input, &base, 600_000, &AtomicBool::new(true), |_, _| {});
        assert_eq!(result, Err(Error::Cancelled));
        let files: Vec<_> = fs::read_dir(&d).unwrap().flatten().map(|e| e.file_name()).collect();
        assert!(files.iter().all(|f| !f.to_string_lossy().contains("_part")), "{files:?}");
        assert!(no_temp_files_left(&d));
    }

    #[test]
    fn page_limits_hold_alongside_the_size_limit() {
        let Some((gs, d, input)) = book("pages") else { return };
        // Pages only: 30 pages in parts of 7 gives 7, 7, 7, 7, 2.
        let base = d.join("book_compressed.pdf");
        let parts = split_loaded(Loaded::open(&input).unwrap(), &base, u64::MAX, Some(7), &AtomicBool::new(false), |_, _| {})
            .unwrap();
        let sizes: Vec<u32> = parts.iter().map(|p| p.pages.1 - p.pages.0 + 1).collect();
        assert_eq!(sizes, vec![7, 7, 7, 7, 2]);
        assert!(covers_all_pages(&parts, 30));
        for p in &parts {
            assert!(opens_cleanly(&gs, Path::new(&p.output)));
            fs::remove_file(&p.output).unwrap();
        }

        // Both: a size limit that alone would allow long parts still stops at 4 pages.
        let parts = split_loaded(Loaded::open(&input).unwrap(), &base, 50_000_000, Some(4), &AtomicBool::new(false), |_, _| {})
            .unwrap();
        assert!(parts.iter().all(|p| p.pages.1 - p.pages.0 < 4), "{parts:?}");
        assert!(covers_all_pages(&parts, 30));
        assert!(no_temp_files_left(&d));
    }

    #[test]
    fn page_limits_apply_to_any_result() {
        let Some((gs, d, input)) = book("limit-pages") else { return };
        let original = fs::metadata(&input).unwrap().len();
        let output = d.join("book_compressed.pdf");
        let cancel = AtomicBool::new(false);

        // A compressed file is cut up, and the whole one removed.
        let outcome = crate::engine::compress(&gs, &input, &output, &SPLIT_LEVEL.settings(), &cancel, |_| {}).unwrap();
        assert!(matches!(outcome, Outcome::Compressed { .. }), "{outcome:?}");
        let limited = limit_pages(outcome, &input, &output, 10, &cancel, |_| {}).unwrap();
        let Outcome::Split { parts, pages_per_part, target, .. } = limited else { panic!("{limited:?}") };
        assert_eq!((parts.len(), pages_per_part, target), (3, Some(10), None));
        assert!(!output.exists());
        for p in &parts {
            fs::remove_file(&p.output).unwrap();
        }

        // A kept original is cut up from the original, which stays.
        let kept = Outcome::KeptOriginal { original, attempted: original + 1 };
        let limited = limit_pages(kept, &input, &output, 20, &cancel, |_| {}).unwrap();
        let Outcome::Split { parts, .. } = limited else { panic!("{limited:?}") };
        assert_eq!(parts.len(), 2);
        assert!(input.is_file());
        for p in &parts {
            fs::remove_file(&p.output).unwrap();
        }

        // Few enough pages: nothing changes.
        let small = Outcome::AlreadySmall { original, target: original * 2 };
        assert_eq!(limit_pages(small.clone(), &input, &output, 30, &cancel, |_| {}).unwrap(), small);
        assert!(no_temp_files_left(&d));
    }

    /// Three pages with one text field each, plus a field "group" with a widget
    /// on page 1 and one on page 3.
    fn form_pdf(path: &Path) {
        use lopdf::{dictionary, Stream};
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let mut kids = Vec::new();
        let mut fields = Vec::new();
        let group = doc.new_object_id();
        let mut group_kids = Vec::new();
        for n in 1..=3 {
            let content = doc.add_object(Stream::new(dictionary! {}, b"0 0 m 10 10 l S".to_vec()));
            let page = doc.new_object_id();
            let rect = || vec![0.into(), 0.into(), 50.into(), 20.into()];
            let field = doc.add_object(dictionary! {
                "Type" => "Annot", "Subtype" => "Widget", "FT" => "Tx",
                "T" => Object::string_literal(format!("f{n}")), "Rect" => rect(), "P" => page,
            });
            let mut annots: Vec<Object> = vec![field.into()];
            fields.push(Object::Reference(field));
            if n != 2 {
                let w = doc.add_object(dictionary! {
                    "Type" => "Annot", "Subtype" => "Widget", "Rect" => rect(), "P" => page, "Parent" => group,
                });
                annots.push(w.into());
                group_kids.push(Object::Reference(w));
            }
            doc.objects.insert(
                page,
                Object::Dictionary(dictionary! {
                    "Type" => "Page", "Parent" => pages_id, "Contents" => content, "Annots" => annots,
                    "MediaBox" => vec![0.into(), 0.into(), 200.into(), 200.into()],
                }),
            );
            kids.push(Object::Reference(page));
        }
        doc.objects.insert(group, Object::Dictionary(dictionary! { "FT" => "Tx", "T" => Object::string_literal("group"), "Kids" => group_kids }));
        fields.push(Object::Reference(group));
        doc.objects.insert(pages_id, Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => kids, "Count" => 3 }));
        let form = doc.add_object(dictionary! { "Fields" => fields });
        let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id, "AcroForm" => form });
        doc.trailer.set("Root", catalog);
        doc.save(path).unwrap();
    }

    /// Names of the top-level form fields, and how many kids "group" has.
    fn form_fields(doc: &Document) -> (Vec<String>, usize) {
        let Ok(form) = doc.catalog().unwrap().get(b"AcroForm").and_then(|f| doc.dereference(f)).and_then(|(_, f)| f.as_dict())
        else {
            return (Vec::new(), 0);
        };
        let mut names = Vec::new();
        let mut group_kids = 0;
        for f in form.get(b"Fields").unwrap().as_array().unwrap() {
            let d = doc.get_dictionary(f.as_reference().unwrap()).unwrap();
            let name = String::from_utf8_lossy(d.get(b"T").unwrap().as_str().unwrap()).into_owned();
            if name == "group" {
                group_kids = d.get(b"Kids").unwrap().as_array().unwrap().len();
            }
            names.push(name);
        }
        (names, group_kids)
    }

    #[test]
    fn parts_keep_only_their_own_form_fields() {
        let d = std::env::temp_dir().join(format!("squeeza-split-form-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        let input = d.join("form.pdf");
        form_pdf(&input);
        assert_eq!(form_fields(&Document::load(&input).unwrap()), (vec!["f1".into(), "f2".into(), "f3".into(), "group".into()], 2));

        let doc = Document::load(&input).unwrap();
        let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
        let part = |first, last| Document::load_mem(&build(&doc, &pages, first, last).unwrap()).unwrap();
        assert_eq!(form_fields(&part(1, 1)), (vec!["f1".into(), "group".into()], 1));
        assert_eq!(form_fields(&part(2, 2)), (vec!["f2".into()], 0));
        assert_eq!(form_fields(&part(2, 3)), (vec!["f2".into(), "f3".into(), "group".into()], 1));
    }
}