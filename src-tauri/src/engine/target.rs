//! Target-size mode: run Ghostscript a few times, adjusting image resolution
//! until the file lands just under the size the user asked for.
//!
//! One knob drives everything: the image DPI. JPEG quality follows it (lower
//! DPI, lower quality), so smaller DPI always means a smaller file.
//! Between two runs, file size is modelled as a power law, `size ≈ c·dpiᵖ`.
//! Pixel count alone gives p = 2; quality rising with DPI makes it steeper, and
//! text that never shrinks makes it flatter, so p is measured from the two runs
//! rather than assumed. With one run only, p = 2.
//! Each new guess stays between the closest run under the target and the closest
//! run over it, so the search cannot run away.

use super::{run_once, Error, Outcome, Progress, Settings, TempFile};
use std::path::Path;
use std::sync::atomic::AtomicBool;

pub const MAX_PASSES: u32 = 5;
pub const MIN_DPI: u32 = 36;
pub const MAX_DPI: u32 = 300;
const START_DPI: u32 = 150;
/// A result between this share of the target and the target itself is good enough.
const ACCEPT_LOW: f64 = 0.9;
/// Where each guess aims, inside the accepted band.
const AIM: f64 = 0.95;

/// The settings used for a given DPI on the search's single knob.
pub fn settings_for(dpi: u32) -> Settings {
    let dpi = dpi.clamp(MIN_DPI, MAX_DPI);
    let t = (dpi - MIN_DPI) as f64 / (MAX_DPI - MIN_DPI) as f64;
    Settings {
        image_dpi: dpi,
        // Black-and-white scans stay readable; never below 200 dpi.
        mono_dpi: if dpi >= 100 { 300 } else { 200 },
        jpeg_quality: (55.0 + 30.0 * t).round() as u8,
        // Scale every image above the DPI, so size changes smoothly with it.
        downsample_threshold: 1.0,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Try {
    pub dpi: u32,
    pub size: u64,
}

fn accepted(size: u64, target: u64) -> bool {
    size <= target && size as f64 >= target as f64 * ACCEPT_LOW
}

/// The DPI to try next, or `None` when further runs cannot help:
/// the last result is in the accepted band, the knob is at its end, or the
/// remaining gap between runs is narrower than one DPI step.
pub fn next_dpi(tries: &[Try], target: u64) -> Option<u32> {
    let last = tries.last()?;
    if accepted(last.size, target) {
        return None;
    }
    let under = tries.iter().filter(|t| t.size <= target).max_by_key(|t| t.dpi);
    let over = tries.iter().filter(|t| t.size > target).min_by_key(|t| t.dpi);

    // The allowed range for the next guess, exclusive of runs already made.
    let (lo, hi) = match (under, over) {
        (Some(u), Some(o)) => (u.dpi + 1, o.dpi.saturating_sub(1)),
        (None, Some(o)) => (MIN_DPI, o.dpi.saturating_sub(1)),
        (Some(u), None) => (u.dpi + 1, MAX_DPI),
        (None, None) => unreachable!("tries is not empty"),
    };
    if lo > hi {
        return None;
    }

    let aim = target as f64 * AIM;
    let guess = match (under, over) {
        (Some(u), Some(o)) => solve(u, o, aim),
        _ => {
            let mut distinct: Vec<&Try> = tries.iter().rev().collect();
            distinct.dedup_by_key(|t| t.dpi);
            match distinct[..] {
                [p, q, ..] => solve(p, q, aim),
                // One run only: assume size grows with pixel count (p = 2).
                _ => last.dpi as f64 * (aim / last.size as f64).sqrt(),
            }
        }
    };
    let dpi = (guess.round().max(0.0) as u32).clamp(lo, hi);
    if tries.iter().any(|t| t.dpi == dpi) {
        return None;
    }
    Some(dpi)
}

/// Fits `size = c·dpiᵖ` through two runs and returns the DPI that gives `aim`.
fn solve(p: &Try, q: &Try, aim: f64) -> f64 {
    let (dp, dq) = (p.dpi as f64, q.dpi as f64);
    let (sp, sq) = (p.size.max(1) as f64, q.size.max(1) as f64);
    let exponent = (sq / sp).ln() / (dq / dp).ln();
    if !exponent.is_finite() || exponent <= 0.01 {
        // Size does not depend on DPI (no images): go to the end of the knob.
        return if aim < sp.min(sq) { MIN_DPI as f64 } else { MAX_DPI as f64 };
    }
    dp * (aim / sp).powf(1.0 / exponent)
}

/// Compresses `input` to at most `target` bytes, as close under it as a few runs allow.
pub fn compress_to_target(
    gs: &Path,
    input: &Path,
    output: &Path,
    target: u64,
    cancel: &AtomicBool,
    on_progress: impl FnMut(Progress),
) -> Result<Outcome, Error> {
    let original = std::fs::metadata(input)?.len();
    if original <= target {
        return Ok(Outcome::AlreadySmall { original, target });
    }
    search(gs, input, output, target, original, None, cancel, on_progress)
}

/// A run already made for this file: its DPI and size, and the file it wrote.
pub(crate) struct Done {
    pub tried: Try,
    pub file: TempFile,
}

/// The search behind `compress_to_target`. With `done`, that run counts as
/// pass 1 and the search goes on from it.
#[allow(clippy::too_many_arguments)]
pub(crate) fn search(
    gs: &Path,
    input: &Path,
    output: &Path,
    target: u64,
    original: u64,
    done: Option<Done>,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(Progress),
) -> Result<Outcome, Error> {
    let mut kept = Kept::default();
    let mut tries = Vec::new();
    let mut dpi = Some(START_DPI);
    let mut pass = 1;
    if let Some(Done { tried, file }) = done {
        tries.push(tried);
        kept.add(tried.size, file, target);
        dpi = next_dpi(&tries, target);
        pass = 2;
    }

    while let Some(d) = dpi.filter(|_| pass <= MAX_PASSES) {
        let tmp = TempFile::next_to(output);
        let size = run_once(gs, input, &tmp.0, &settings_for(d), None, cancel, |page, total| {
            on_progress(Progress { page, total, pass, passes: MAX_PASSES })
        })?;
        tries.push(Try { dpi: d, size });
        #[cfg(test)]
        eprintln!("  pass {pass}: {d} dpi -> {size}");
        kept.add(size, tmp, target);
        dpi = next_dpi(&tries, target);
        pass += 1;
    }
    kept.finish(output, original, target)
}

/// Only two results are worth keeping on disk: the best one under the target
/// (largest, so highest quality) and the smallest overall (the fallback).
#[derive(Default)]
struct Kept {
    best_under: Option<(u64, TempFile)>,
    smallest: Option<(u64, TempFile)>,
}

impl Kept {
    fn add(&mut self, size: u64, file: TempFile, target: u64) {
        if size <= target {
            if self.best_under.as_ref().is_none_or(|(s, _)| size > *s) {
                self.best_under = Some((size, file));
            }
        } else if self.smallest.as_ref().is_none_or(|(s, _)| size < *s) {
            self.smallest = Some((size, file));
        }
    }

    fn finish(self, output: &Path, original: u64, target: u64) -> Result<Outcome, Error> {
        let out = output.to_string_lossy().into_owned();
        if let Some((compressed, file)) = self.best_under {
            file.persist(output)?;
            return Ok(Outcome::Compressed { output: out, original, compressed });
        }
        let (compressed, file) = self.smallest.expect("at least one run finished");
        if compressed >= original {
            return Ok(Outcome::KeptOriginal { original, attempted: compressed });
        }
        file.persist(output)?;
        Ok(Outcome::TargetMissed { output: out, original, compressed, target })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::output_path;
    use crate::engine::tests::{make_pdf, no_temp_files_left, setup, MIXED_PS};

    /// Runs the search against a pretend file whose size is `a + k·dpi²`.
    fn simulate(a: f64, k: f64, target: u64) -> Vec<Try> {
        let size = |dpi: u32| (a + k * (dpi as f64).powi(2)) as u64;
        let mut tries = vec![Try { dpi: START_DPI, size: size(START_DPI) }];
        while let Some(dpi) = next_dpi(&tries, target) {
            tries.push(Try { dpi, size: size(dpi) });
            assert!(tries.len() <= MAX_PASSES as usize * 3, "search does not stop: {tries:?}");
        }
        tries
    }

    fn best_under(tries: &[Try], target: u64) -> Option<u64> {
        tries.iter().map(|t| t.size).filter(|&s| s <= target).max()
    }

    #[test]
    fn image_heavy_file_lands_in_band_quickly() {
        // 20 MB of images at 150 dpi, 200 KB of text; target 5 MB.
        let tries = simulate(200_000.0, 20_000_000.0 / 22_500.0, 5_000_000);
        let best = best_under(&tries, 5_000_000).unwrap();
        assert!(accepted(best, 5_000_000), "{tries:?}");
        assert!(tries.len() <= 3, "{tries:?}");
    }

    #[test]
    fn mixed_file_lands_in_band_within_max_passes() {
        // Half the file does not shrink.
        let tries = simulate(3_000_000.0, 3_000_000.0 / 22_500.0, 4_000_000);
        assert!(tries.len() <= MAX_PASSES as usize, "{tries:?}");
        assert!(accepted(best_under(&tries, 4_000_000).unwrap(), 4_000_000), "{tries:?}");
    }

    #[test]
    fn grows_resolution_when_first_run_is_far_below_target() {
        // At 150 dpi the file is 1 MB; the user allows 3 MB, so quality can go up.
        let tries = simulate(100_000.0, 900_000.0 / 22_500.0, 3_000_000);
        assert!(tries.iter().any(|t| t.dpi > START_DPI), "{tries:?}");
        let best = best_under(&tries, 3_000_000).unwrap();
        assert!(accepted(best, 3_000_000) || tries.iter().any(|t| t.dpi == MAX_DPI && t.size <= 3_000_000), "{tries:?}");
    }

    #[test]
    fn stops_at_minimum_when_target_is_unreachable() {
        // 2 MB never shrinks; target 1 MB.
        let tries = simulate(2_000_000.0, 50.0, 1_000_000);
        assert_eq!(best_under(&tries, 1_000_000), None);
        assert_eq!(tries.last().unwrap().dpi, MIN_DPI, "{tries:?}");
        assert!(tries.len() <= 3, "{tries:?}");
    }

    #[test]
    fn stops_when_size_does_not_depend_on_dpi() {
        let tries = simulate(500_000.0, 0.0, 100_000);
        assert!(tries.len() <= 3, "{tries:?}");
    }

    #[test]
    fn quality_follows_dpi() {
        assert_eq!(settings_for(MAX_DPI).jpeg_quality, 85);
        assert_eq!(settings_for(MIN_DPI).jpeg_quality, 55);
        assert_eq!(settings_for(MIN_DPI).mono_dpi, 200);
        assert!(settings_for(150).jpeg_quality > settings_for(72).jpeg_quality);
    }

    #[test]
    fn real_file_ends_under_target() {
        let Some((gs, d)) = setup("target") else { return };
        let input = make_pdf(&gs, &d, "mixed.pdf", MIXED_PS, &[]);
        let target = 150_000;
        let output = output_path(&input, "_compressed");
        let mut passes = 0;
        let outcome = compress_to_target(&gs, &input, &output, target, &AtomicBool::new(false), |p| passes = passes.max(p.pass))
            .unwrap();
        let Outcome::Compressed { compressed, .. } = outcome else { panic!("{outcome:?}") };
        assert!(compressed <= target, "{compressed}");
        assert!(compressed as f64 >= target as f64 * 0.5, "too far under the target: {compressed}");
        assert!(passes <= MAX_PASSES);
        assert!(output.is_file());
        assert!(no_temp_files_left(&d));
    }

    /// Prints how close real runs get. `cargo test --lib report_accuracy -- --ignored --nocapture`
    /// with SQUEEZA_SAMPLE pointing at a PDF.
    #[test]
    #[ignore]
    fn report_accuracy() {
        let Some((gs, d)) = setup("accuracy") else { return };
        let sample = std::env::var("SQUEEZA_SAMPLE").expect("set SQUEEZA_SAMPLE");
        let input = d.join("sample.pdf");
        std::fs::copy(sample, &input).unwrap();
        let original = std::fs::metadata(&input).unwrap().len();
        for share in [0.5, 0.2, 0.1, 0.05, 0.02] {
            let target = (original as f64 * share) as u64;
            let output = output_path(&input, &format!("_{share}"));
            let mut passes = 0;
            let outcome =
                compress_to_target(&gs, &input, &output, target, &AtomicBool::new(false), |p| passes = passes.max(p.pass))
                    .unwrap();
            let got = match outcome {
                Outcome::Compressed { compressed, .. } | Outcome::TargetMissed { compressed, .. } => compressed,
                other => panic!("{other:?}"),
            };
            eprintln!(
                "target {:>9} -> {:>9} ({:>5.1}% of target) in {passes} passes",
                target,
                got,
                got as f64 / target as f64 * 100.0
            );
        }
    }

    #[test]
    fn real_file_already_small_is_left_alone() {
        let Some((gs, d)) = setup("target-small") else { return };
        let input = make_pdf(&gs, &d, "mixed.pdf", MIXED_PS, &[]);
        let output = output_path(&input, "_compressed");
        let outcome = compress_to_target(&gs, &input, &output, 50_000_000, &AtomicBool::new(false), |_| {}).unwrap();
        assert!(matches!(outcome, Outcome::AlreadySmall { .. }), "{outcome:?}");
        assert!(!output.exists());
    }

    #[test]
    fn real_file_unreachable_target_keeps_smallest() {
        let Some((gs, d)) = setup("target-miss") else { return };
        let input = make_pdf(&gs, &d, "mixed.pdf", MIXED_PS, &[]);
        let output = output_path(&input, "_compressed");
        let outcome = compress_to_target(&gs, &input, &output, 1_000, &AtomicBool::new(false), |_| {}).unwrap();
        let Outcome::TargetMissed { compressed, original, .. } = outcome else { panic!("{outcome:?}") };
        assert!(compressed > 1_000 && compressed < original);
        assert!(output.is_file());
        assert!(no_temp_files_left(&d));
    }
}
