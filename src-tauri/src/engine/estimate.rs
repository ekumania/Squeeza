//! How big a file will be after compression, worked out before the user presses Start.
//!
//! Small files are simply compressed into a scratch file: that takes a second or
//! two now that Ghostscript reads files directly, and the answer is exact.
//! Big files are sampled: a few pages from the scanned group and a few from the
//! digital group are compressed, and each group's shrink ratio is applied to all
//! of that group's bytes (see `analyze` for how bytes are assigned to pages).
//! The bytes every compressed file carries once (structure, fonts) are taken
//! out of each sample first and added once to the total.

use super::analyze::{analyze, analyze_doc, spread, Analysis};
use super::{run_once, Error, Settings, TempFile};
use lopdf::Document;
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
    /// Target-size mode with splitting: the size at the split level, which is
    /// what gets cut into parts. See `parts` for turning it into a part count.
    pub split_estimated: Option<u64>,
    /// …the bytes every part carries besides its pages (fonts, structure)…
    pub split_overhead: Option<u64>,
    /// …and the biggest page at the split level. When it does not fit in a part
    /// with the overhead, the 36 dpi version (`estimated`) is split instead.
    pub split_biggest_page: Option<u64>,
}

/// About how many parts a file of `split_estimated` bytes and `pages` pages
/// makes at `target` bytes a part, when every part carries `overhead` bytes
/// besides its pages. Parts rarely fill up completely, as pages cannot be cut,
/// so each is counted at 95% of the target; and no part has less than a page.
/// `None` when the overhead alone takes up a part.
/// The app page works out the count itself, the same way, as the target is typed.
#[cfg(test)]
pub fn parts(split_estimated: u64, overhead: u64, pages: u32, target: u64) -> Option<u64> {
    let room = (target as f64 * 0.95) as u64;
    let per_part = room.checked_sub(overhead).filter(|r| *r > 0)?;
    Some(split_estimated.saturating_sub(overhead).div_ceil(per_part).clamp(1, pages.max(1) as u64))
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
    estimate_from(gs, input, settings, cancel, limits, analysis.as_ref(), original)
}

fn estimate_from(
    gs: &Path,
    input: &Path,
    settings: &Settings,
    cancel: &AtomicBool,
    limits: Limits,
    analysis: Option<&Analysis>,
    original: u64,
) -> Result<Estimate, Error> {
    let run = run(gs, input, settings, cancel, limits, analysis, original, false)?;
    Ok(Estimate {
        original,
        estimated: run.estimated,
        exact: run.exact,
        pages: analysis.map(|a| a.pages),
        scanned_pages: analysis.map(|a| a.scanned_pages),
        jbig2: analysis.is_some_and(|a| a.jbig2),
        split_estimated: None,
        split_overhead: None,
        split_biggest_page: None,
    })
}

/// Target-size mode with splitting: `estimated` is the size at the strongest
/// settings (is the target in reach?), `split_estimated` the size at the split
/// level (how many parts if it is not).
pub fn estimate_split(
    gs: &Path,
    input: &Path,
    strongest: &Settings,
    split_level: &Settings,
    cancel: &AtomicBool,
) -> Result<Estimate, Error> {
    estimate_split_with(gs, input, strongest, split_level, cancel, Limits::default())
}

pub fn estimate_split_with(
    gs: &Path,
    input: &Path,
    strongest: &Settings,
    split_level: &Settings,
    cancel: &AtomicBool,
    limits: Limits,
) -> Result<Estimate, Error> {
    let original = std::fs::metadata(input)?.len();
    let analysis = analyze(input);
    let mut e = estimate_from(gs, input, strongest, cancel, limits, analysis.as_ref(), original)?;
    let split = run(gs, input, split_level, cancel, limits, analysis.as_ref(), e.original, true)?;
    // Measured on the compressed file when there is one; otherwise the original's
    // fonts, which Ghostscript carries over or subsets (so this errs on the side
    // of more parts).
    let overhead = split
        .overhead
        .or_else(|| analysis.as_ref().map(Analysis::part_overhead))
        .unwrap_or(super::analyze::BARE_PDF_BYTES);
    e.split_estimated = Some(split.estimated);
    e.split_overhead = Some(overhead.min(split.estimated));
    e.split_biggest_page = split.biggest_page;
    Ok(e)
}

