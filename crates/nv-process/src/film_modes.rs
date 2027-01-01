//! The film's colour from the commonest colour at each darkness.
//!
//! [`slide_modes`] votes each slide's pixels into a map of red and blue
//! density, per band of green density. [`fit_modes`] finds the blue and red
//! shares that run along the most common colour at every darkness, each slide
//! voting alike. The brightest whites do not take part in the fit; they only
//! confirm it, so a roll whose commonest colour is blue sky keeps the built-in
//! correction.

use crate::film_colour::{self, BUILT_IN, FilmCurve};
use crate::{Proxy, conversion};

/// The longer side is box-averaged down to about this many pixels.
const TARGET_LONG: usize = 850;
/// Densities outside this range are not picture (a clipped black or white).
const DENSITY_LOW: f32 = 0.014;
const DENSITY_HIGH: f32 = 3.3;
/// Width of a darkness band, in green density.
const BAND: f64 = 0.1;
/// Bands from green density 0.2 up to (not including) 1.8.
const BAND_FIRST: usize = 2;
const BAND_END: usize = 18;
/// A band counts with this many pixels per [`BAND_REFERENCE`] pixels used.
const BAND_PIXELS: f64 = 150.0;
const BAND_REFERENCE: f64 = 80_000.0;
/// Vote map: cells of this size, starting at [`LO`], [`NC`] a side.
const CELL: f64 = 0.02;
const LO: f64 = -1.3;
const NC: usize = 90;
/// The whites are the brightest 1 in this many pixels, and at least [`WHITE_MIN`].
const WHITE_SHARE: usize = 100;
const WHITE_MIN: usize = 40;
/// A slide with fewer usable pixels than this is not measured.
const MIN_PIXELS: usize = 40;
/// Slides needed for a verdict other than [`ModeVerdict::TooFew`], and for a sure one.
const MIN_SLIDES: usize = 5;
const SURE_SLIDES: usize = 12;
/// A white's miss in darkness is capped at this, so one bad slide cannot dominate.
const WHITE_CAP: f64 = 0.3;
/// Where the curve goes straight: the top of the darkness range.
const CURVE_TOP: f32 = 1.8;
/// The built-in blue share.
const BUILT_IN_BLUE: f32 = BUILT_IN[2];

/// Votes for one darkness band: a [`NC`] by [`NC`] map of (red - green, blue -
/// green) density, row-major by red, each cell a fraction of the band's pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct BandVotes {
    pub band: usize,
    pub cells: Vec<f32>,
}

/// One slide's votes per darkness band, its white and its black.
#[derive(Debug, Clone, PartialEq)]
pub struct SlideModes {
    pub votes: Vec<BandVotes>,
    /// Median `[red, green, blue]` density of the brightest whites.
    pub white: [f32; 3],
    /// From [`film_colour::measure_black`].
    pub black: Option<[f32; 3]>,
}

/// How far to trust a [`ModeFit`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModeVerdict {
    /// Under [`MIN_SLIDES`] slides with votes.
    TooFew,
    /// The whites miss the curve, so the built-in correction stays.
    WhitesDisagree,
    /// The built-in correction already fits; no curve is offered.
    BuiltInFits,
    /// A curve fits, but few slides or the halves disagree.
    Unsure,
    /// A curve fits, and the whites and halves agree with it.
    Good,
}

/// The result of [`fit_modes`].
#[derive(Debug, Clone, PartialEq)]
pub struct ModeFit {
    /// `[red, 1, blue]` densities to render with: the curve's, or the built-in.
    pub density: [f32; 3],
    /// Only for [`ModeVerdict::Good`] and [`ModeVerdict::Unsure`].
    pub curve: Option<FilmCurve>,
    /// Slides with votes that the fit used.
    pub slides: usize,
    /// RMS over the slides of the whites' miss in darkness under the curve.
    pub whites_curve: f32,
    /// The same under the built-in blue share.
    pub whites_built_in: f32,
    /// Absolute difference of the even and odd slides' blue density at 1.6;
    /// NaN under [`MIN_SLIDES`] + 1 slides.
    pub halves: f32,
    pub verdict: ModeVerdict,
    /// `[blue at 0.4, blue at 1.6, red at 0.4, red at 1.6]`.
    pub shares: [f32; 4],
}

