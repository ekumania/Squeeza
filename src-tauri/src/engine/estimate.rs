//! How big a file will be after compression, worked out before the user presses Start.
//!
//! Small files are simply compressed into a scratch file: that takes a second or
//! two now that Ghostscript reads files directly, and the answer is exact.
//! Big files are sampled: a few pages from the scanned group and a few from the
//! digital group are compressed, and each group's shrink ratio is applied to all
//! of that group's bytes (see `analyze` for how bytes are assigned to pages).

use super::analyze::{analyze, spread, Analysis};
use super::{run_once, Error, Settings, TempFile};
use serde::Serialize;
use std::path::Path;
use std::sync::atomic::AtomicBool;

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Estimate {
    pub original: u64,
    /// Expected size after compression. May exceed `original`: Squeeza then keeps the original.
    pub estimated: u64,
    /// True when the whole file was compressed, so `estimated` is what Start will produce.
    pub exact: bool,
    pub pages: Option<u32>,
    pub scanned_pages: Option<u32>,
    pub jbig2: bool,
}

/// When to compress the whole file instead of sampling.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub full_run_max_pages: u32,
    pub full_run_max_bytes: u64,
    pub sample_pages_per_group: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { full_run_max_pages: 40, full_run_max_bytes: 15 * 1024 * 1024, sample_pages_per_group: 3 }
    }
}

pub fn estimate(gs: &Path, input: &Path, settings: &Settings, cancel: &AtomicBool) -> Result<Estimate, Error> {
    estimate_with(gs, input, settings, cancel, Limits::default())
}

pub fn estimate_with(
    gs: &Path,
    input: &Path,
    settings: &Settings,
    cancel: &AtomicBool,
    limits: Limits,
) -> Result<Estimate, Error> {
    let original = std::fs::metadata(input)?.len();
    let analysis = analyze(input);
    let mut result = Estimate {
        original,
        estimated: original,
        exact: false,
        pages: analysis.as_ref().map(|a| a.pages),
        scanned_pages: analysis.as_ref().map(|a| a.scanned_pages),
        jbig2: analysis.as_ref().is_some_and(|a| a.jbig2),
    };

    let sampled = match &analysis {
        Some(a) if a.pages > limits.full_run_max_pages && original > limits.full_run_max_bytes => a,
        _ => {
            result.estimated = run_to_scratch(gs, input, settings, None, cancel)?;
            result.exact = true;
            return Ok(result);
        }
    };
    result.estimated = sampled_estimate(gs, input, settings, cancel, sampled, original, limits)?;
    Ok(result)
}

fn sampled_estimate(
    gs: &Path,
    input: &Path,
    settings: &Settings,
    cancel: &AtomicBool,
    a: &Analysis,
    original: u64,
    limits: Limits,
) -> Result<u64, Error> {
    // Shared bytes (fonts, structure) are spread evenly over the pages, on both
    // the input side and the sample side, so they shrink at the group's ratio.
    let shared_per_page = a.shared_bytes(original) as f64 / a.pages.max(1) as f64;
    let bytes_of = |pages: &[u32]| -> f64 {
        pages.iter().map(|p| a.page_bytes[*p as usize - 1] as f64 + shared_per_page).sum()
    };

    // Three groups that shrink differently: digital pages; scans sharp enough for
    // Ghostscript to scale down (more than `threshold` times the target DPI, its own
    // rule); and scans it only re-encodes.
    let limit = settings.image_dpi as f64 * settings.downsample_threshold as f64;
    let mut groups: [Vec<u32>; 3] = Default::default();
    for p in 1..=a.pages {
        let i = p as usize - 1;
        let group = match (a.scanned[i], a.scan_dpi[i]) {
            (false, _) => 0,
            (true, Some(dpi)) if dpi <= limit => 2,
            (true, _) => 1,
        };
        groups[group].push(p);
    }

    let mut estimated = 0.0;
    for group in groups {
        if group.is_empty() {
            continue;
        }
        // Spread the sample over the group sorted by page size, not by position:
        // pages of different sizes often differ in resolution, and Ghostscript only
        // scales down images well above the target DPI, so they shrink differently.
        // Each sample page is compressed on its own, and every page of the group
        // takes the shrink ratio of the sample page closest to it in size.
        let mut by_size = group;
        by_size.sort_by_key(|p| a.page_bytes[*p as usize - 1]);
        let sample = spread(&by_size, limits.sample_pages_per_group);
        let mut ratios = Vec::with_capacity(sample.len());
        for &page in &sample {
            let out = run_to_scratch(gs, input, settings, Some(&page.to_string()), cancel)? as f64;
            let rank = by_size.iter().position(|p| *p == page).unwrap_or(0);
            ratios.push((rank, out / bytes_of(&[page]).max(1.0)));
        }
        for (rank, page) in by_size.iter().enumerate() {
            let nearest = ratios.iter().min_by_key(|(r, _)| r.abs_diff(rank)).map_or(1.0, |(_, ratio)| *ratio);
            estimated += nearest * bytes_of(&[*page]);
        }
    }
    Ok(estimated.round() as u64)
}