struct Run {
    estimated: u64,
    exact: bool,
    /// What each part of the compressed file would carry besides its pages, when
    /// the file was made whole and `measure_overhead` asked for it.
    overhead: Option<u64>,
    /// The compressed file's biggest page: measured, or estimated from the samples.
    biggest_page: Option<u64>,
}

#[allow(clippy::too_many_arguments)]
fn run(
    gs: &Path,
    input: &Path,
    settings: &Settings,
    cancel: &AtomicBool,
    limits: Limits,
    analysis: Option<&Analysis>,
    original: u64,
    measure_overhead: bool,
) -> Result<Run, Error> {
    match analysis {
        Some(a) if a.pages > limits.full_run_max_pages && original > limits.full_run_max_bytes => {
            let (estimated, biggest) = sampled_estimate(gs, input, settings, cancel, a, limits)?;
            Ok(Run { estimated, exact: false, overhead: None, biggest_page: Some(biggest) })
        }
        _ => {
            let (size, file) = scratch_run(gs, input, settings, None, cancel)?;
            let measured = measure_overhead
                .then(|| Document::load(&file.0).ok().and_then(|d| analyze_doc(&d)))
                .flatten();
            Ok(Run {
                estimated: size,
                exact: true,
                overhead: measured.as_ref().map(Analysis::part_overhead),
                biggest_page: measured.as_ref().map(Analysis::biggest_page),
            })
        }
    }
}

fn sampled_estimate(
    gs: &Path,
    input: &Path,
    settings: &Settings,
    cancel: &AtomicBool,
    a: &Analysis,
    limits: Limits,
) -> Result<(u64, u64), Error> {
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

    // Spread each group's sample over the group sorted by page size, not by
    // position: pages of different sizes often differ in resolution, and
    // Ghostscript only scales down images well above the target DPI, so they
    // shrink differently. Each sample page is compressed into a file of its own.
    let groups: Vec<Vec<u32>> = groups
        .into_iter()
        .filter(|g| !g.is_empty())
        .map(|mut g| {
            g.sort_by_key(|p| a.page_bytes[*p as usize - 1]);
            g
        })
        .collect();
    let mut samples: Vec<(usize, u32, Sample)> = Vec::new();
    for (g, group) in groups.iter().enumerate() {
        for page in spread(group, limits.sample_pages_per_group) {
            samples.push((g, page, sample_run(gs, input, settings, &page.to_string(), cancel)?));
        }
    }

    // Every sample file carries a whole file's fixed bytes, which the real output
    // carries once: header, catalog, xref, and anything pages share. When pages
    // compress to a few KB, that is most of a sample. Compressing two sample
    // pages together tells how much: what they share is counted once there.
    // Fonts are measured in each file instead, as only digital pages share them.
    let fixed = fixed_bytes(gs, input, settings, cancel, &samples)?;
    let fonts = samples.iter().map(|(_, _, s)| s.fonts).max().unwrap_or(0);

    // Each page of a group takes the shrink ratio of its own bytes (not the
    // file's shared bytes) of the sample page closest to it in size.
    let own_bytes = |page: u32| a.page_bytes[page as usize - 1].max(1) as f64;
    let mut estimated = (fixed + fonts) as f64;
    let mut biggest: f64 = 0.0;
    for (g, group) in groups.iter().enumerate() {
        let ratios: Vec<(usize, f64)> = samples
            .iter()
            .filter(|(sg, _, _)| *sg == g)
            .map(|(_, page, s)| {
                let rank = group.iter().position(|p| p == page).unwrap_or(0);
                (rank, s.own(fixed) as f64 / own_bytes(*page))
            })
            .collect();
        for (rank, page) in group.iter().enumerate() {
            let nearest = ratios.iter().min_by_key(|(r, _)| r.abs_diff(rank)).map_or(1.0, |(_, ratio)| *ratio);
            let page_estimate = nearest * own_bytes(*page);
            estimated += page_estimate;
            biggest = biggest.max(page_estimate);
        }
    }
    Ok((estimated.round() as u64, biggest.round() as u64))
}

/// One sample: the size of a scratch file holding some pages, and the embedded
/// font programs in it.
#[derive(Debug, Clone, Copy)]
struct Sample {
    size: u64,
    fonts: u64,
}

impl Sample {
    /// The sample's bytes besides its fonts.
    fn bare(self) -> u64 {
        self.size.saturating_sub(self.fonts)
    }