/// Vote one slide. `None` when it has too few usable pixels. The proxy is
/// box-averaged first so its longer side is about [`TARGET_LONG`] pixels.
pub fn slide_modes(proxy: &Proxy, region: Option<[f32; 4]>) -> Option<SlideModes> {
    let (w, h) = (proxy.width, proxy.height);
    if w == 0 || h == 0 || proxy.pixels.len() != w * h * 3 {
        return None;
    }
    let factor = (w.max(h) / TARGET_LONG).max(1);
    let (bw, bh) = (w / factor, h / factor);
    if bw == 0 || bh == 0 {
        return None;
    }
    let avg = Proxy::new(bw, bh, proxy.factor * factor, box_average(proxy, factor, bw, bh));
    let px = &avg.pixels;

    let (x0, x1, y0, y1) = conversion::interior(bw, bh, region.or(Some([0.0, 0.0, 1.0, 1.0])));
    let mut used: Vec<[f32; 3]> = Vec::new();
    for y in y0..y1 {
        for x in x0..x1 {
            let i = (y * bw + x) * 3;
            let d = [0, 1, 2].map(|c| -px[i + c].max(1e-5).log10());
            if d.iter().all(|&v| v > DENSITY_LOW && v < DENSITY_HIGH) {
                used.push(d);
            }
        }
    }
    if used.len() < MIN_PIXELS {
        return None;
    }

    // The whites: the brightest by the largest share-corrected density. Ties
    // keep their pixel order, so the answer does not depend on the sort.
    let mut by_white: Vec<(f32, [f32; 3])> = used.iter().map(|d| ((d[0] / BUILT_IN[0]).max(d[1] / BUILT_IN[1]).max(d[2] / BUILT_IN_BLUE), *d)).collect();
    by_white.sort_by(|a, b| a.0.total_cmp(&b.0));
    let keep = (used.len() / WHITE_SHARE).max(WHITE_MIN).min(used.len());
    let white = [0, 1, 2].map(|c| {
        let mut v: Vec<f32> = by_white[..keep].iter().map(|p| p.1[c]).collect();
        median(&mut v)
    });

    // Votes: each pixel goes to its band by green, and to a cell by its red
    // and blue less its green.
    let mut grids: Vec<Vec<f32>> = vec![Vec::new(); BAND_END];
    let mut counts = [0usize; BAND_END];
    for d in &used {
        let Some(band) = band_of(d[1]) else { continue };
        let (Some(i), Some(j)) = (cell(f64::from(d[0] - d[1])), cell(f64::from(d[2] - d[1]))) else { continue };
        if grids[band].is_empty() {
            grids[band] = vec![0.0; NC * NC];
        }
        grids[band][i * NC + j] += 1.0;
        counts[band] += 1;
    }
    // A band counts only with enough pixels, scaled to the pixels used.
    let threshold = BAND_PIXELS * used.len() as f64 / BAND_REFERENCE;
    let mut votes = Vec::new();
    for band in BAND_FIRST..BAND_END {
        if counts[band] as f64 > threshold {
            let n = counts[band] as f32;
            let normalised: Vec<f32> = grids[band].iter().map(|v| v / n).collect();
            votes.push(BandVotes { band, cells: blur(&normalised) });
        }
    }

    let black = film_colour::measure_black(&avg, region);
    Some(SlideModes { votes, white, black })
}