/// Compresses into a scratch file in the temp folder and returns its size.
/// The temp folder is used because the input's folder may be read-only.
fn run_to_scratch(
    gs: &Path,
    input: &Path,
    settings: &Settings,
    page_list: Option<&str>,
    cancel: &AtomicBool,
) -> Result<u64, Error> {
    let scratch_dir = std::env::temp_dir().join("squeeza");
    std::fs::create_dir_all(&scratch_dir)?;
    let tmp = TempFile::next_to(&scratch_dir.join("estimate.pdf"));
    run_once(gs, input, &tmp.0, settings, page_list, cancel, |_, _| {})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::tests::{make_pdf, setup};
    use crate::engine::{compress, output_path, Level, Outcome};

    /// 24 pages: every third page is text, the rest are noisy scans of varying
    /// size (different seeds and resolutions), so groups differ inside too.
    fn long_mixed_ps() -> String {
        let mut ps = String::from(
            "%!PS
/Helvetica findfont 14 scalefont setfont
/text { 72 720 moveto (Digital page with some text.) show 72 700 moveto (More text here.) show showpage } def
/scan { /h exch def /w exch def srand /row w 3 mul string def
  gsave 0 0 translate 612 792 scale
  w h 8 [w 0 0 h neg 0 h] { 0 1 w 3 mul 1 sub { row exch rand -16 bitshift 63 and 128 add put } for row }
  false 3 colorimage grestore showpage } def
",
        );
        for i in 0..24 {
            if i % 3 == 0 {
                ps.push_str("text\n");
            } else {
                let (w, h) = if i % 2 == 0 { (900, 1200) } else { (1100, 1400) };
                ps.push_str(&format!("{} {w} {h} scan\n", i + 1));
            }
        }
        ps
    }

    #[test]
    fn small_files_are_estimated_exactly() {
        let Some((gs, d)) = setup("estimate-exact") else { return };
        let input = make_pdf(&gs, &d, "mixed.pdf", crate::engine::tests::MIXED_PS, &[]);
        let settings = Level::Medium.settings();
        let e = estimate(&gs, &input, &settings, &AtomicBool::new(false)).unwrap();
        assert!(e.exact);
        let out = output_path(&input, "_c");
        let Outcome::Compressed { compressed, .. } =
            compress(&gs, &input, &out, &settings, &AtomicBool::new(false), |_| {}).unwrap()
        else {
            panic!()
        };
        // Same settings, same file: only Ghostscript's timestamps and document ID differ.
        assert!(e.estimated.abs_diff(compressed) <= 64, "{} vs {compressed}", e.estimated);
    }

    #[test]
    fn sampled_estimate_is_close_to_real_result() {
        let Some((gs, d)) = setup("estimate-sampled") else { return };
        let input = make_pdf(&gs, &d, "long.pdf", &long_mixed_ps(), &[]);
        let force_sampling = Limits { full_run_max_pages: 0, full_run_max_bytes: 0, sample_pages_per_group: 3 };
        for level in [Level::Low, Level::Medium, Level::High] {
            let settings = level.settings();
            let e = estimate_with(&gs, &input, &settings, &AtomicBool::new(false), force_sampling).unwrap();
            assert!(!e.exact);
            assert_eq!(e.pages, Some(24));
            assert_eq!(e.scanned_pages, Some(16));
            let out = output_path(&input, &format!("_{level:?}"));
            let real = match compress(&gs, &input, &out, &settings, &AtomicBool::new(false), |_| {}).unwrap() {
                Outcome::Compressed { compressed, .. } => compressed,
                Outcome::KeptOriginal { attempted, .. } => attempted,
                other => panic!("{other:?}"),
            };
            let error = e.estimated as f64 / real as f64 - 1.0;
            eprintln!("{level:?}: estimated {} real {real} ({:+.1}%)", e.estimated, error * 100.0);
            assert!(error.abs() < 0.15, "{level:?}: estimated {} vs real {real}", e.estimated);
        }
    }

}