    /// The bytes of the sample's own pages, without the file's `fixed` bytes or fonts.
    fn own(self, fixed: u64) -> u64 {
        self.bare().saturating_sub(fixed)
    }
}

fn sample_run(
    gs: &Path,
    input: &Path,
    settings: &Settings,
    page_list: &str,
    cancel: &AtomicBool,
) -> Result<Sample, Error> {
    let (size, file) = scratch_run(gs, input, settings, Some(page_list), cancel)?;
    let fonts = Document::load(&file.0).ok().and_then(|d| analyze_doc(&d)).map_or(0, |a| a.font_bytes);
    Ok(Sample { size, fonts })
}

/// The bytes a compressed file carries once whatever its pages, fonts aside:
/// a + b − (a and b together), from one more run on two samples. They are the
/// smallest samples of two different groups when there are two groups, as
/// pages of one kind may share more (a font's description, say) than all pages
/// do; within a group, the two smallest. Small pages make a quick run.
/// Never more than a sample holds, so no page comes out negative; 0 when there
/// are not two samples to compare.
fn fixed_bytes(
    gs: &Path,
    input: &Path,
    settings: &Settings,
    cancel: &AtomicBool,
    samples: &[(usize, u32, Sample)],
) -> Result<u64, Error> {
    let mut by_size: Vec<&(usize, u32, Sample)> = samples.iter().collect();
    by_size.sort_by_key(|(_, _, s)| s.size);
    let Some(&&(group_a, a, sample_a)) = by_size.first() else { return Ok(0) };
    let other = by_size.iter().skip(1).find(|(g, _, _)| *g != group_a).or_else(|| by_size.get(1));
    let Some(&&(_, b, sample_b)) = other else { return Ok(0) };
    let both = sample_run(gs, input, settings, &format!("{},{}", a.min(b), a.max(b)), cancel)?;
    let fixed = (sample_a.bare() + sample_b.bare()).saturating_sub(both.bare());
    Ok(fixed.min(sample_a.bare()))
}

/// Compresses into a scratch file in the temp folder and returns its size.
/// The temp folder is used because the input's folder may be read-only.
#[cfg(test)]
fn run_to_scratch(
    gs: &Path,
    input: &Path,
    settings: &Settings,
    page_list: Option<&str>,
    cancel: &AtomicBool,
) -> Result<u64, Error> {
    scratch_run(gs, input, settings, page_list, cancel).map(|(size, _)| size)
}