/// Fit the film's curve to the slides' votes. Slides without votes are left out.
pub fn fit_modes(slides: &[SlideModes]) -> ModeFit {
    let voting: Vec<&SlideModes> = slides.iter().filter(|m| !m.votes.is_empty()).collect();
    let p = fit_shares(&voting);
    let blacks: Vec<[f32; 3]> = voting.iter().filter_map(|m| m.black).collect();
    let candidate = curve_of(&p, film_colour::combine_black(&blacks));

    let whites_curve = whites_error(&voting, |d| candidate.inverse(d));
    let whites_built_in = whites_error(&voting, |d| d / BUILT_IN_BLUE);
    let halves = if voting.len() < SURE_SLIDES / 2 {
        f32::NAN
    } else {
        let even: Vec<&SlideModes> = voting.iter().step_by(2).copied().collect();
        let odd: Vec<&SlideModes> = voting.iter().skip(1).step_by(2).copied().collect();
        let (pe, po) = (fit_shares(&even), fit_shares(&odd));
        (curve_of(&pe, None).density(1.6) - curve_of(&po, None).density(1.6)).abs()
    };

    let flat = (0..=120).all(|k| {
        let u = 0.4 + 0.01 * k as f32;
        (candidate.blue[0] + candidate.blue[1] * u - BUILT_IN_BLUE).abs() < 0.02
    });
    let n = voting.len();
    let verdict = if n < MIN_SLIDES {
        ModeVerdict::TooFew
    } else if whites_curve > 0.05 || whites_curve > 1.25 * whites_built_in + 0.005 {
        ModeVerdict::WhitesDisagree
    } else if !candidate.is_valid() || flat {
        ModeVerdict::BuiltInFits
    } else if n < SURE_SLIDES || halves > 0.16 {
        ModeVerdict::Unsure
    } else {
        ModeVerdict::Good
    };

    let shares = [p[0], p[1], p[2], p[3]].map(|v| v as f32);
    let use_curve = matches!(verdict, ModeVerdict::Good | ModeVerdict::Unsure);
    let density = if use_curve { [(shares[2] + shares[3]) / 2.0, 1.0, candidate.density(1.0)] } else { BUILT_IN };
    ModeFit { density, curve: use_curve.then_some(candidate), slides: n, whites_curve, whites_built_in, halves, verdict, shares }
}

/// Box-average the proxy's transmission by `f` in each direction, whole boxes only.
fn box_average(proxy: &Proxy, f: usize, bw: usize, bh: usize) -> Vec<f32> {
    let mut out = vec![0f32; bw * bh * 3];
    let n = (f * f) as f32;
    for by in 0..bh {
        for bx in 0..bw {
            let mut acc = [0f32; 3];
            for y in by * f..by * f + f {
                for x in bx * f..bx * f + f {
                    let i = (y * proxy.width + x) * 3;
                    for c in 0..3 {
                        acc[c] += proxy.pixels[i + c];
                    }
                }
            }
            for c in 0..3 {
                out[(by * bw + bx) * 3 + c] = acc[c] / n;
            }
        }
    }
    out
}

fn band_of(green: f32) -> Option<usize> {
    let b = (f64::from(green) / BAND).floor();
    (b >= BAND_FIRST as f64 && b < BAND_END as f64).then_some(b as usize)
}

/// The vote-map index of a red-minus-green or blue-minus-green density.
fn cell(v: f64) -> Option<usize> {
    let i = ((v - LO) / CELL).floor();
    (i >= 0.0 && i < NC as f64).then_some(i as usize)
}

/// The triangle blur the prototype uses: [1, 2, 3, 2, 1] / 9 along blue, then
/// along red, with cells near the edge left at zero.
fn blur(m: &[f32]) -> Vec<f32> {
    const K: [f32; 5] = [1.0 / 9.0, 2.0 / 9.0, 3.0 / 9.0, 2.0 / 9.0, 1.0 / 9.0];
    let mut t = vec![0f32; NC * NC];
    for j in 2..NC - 2 {
        for i in 0..NC {
            t[i * NC + j] = (0..5).map(|z| K[z] * m[i * NC + j + z - 2]).sum();
        }
    }
    let mut o = vec![0f32; NC * NC];
    for i in 2..NC - 2 {
        for j in 0..NC {
            o[i * NC + j] = (0..5).map(|z| K[z] * t[(i + z - 2) * NC + j]).sum();
        }
    }
    o
}