/// Like `run_to_scratch`, handing back the scratch file too (deleted when dropped).
fn scratch_run(
    gs: &Path,
    input: &Path,
    settings: &Settings,
    page_list: Option<&str>,
    cancel: &AtomicBool,
) -> Result<(u64, TempFile), Error> {
    let scratch_dir = std::env::temp_dir().join("squeeza");
    std::fs::create_dir_all(&scratch_dir)?;
    let tmp = TempFile::next_to(&scratch_dir.join("estimate.pdf"));
    let size = run_once(gs, input, &tmp.0, settings, page_list, cancel, |_, _| {})?;
    Ok((size, tmp))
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
        // The levels, and the 36 dpi settings target-size mode tries last, whose
        // pages compress to a few KB each.
        let strongest = crate::engine::target::settings_for(crate::engine::target::MIN_DPI);
        let cases = [Level::Low, Level::Medium, Level::High]
            .map(|level| (format!("{level:?}"), level.settings()))
            .into_iter()
            .chain([("36dpi".to_string(), strongest)]);
        for (level, settings) in cases {
            let e = estimate_with(&gs, &input, &settings, &AtomicBool::new(false), force_sampling).unwrap();
            assert!(!e.exact);
            assert_eq!(e.pages, Some(24));
            assert_eq!(e.scanned_pages, Some(16));
            let out = output_path(&input, &format!("_{level}"));
            let real = match compress(&gs, &input, &out, &settings, &AtomicBool::new(false), |_| {}).unwrap() {
                Outcome::Compressed { compressed, .. } => compressed,
                Outcome::KeptOriginal { attempted, .. } => attempted,
                other => panic!("{other:?}"),
            };
            let error = e.estimated as f64 / real as f64 - 1.0;
            eprintln!("{level}: estimated {} real {real} ({:+.1}%)", e.estimated, error * 100.0);
            assert!(error.abs() < 0.15, "{level}: estimated {} vs real {real}", e.estimated);
        }
    }

    #[test]
    fn part_count_follows_size_overhead_and_target() {
        assert_eq!(parts(1_000_000, 0, 50, 1_000_000), Some(2), "a full-size file does not fit 95%");
        assert_eq!(parts(900_000, 0, 50, 1_000_000), Some(1));
        assert_eq!(parts(10_000_000, 50_000, 50, 1_000_000), Some(12), "9.95 MB in 900 KB parts");
        assert_eq!(parts(10, 0, 50, 1_000_000), Some(1));
        assert_eq!(parts(10_000_000, 0, 4, 1_000_000), Some(4), "no part has less than a page");
        assert_eq!(parts(10_000_000, 960_000, 50, 1_000_000), None);
    }

    /// The part count the page shows: like `compress_to_target_or_split`, the Medium
    /// version is split if its biggest page fits in a part, else the 36 dpi one.
    fn expected_parts(e: &Estimate, target: u64) -> Option<u64> {
        let (overhead, biggest) = (e.split_overhead?, e.split_biggest_page?);
        let fits = biggest + overhead <= (target as f64 * 0.97) as u64;
        let size = if fits { e.split_estimated? } else { e.estimated };
        parts(size, overhead, e.pages?, target)
    }

    /// Estimates with splitting on, then splits for real, and compares the part counts.
    fn check_split_estimate(name: &str, ps: &str, limits: Limits) {
        let Some((gs, d)) = setup(name) else { return };
        let input = make_pdf(&gs, &d, "book.pdf", ps, &[]);
        let strongest = crate::engine::target::settings_for(crate::engine::target::MIN_DPI);
        let split_level = crate::engine::split::SPLIT_LEVEL.settings();
        let e = estimate_split_with(&gs, &input, &strongest, &split_level, &AtomicBool::new(false), limits).unwrap();
        let (split_estimated, overhead) = (e.split_estimated.unwrap(), e.split_overhead.unwrap());
        // Targets come from the real strongest size, so they sit where they are meant to.
        let real_strongest = run_to_scratch(&gs, &input, &strongest, None, &AtomicBool::new(false)).unwrap();
        eprintln!("{name}: strongest estimated {} real {real_strongest}", e.estimated);
        let error = e.estimated as f64 / real_strongest as f64 - 1.0;
        assert!(error.abs() < 0.15, "strongest estimate {} vs real {real_strongest}", e.estimated);
        assert!(split_estimated > e.estimated, "{e:?}");

        let real_medium = run_to_scratch(&gs, &input, &split_level, None, &AtomicBool::new(false)).unwrap();
        let error = split_estimated as f64 / real_medium as f64 - 1.0;
        assert!(error.abs() < 0.15, "split estimate {split_estimated} vs real {real_medium}");

        // Just out of reach, and far out of reach.
        for share in [0.9, 0.3] {
            let target = (real_strongest as f64 * share) as u64;
            let guessed = expected_parts(&e, target).unwrap();
            let output = output_path(&input, &format!("_{share}"));
            let outcome = crate::engine::split::compress_to_target_or_split(
                &gs, &input, &output, target, &AtomicBool::new(false), |_| {},
            )
            .unwrap();
            let Outcome::Split { parts: real, .. } = outcome else { panic!("{outcome:?}") };
            eprintln!(
                "{name} {share}: overhead {overhead}, biggest page {:?}, guessed {guessed} parts, made {} ({:?})",
                e.split_biggest_page,
                real.len(),
                real.iter().map(|p| p.size).collect::<Vec<_>>()
            );
            let made = real.len() as u64;
            assert!(real.iter().all(|p| !p.over), "{real:?}");
            assert!(guessed.abs_diff(made) <= 1, "guessed {guessed}, made {made}");
        }
    }

    #[test]
    fn whole_file_split_estimate_predicts_parts() {
        check_split_estimate("estimate-split", crate::engine::split::tests::BOOK_PS, Limits::default());
    }

    #[test]
    fn sampled_split_estimate_predicts_parts() {
        let force_sampling = Limits { full_run_max_pages: 0, full_run_max_bytes: 0, sample_pages_per_group: 3 };
        check_split_estimate("estimate-split-sampled", &long_mixed_ps(), force_sampling);
    }
}