/// Shares `[blue at 0.4, blue at 1.6, red at 0.4, red at 1.6]`.
fn fit_shares(slides: &[&SlideModes]) -> [f64; 4] {
    let mut top = (f64::NEG_INFINITY, [0.0f64; 4]);
    for b1 in axis(0.58, 0.82) {
        for b2 in axis(0.58, 1.0) {
            for r1 in axis(0.80, 0.96) {
                for r2 in axis(0.76, 0.96) {
                    let q = [b1, b2, r1, r2];
                    let v = score(&q, slides);
                    if v > top.0 {
                        top = (v, q);
                    }
                }
            }
        }
    }
    let mut step = 0.02;
    while step > 0.001 {
        let mut moved = false;
        for k in 0..4 {
            for s in [-step, step] {
                let mut q = top.1;
                q[k] += s;
                let v = score(&q, slides);
                if v > top.0 {
                    top = (v, q);
                    moved = true;
                }
            }
        }
        if !moved {
            step /= 2.0;
        }
    }
    top.1
}

/// The grid of one parameter: from `start` up to `end` in steps of 0.04.
fn axis(start: f64, end: f64) -> impl Iterator<Item = f64> {
    let n = ((end - start) / 0.04 + 1e-9).floor() as usize;
    (0..=n).map(move |k| start + 0.04 * k as f64)
}

/// A share at `u`: linear from `p[k]` at 0.4 to `p[k + 1]` at 1.6.
fn share(p: &[f64; 4], k: usize, u: f64) -> f64 {
    p[k] + (p[k + 1] - p[k]) * (u - 0.4) / 1.2
}

/// Per slide, the mean over its bands of the square root of the vote at the
/// curve; summed over slides.
fn score(p: &[f64; 4], slides: &[&SlideModes]) -> f64 {
    let mut s = 0.0;
    for m in slides {
        let n = m.votes.len() as f64;
        for bv in &m.votes {
            let u = (bv.band as f64 + 0.5) * BAND;
            let r = share(p, 2, u) * u - u;
            let b = share(p, 0, u) * u - u;
            if let (Some(i), Some(j)) = (cell(r), cell(b)) {
                s += f64::from(bv.cells[i * NC + j]).sqrt() / n;
            }
        }
    }
    s
}

/// The curve with blue shares `p[0]` at 0.4 and `p[1]` at 1.6. The black is
/// used when the curve is valid with it.
fn curve_of(p: &[f64; 4], black: Option<[f32; 3]>) -> FilmCurve {
    let b = (p[1] - p[0]) / 1.2;
    let a = p[0] - 0.4 * b;
    let mut c = FilmCurve { blue: [a as f32, b as f32], top: CURVE_TOP, black };
    if !c.is_valid() {
        c.black = None;
    }
    c
}

/// RMS over the slides of the whites' blue miss in darkness, each capped.
fn whites_error(slides: &[&SlideModes], inverse: impl Fn(f32) -> f32) -> f32 {
    if slides.is_empty() {
        return f32::NAN;
    }
    let total: f64 = slides
        .iter()
        .map(|m| {
            let [_, g, blue] = m.white;
            let e = f64::from(inverse(blue) - g).abs();
            let e = if e.is_finite() { e.min(WHITE_CAP) } else { WHITE_CAP };
            e * e
        })
        .sum();
    (total / slides.len() as f64).sqrt() as f32
}

/// The median; the mean of the two middle values when there are two.
fn median(v: &mut [f32]) -> f32 {
    v.sort_by(f32::total_cmp);
    let n = v.len();
    if n % 2 == 1 { v[n / 2] } else { (v[n / 2 - 1] + v[n / 2]) / 2.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The roll's true blue share: `0.62 + 0.06 u`. Red is 0.9 throughout.
    fn true_blue(u: f32) -> f32 {
        0.62 + 0.06 * u
    }

    /// Transmission of the given densities.
    fn trans(d: [f32; 3]) -> [f32; 3] {
        d.map(|v| 10f32.powf(-v))
    }

    /// A 120 by 120 proxy whose pixel at `(x, y)` has the densities `f(x, y)`.
    fn scene(w: usize, h: usize, f: impl Fn(usize, usize) -> [f32; 3]) -> Proxy {
        let mut px = Vec::with_capacity(w * h * 3);
        for y in 0..h {
            for x in 0..w {
                px.extend_from_slice(&trans(f(x, y)));
            }
        }
        Proxy::new(w, h, 1, px)
    }

    /// A neutral of green density `g` on the curve given by `blue_share`.
    fn grey(g: f32, blue_share: impl Fn(f32) -> f32) -> [f32; 3] {
        [0.9 * g, g, blue_share(g) * g]
    }

    /// A slide of a roll on the true curve: greys in a bottom strip, running
    /// from green density 0.2 to 1.8 across, and a coloured patch that moves
    /// with `seed`.
    fn roll_slide(seed: usize) -> Proxy {
        let (px0, py0) = (10 + (seed * 17) % 60, 10 + (seed * 29) % 50);
        scene(120, 120, |x, y| {
            if (px0..px0 + 10).contains(&x) && (py0..py0 + 10).contains(&y) {
                return [1.2 - 0.05 * (seed % 4) as f32, 0.9, 0.3 + 0.08 * (seed % 5) as f32];
            }
            let g = 0.2 + 1.6 * x as f32 / 119.0;
            grey(g, true_blue)
        })
    }

    fn roll(n: usize) -> Vec<SlideModes> {
        (0..n).map(|s| slide_modes(&roll_slide(s), None).expect("measured")).collect()
    }

    /// A roll where a blue sky (blue share 0.58, inside the search grid) fills
    /// the top 85 % of every slide at green 0.9 to 1.8. The bottom strip holds
    /// neutrals at green 0.45 to 0.85 that are neutral under the built-in
    /// shares, so they are the whites and confirm the built-in correction.
    fn sky_roll_slide(seed: usize) -> Proxy {
        let sky = 0.58 + 0.01 * (seed % 3) as f32;
        scene(120, 120, |x, y| if y < 102 { grey(0.9 + 0.9 * x as f32 / 119.0, |_| sky) } else { grey(0.45 + 0.4 * x as f32 / 119.0, |_| BUILT_IN_BLUE) })
    }

    /// Slides on the built-in shares only, with a patch per slide.
    fn built_in_roll_slide(seed: usize) -> Proxy {
        let (px0, py0) = (10 + (seed * 13) % 60, 10 + (seed * 7) % 50);
        scene(120, 120, |x, y| {
            if (px0..px0 + 10).contains(&x) && (py0..py0 + 10).contains(&y) {
                return [0.5, 0.9, 0.35];
            }
            grey(0.2 + 1.6 * x as f32 / 119.0, |_| BUILT_IN_BLUE)
        })
    }

    #[test]
    fn a_roll_of_twelve_on_one_curve_is_good_and_finds_it() {
        let fit = fit_modes(&roll(12));
        let curve = fit.curve.expect("a curve");
        assert_eq!(fit.verdict, ModeVerdict::Good, "{fit:?}");
        assert!((curve.blue[0] - 0.62).abs() < 0.03, "a {}", curve.blue[0]);
        assert!((curve.blue[1] - 0.06).abs() < 0.03, "b {}", curve.blue[1]);
        assert_eq!(fit.slides, 12);
    }

    #[test]
    fn six_slides_on_the_same_curve_are_unsure() {
        let fit = fit_modes(&roll(6));
        assert_eq!(fit.verdict, ModeVerdict::Unsure, "{fit:?}");
        assert!(fit.curve.is_some());
    }

    #[test]
    fn four_slides_are_too_few() {
        let fit = fit_modes(&roll(4));
        assert_eq!(fit.verdict, ModeVerdict::TooFew);
        assert!(fit.curve.is_none());
        assert_eq!(fit.density, BUILT_IN);
    }

    #[test]
    fn a_blue_sky_that_fills_the_slides_does_not_override_the_whites() {
        let slides: Vec<SlideModes> = (0..12).map(|s| slide_modes(&sky_roll_slide(s), None).expect("measured")).collect();
        let fit = fit_modes(&slides);
        assert_eq!(fit.verdict, ModeVerdict::WhitesDisagree, "{fit:?}");
        assert!(fit.curve.is_none());
        assert_eq!(fit.density, BUILT_IN);
    }

    #[test]
    fn built_in_shares_give_built_in_fits() {
        let slides: Vec<SlideModes> = (0..12).map(|s| slide_modes(&built_in_roll_slide(s), None).expect("measured")).collect();
        let fit = fit_modes(&slides);
        assert_eq!(fit.verdict, ModeVerdict::BuiltInFits, "{fit:?}");
        assert!(fit.curve.is_none());
        assert_eq!(fit.density, BUILT_IN);
    }

    #[test]
    fn slide_order_does_not_change_the_curve() {
        let mut slides = roll(12);
        let forward = fit_modes(&slides).curve.expect("curve");
        slides.reverse();
        let backward = fit_modes(&slides).curve.expect("curve");
        assert!((forward.blue[0] - backward.blue[0]).abs() < 1e-3);
        assert!((forward.blue[1] - backward.blue[1]).abs() < 1e-3);
    }

    #[test]
    fn a_slide_with_more_pixels_votes_the_same_as_one_with_fewer() {
        let p = roll_slide(3);
        let small = slide_modes(&p, None).expect("measured");
        let big = scene(240, 240, |x, y| {
            let i = ((y / 2) * 120 + x / 2) * 3;
            let t = [p.pixels[i], p.pixels[i + 1], p.pixels[i + 2]];
            t.map(|v| -v.log10())
        });
        let big = slide_modes(&big, None).expect("measured");
        assert_eq!(small.votes.len(), big.votes.len());
        for (a, b) in small.votes.iter().zip(&big.votes) {
            assert_eq!(a.band, b.band);
            for (x, y) in a.cells.iter().zip(&b.cells) {
                assert!((x - y).abs() < 1e-5);
            }
        }
    }

    #[test]
    fn a_thin_holder_edge_does_not_vote() {
        let p = roll_slide(5);
        let plain = slide_modes(&p, None).expect("measured");
        let edged = scene(120, 120, |x, y| {
            if x < 3 || y < 3 || x >= 117 || y >= 117 {
                return [0.3, 1.6, 0.2];
            }
            let i = (y * 120 + x) * 3;
            [p.pixels[i], p.pixels[i + 1], p.pixels[i + 2]].map(|v| -v.log10())
        });
        let edged = slide_modes(&edged, None).expect("measured");
        assert_eq!(plain.votes, edged.votes);
    }

    #[test]
    fn a_roll_of_thirty_six_is_fitted_in_under_two_seconds() {
        let slides = roll(36);
        let start = std::time::Instant::now();
        let fit = fit_modes(&slides);
        let took = start.elapsed();
        assert_eq!(fit.verdict, ModeVerdict::Good);
        assert!(took.as_secs_f64() < 2.0, "took {took:?}");
        eprintln!("fit_modes, 36 slides: {took:?}");
    }

    #[test]
    fn an_all_black_or_tiny_proxy_is_none() {
        let black = Proxy::new(120, 120, 1, vec![0.0; 120 * 120 * 3]);
        assert!(slide_modes(&black, None).is_none());
        let tiny = Proxy::new(2, 2, 1, vec![0.5; 12]);
        assert!(slide_modes(&tiny, None).is_none());
        let empty = Proxy::new(0, 0, 1, Vec::new());
        assert!(slide_modes(&empty, None).is_none());
    }
}
