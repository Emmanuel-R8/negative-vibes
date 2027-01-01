//! The colour a film gives its slides, measured from the slides themselves.
//!
//! [`measure_slide`] reads one slide's red and blue density as shares of its
//! green. [`combine`] takes the median over a group of slides, which is the
//! film's colour for a roll, and names the slides that disagree with it.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{Proxy, conversion};

/// The shares used until a roll has its own.
pub const BUILT_IN: [f32; 3] = conversion::KODACHROME_DENSITY;

/// Fewest slides [`combine`] answers for.
pub const MIN_SLIDES: usize = 3;
/// Slides from which [`combine`] is sure. Measured on eight Kodachromes: with
/// 5 of them blue stayed within 0.675 to 0.698, with 4 within 0.638 to 0.702,
/// and a single slide ranged from 0.586 to 0.863.
pub const SURE_SLIDES: usize = 5;

/// A channel must be above this to be measured: a clipped black is no density.
const USABLE_LOW: f32 = 0.0005;
/// ... and below this: a clipped white is no density either.
const USABLE_HIGH: f32 = 0.97;
/// Fewer usable pixels than this and the slide is not measured.
const MIN_USABLE: usize = 4000;
/// The fewest pixels kept, whatever the picture size.
const KEEP_MIN: usize = 40;

/// One slide's colour: red and blue density as shares of green, and the proxy
/// pixels they came from.
#[derive(Debug, Clone, PartialEq)]
pub struct SlideColour {
    pub red: f32,
    pub blue: f32,
    /// `(x, y)` of each proxy pixel kept.
    pub mask: Vec<[u32; 2]>,
}

/// A group's colour: `[red, 1, blue]` densities, the slides that disagree with
/// it (by index into the input), and whether there were enough to be sure.
#[derive(Debug, Clone, PartialEq)]
pub struct GroupColour {
    pub density: [f32; 3],
    pub outliers: Vec<usize>,
    pub sure: bool,
}

/// Measure one slide from its raw proxy pixels, inside the picture (or its
/// `region`).
///
/// The brightest things in a photograph are more often white than its average
/// is, and white is what shows the film's colour, so the kept pixels are the
/// brightest by their weakest channel. Ranking by brightness alone let blue
/// sky and saturated colours in. Ranking by the weakest channel keeps those
/// out: a saturated blue has a low red and green. Measured on eight slides the
/// group gives 0.875 and 0.697 against 0.888 and 0.687 from white objects
/// picked by hand; every pixel gives 0.808 and 0.726.
pub fn measure_slide(proxy: &Proxy, region: Option<[f32; 4]>) -> Option<SlideColour> {
    let (w, h) = (proxy.width, proxy.height);
    if proxy.pixels.len() != w * h * 3 {
        return None;
    }
    let (x0, x1, y0, y1) = conversion::interior(w, h, region.or(Some([0.0, 0.0, 1.0, 1.0])));

    // (weakest channel, pixel index, [r, g, b]) of every usable pixel.
    let mut usable: Vec<(f32, usize, [f32; 3])> = Vec::new();
    for y in y0..y1 {
        for x in x0..x1 {
            let i = y * w + x;
            let px = [proxy.pixels[i * 3], proxy.pixels[i * 3 + 1], proxy.pixels[i * 3 + 2]];
            if px.iter().all(|&v| v > USABLE_LOW && v < USABLE_HIGH) {
                usable.push((px[0].min(px[1]).min(px[2]), i, px));
            }
        }
    }
    if usable.len() < MIN_USABLE {
        return None;
    }

    // Brightest weakest channel first. Ties go to the earlier pixel, so the
    // answer does not depend on how the sort happens to order equal values.
    usable.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    let keep = (usable.len() / 1000).max(KEEP_MIN);
    let kept = &usable[..keep];

    let mut red: Vec<f32> = kept.iter().map(|(_, _, p)| p[0].ln() / p[1].ln()).collect();
    let mut blue: Vec<f32> = kept.iter().map(|(_, _, p)| p[2].ln() / p[1].ln()).collect();
    Some(SlideColour { red: median(&mut red), blue: median(&mut blue), mask: kept.iter().map(|&(_, i, _)| [(i % w) as u32, (i / w) as u32]).collect() })
}

/// One in this many of a slide's pixels, the densest in green, is taken as its black.
const BLACK_SHARE: usize = 100;
/// A black must be at least this dense in green; a lighter patch is not one.
const BLACK_MIN_GREEN: f32 = 2.3;

/// The film's black from one slide: the median `[red, green, blue]` density
/// of the densest 1% of the picture's usable pixels, the same interior and
/// clipping as [`measure_slide`]. `None` when the black is too light.
pub fn measure_black(proxy: &Proxy, region: Option<[f32; 4]>) -> Option<[f32; 3]> {
    densest(proxy, region).filter(|k| k[1] >= BLACK_MIN_GREEN)
}

/// [`measure_black`], however light it is.
pub fn densest(proxy: &Proxy, region: Option<[f32; 4]>) -> Option<[f32; 3]> {
    let (w, h) = (proxy.width, proxy.height);
    if proxy.pixels.len() != w * h * 3 {
        return None;
    }
    let (x0, x1, y0, y1) = conversion::interior(w, h, region.or(Some([0.0, 0.0, 1.0, 1.0])));

    // (green density, [red, green, blue] densities) of every usable pixel.
    let mut usable: Vec<(f32, [f32; 3])> = Vec::new();
    for y in y0..y1 {
        for x in x0..x1 {
            let i = y * w + x;
            let px = [proxy.pixels[i * 3], proxy.pixels[i * 3 + 1], proxy.pixels[i * 3 + 2]];
            if px.iter().all(|&v| v > USABLE_LOW && v < USABLE_HIGH) {
                let d = px.map(|v| -v.log10());
                usable.push((d[1], d));
            }
        }
    }
    if usable.len() < MIN_USABLE {
        return None;
    }

    // Densest green first; the sort is stable, so equal values keep their order.
    usable.sort_by(|a, b| b.0.total_cmp(&a.0));
    let keep = (usable.len() / BLACK_SHARE).max(KEEP_MIN);
    let kept = &usable[..keep];
    Some(std::array::from_fn(|c| {
        let mut v: Vec<f32> = kept.iter().map(|(_, d)| d[c]).collect();
        median(&mut v)
    }))
}

/// The film's black from several slides: the per-channel median. `None` for
/// fewer than two, or when a density is not finite.
pub fn combine_black(blacks: &[[f32; 3]]) -> Option<[f32; 3]> {
    if blacks.len() < 2 || blacks.iter().any(|b| !b.iter().all(|v| v.is_finite())) {
        return None;
    }
    Some(std::array::from_fn(|c| {
        let mut v: Vec<f32> = blacks.iter().map(|b| b[c]).collect();
        median(&mut v)
    }))
}

/// The colour of a group of slides from one film: the median of their red and
/// blue, green fixed at 1. `None` for fewer than [`MIN_SLIDES`], when a share
/// is not finite, or when one is outside 0.4 to 1.6 (not a film's colour).
pub fn combine(slides: &[SlideColour]) -> Option<GroupColour> {
    if slides.len() < MIN_SLIDES || slides.iter().any(|s| !s.red.is_finite() || !s.blue.is_finite()) {
        return None;
    }
    let mut red: Vec<f32> = slides.iter().map(|s| s.red).collect();
    let mut blue: Vec<f32> = slides.iter().map(|s| s.blue).collect();
    let (r, b) = (median(&mut red), median(&mut blue));
    let density = [r, 1.0, b];
    if !density.iter().all(|v| v.is_finite() && (0.4..=1.6).contains(v)) {
        return None;
    }

    // A slide is an outlier when it is further from the median than the
    // usual spread, with a floor so a tight group is not split by noise.
    let mut dev_r: Vec<f32> = slides.iter().map(|s| (s.red - r).abs()).collect();
    let mut dev_b: Vec<f32> = slides.iter().map(|s| (s.blue - b).abs()).collect();
    let limit_r = (3.0 * median(&mut dev_r)).max(0.05);
    let limit_b = (3.0 * median(&mut dev_b)).max(0.05);
    let outliers = slides.iter().enumerate().filter(|(_, s)| (s.red - r).abs() > limit_r || (s.blue - b).abs() > limit_b).map(|(i, _)| i).collect();

    Some(GroupColour { density, outliers, sure: slides.len() >= SURE_SLIDES })
}

/// A Kodachrome's blue density as a curve of `u`, the green density that a
/// neutral of that brightness has: `a u + b u²` up to `top`, then a straight
/// line with the slope it has there. Blue's share of green is then `a + b u`,
/// so a share that grows with density (dark slides stay yellow under one
/// share) is a curve with `b > 0`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FilmCurve {
    /// `[a, b]`.
    pub blue: [f32; 2],
    /// The largest `u` the fit saw; above it the curve is straight.
    pub top: f32,
    /// Density of the film's own black, `[red, green, blue]`. Above `top` no
    /// grey was measured, and going on at the curve's slope turned shadows
    /// violet: the film's black stops short of it. With a black, red and blue
    /// run straight from `top` to it instead.
    #[serde(default)]
    pub black: Option<[f32; 3]>,
}

impl FilmCurve {
    /// What settings store for "no curve", so that going back from one is an
    /// edit they can record. Not valid, so it renders as none.
    pub fn none() -> Self {
        Self { blue: [0.0, 0.0], top: 0.0, black: None }
    }

    /// Finite, with `a` and `top` in the range a film allows and a slope at
    /// `top` of at least 0.2. With `a` at least 0.3 and that slope, the curve
    /// rises everywhere, so it has an inverse.
    pub fn is_valid(&self) -> bool {
        let [a, b] = self.blue;
        let slope = a + 2.0 * b * self.top;
        [a, b, self.top].iter().all(|v| v.is_finite())
            && (0.3..=1.6).contains(&a)
            && (0.3..=4.0).contains(&self.top)
            && slope >= 0.2
            && self.black.is_none_or(|k| k.iter().all(|v| v.is_finite()) && k[1] >= self.top + 0.2 && self.slope_above() >= 0.2)
    }

    /// Blue density for green-equivalent density `u`. Below zero it is `a u`,
    /// the same line [`FilmCurve::inverse`] uses there.
    pub fn density(&self, u: f32) -> f32 {
        curve_density(self.blue.map(f64::from), f64::from(self.top), self.slope_above(), f64::from(u)) as f32
    }

    /// Blue's slope above `top`: to the film's black, or the curve's own.
    fn slope_above(&self) -> f64 {
        let (blue, top) = (self.blue.map(f64::from), f64::from(self.top));
        match self.black {
            Some(k) => (f64::from(k[2]) - curve_density(blue, top, 0.0, top)) / (f64::from(k[1]) - top),
            None => own_slope(blue, top),
        }
    }

    /// The `u` whose red density is `d`, for a film with this red `share`:
    /// `d / share` up to `top`, then straight to the film's black, if it has one.
    pub fn red_inverse(&self, share: f32, d: f32) -> f32 {
        let at_top = share * self.top;
        match self.black {
            Some(k) if d > at_top && k[0] - at_top >= 0.2 * (k[1] - self.top) => self.top + (d - at_top) * (k[1] - self.top) / (k[0] - at_top),
            _ => d / share,
        }
    }

    /// The `u` whose blue density is `d`: the exact inverse of
    /// [`FilmCurve::density`]. At or below zero it is `d / a`.
    pub fn inverse(&self, d: f32) -> f32 {
        curve_inverse(self.blue.map(f64::from), f64::from(self.top), self.slope_above(), f64::from(d)) as f32
    }
}

/// The curve in double precision, so the fit's iterations do not lose digits.
/// `above` is its slope past `top`.
fn curve_density(blue: [f64; 2], top: f64, above: f64, u: f64) -> f64 {
    let [a, b] = blue;
    if u <= 0.0 {
        a * u
    } else if u <= top {
        a * u + b * u * u
    } else {
        a * top + b * top * top + above * (u - top)
    }
}

/// The curve's slope at `top`, which it keeps above when no black is known.
fn own_slope([a, b]: [f64; 2], top: f64) -> f64 {
    a + 2.0 * b * top
}

fn curve_inverse(blue: [f64; 2], top: f64, above: f64, d: f64) -> f64 {
    let [a, b] = blue;
    if d <= 0.0 {
        return d / a;
    }
    let at_top = curve_density(blue, top, above, top);
    if d > at_top {
        return top + (d - at_top) / above;
    }
    // The root of b u² + a u = d that stays finite as b goes to zero.
    2.0 * d / (a + (a * a + 4.0 * b * d).max(0.0).sqrt())
}

/// One measured spot: a patch of a slide and its `[red, green, blue]` density.
/// `object` 0 is a grey; the same number above 0 is the same coloured object
/// seen in several slides.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spot {
    pub slide: usize,
    pub object: usize,
    pub density: [f32; 3],
}

/// The film's colour as the spots fit it.
#[derive(Debug, Clone, PartialEq)]
pub struct FilmFit {
    /// `[red, 1, blue]` shares for the film: the curve's blue density at green
    /// density 1 when the curve is advised.
    pub density: [f32; 3],
    /// Only with [`Advice::Curve`].
    pub curve: Option<FilmCurve>,
    pub error: FitErrors,
    /// Per held-out slide, in slide order.
    pub slides: Vec<SlideError>,
    pub advice: Advice,
}

/// Held-out errors in `u`: the rms over every held-out spot. NaN where the
/// fit was not computed; `curve` is `None` when any leave-one-out curve fit
/// could not be determined or is not valid.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FitErrors {
    pub built_in: f32,
    pub one_value: f32,
    pub curve: Option<f32>,
    pub red_one_value: f32,
}

/// One held-out slide's blue errors. NaN for `one_value` when that fit could
/// not be determined; `curve` is `None` likewise.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlideError {
    pub slide: usize,
    pub one_value: f32,
    pub curve: Option<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Advice {
    Curve,
    OneValue,
    NotEnough,
}

/// Fewest green densities spanning this much before a curve is advised.
const MIN_SPAN: f64 = 0.3;
/// ... and reaching this far up.
const MIN_TOP: f64 = 1.2;
/// The curve must beat one share by this factor on held-out spots.
const CURVE_GAIN: f32 = 0.7;
/// Smallest normalised determinant of the fit's normal matrix: below it the
/// parameters are not separated by the spots.
const MIN_DET: f64 = 1e-9;

/// A spot the fit uses, in double precision.
#[derive(Debug, Clone, Copy)]
struct Obs {
    slide: usize,
    object: usize,
    g: f64,
    dr: f64,
    db: f64,
}

/// The parameters a fit may free.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Shape {
    /// The built-in shares; only the object offsets are fitted.
    BuiltIn,
    /// One share per channel.
    OneValue,
    /// One red share and the blue curve.
    Curve,
}

/// How blue's density becomes `u`.
#[derive(Debug, Clone, Copy)]
enum Blue {
    /// `1 / share`: `u = share⁻¹ d`.
    Share(f64),
    Curve {
        a: f64,
        b: f64,
    },
}

/// A fitted model: how each channel's density becomes `u`, and each object's
/// offsets in `u` from the green density, as the fit has them.
#[derive(Debug, Clone)]
struct Model {
    /// `1 / red share`.
    red_x: f64,
    blue: Blue,
    top: f64,
    offsets: BTreeMap<usize, [f64; 2]>,
}

impl Model {
    fn from_params(shape: Shape, t: &[f64], top: f64) -> Model {
        let (red_x, blue) = match shape {
            Shape::BuiltIn => (1.0 / f64::from(BUILT_IN[0]), Blue::Share(1.0 / f64::from(BUILT_IN[2]))),
            Shape::OneValue => (t[0], Blue::Share(t[1])),
            Shape::Curve => (t[0], Blue::Curve { a: t[1], b: t[2] }),
        };
        Model { red_x, blue, top, offsets: BTreeMap::new() }
    }

    fn u_red(&self, dr: f64) -> f64 {
        dr * self.red_x
    }

    fn u_blue(&self, db: f64) -> f64 {
        match self.blue {
            Blue::Share(x) => db * x,
            Blue::Curve { a, b } => curve_inverse([a, b], self.top, own_slope([a, b], self.top), db),
        }
    }

    fn red_share(&self) -> f64 {
        1.0 / self.red_x
    }

    /// Blue's density at green density 1.
    fn blue_at_one(&self) -> f64 {
        match self.blue {
            Blue::Share(x) => 1.0 / x,
            Blue::Curve { a, b } => curve_density([a, b], self.top, own_slope([a, b], self.top), 1.0),
        }
    }

    /// The fitted curve, if it is a valid one.
    fn film_curve(&self) -> Option<FilmCurve> {
        let Blue::Curve { a, b } = self.blue else { return None };
        let c = FilmCurve { blue: [a as f32, b as f32], top: self.top as f32, black: None };
        c.is_valid().then_some(c)
    }
}

/// The spots that carry information, in double precision. A spot without
/// finite densities or without green is dropped, and an object seen in one
/// slide only is dropped: it cannot tell the shares apart.
fn informative(spots: &[Spot]) -> Vec<Obs> {
    let usable = |s: &&Spot| s.density.iter().all(|v| v.is_finite()) && s.density[1] > 0.0;
    let mut slides_of: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
    for s in spots.iter().filter(usable).filter(|s| s.object > 0) {
        slides_of.entry(s.object).or_default().insert(s.slide);
    }
    spots
        .iter()
        .filter(usable)
        .filter(|s| s.object == 0 || slides_of.get(&s.object).is_some_and(|set| set.len() >= 2))
        .map(|s| Obs { slide: s.slide, object: s.object, g: f64::from(s.density[1]), dr: f64::from(s.density[0]), db: f64::from(s.density[2]) })
        .collect()
}

fn top_of(obs: &[Obs]) -> f64 {
    obs.iter().map(|o| o.g).fold(0.0, f64::max)
}

/// The residuals of `obs` under `m`: every spot's red, then every spot's blue,
/// each the corrected density less the green. Each object's mean is taken out
/// of its own spots, since its offsets are fitted, not given.
fn fit_residuals(obs: &[Obs], m: &Model) -> Vec<f64> {
    let n = obs.len();
    let mut r = Vec::with_capacity(2 * n);
    r.extend(obs.iter().map(|o| m.u_red(o.dr) - o.g));
    r.extend(obs.iter().map(|o| m.u_blue(o.db) - o.g));
    for block in [0..n, n..2 * n] {
        centre(&mut r[block], obs);
    }
    r
}

fn centre(v: &mut [f64], obs: &[Obs]) {
    let mut sums: BTreeMap<usize, (f64, usize)> = BTreeMap::new();
    for (x, o) in v.iter().zip(obs).filter(|(_, o)| o.object > 0) {
        let e = sums.entry(o.object).or_insert((0.0, 0));
        e.0 += *x;
        e.1 += 1;
    }
    for (x, o) in v.iter_mut().zip(obs).filter(|(_, o)| o.object > 0) {
        if let Some(&(s, c)) = sums.get(&o.object) {
            *x -= s / c as f64;
        }
    }
}

/// Each object's mean offset in `u`, red and blue, under `m`.
fn offsets(obs: &[Obs], m: &Model) -> BTreeMap<usize, [f64; 2]> {
    let mut sums: BTreeMap<usize, ([f64; 2], usize)> = BTreeMap::new();
    for o in obs.iter().filter(|o| o.object > 0) {
        let e = sums.entry(o.object).or_insert(([0.0; 2], 0));
        e.0[0] += m.u_red(o.dr) - o.g;
        e.0[1] += m.u_blue(o.db) - o.g;
        e.1 += 1;
    }
    sums.into_iter().map(|(k, (s, c))| (k, [s[0] / c as f64, s[1] / c as f64])).collect()
}

/// A held-out spot's `[red, blue]` error under a model fitted on other slides,
/// with its object's offset from those slides. `None` when they lack the object.
fn held_out(m: &Model, o: &Obs) -> Option<[f64; 2]> {
    let off = if o.object == 0 { [0.0, 0.0] } else { *m.offsets.get(&o.object)? };
    Some([m.u_red(o.dr) - o.g - off[0], m.u_blue(o.db) - o.g - off[1]])
}

/// Fit `shape` to `obs`, with the curve's top at `top`. `None` when the
/// parameters cannot be determined or give no usable shares.
fn solve(obs: &[Obs], shape: Shape, top: f64) -> Option<Model> {
    let start = match shape {
        Shape::BuiltIn => Vec::new(),
        Shape::OneValue => vec![1.0 / f64::from(BUILT_IN[0]), 1.0 / f64::from(BUILT_IN[2])],
        // Blue starts on the built-in share, as a straight line.
        Shape::Curve => vec![1.0 / f64::from(BUILT_IN[0]), f64::from(BUILT_IN[2]), 0.0],
    };
    let t = if start.is_empty() { start } else { gauss_newton(obs, shape, start, top)? };
    let mut m = Model::from_params(shape, &t, top);
    if !(m.red_x.is_finite() && m.red_x > 0.0) {
        return None;
    }
    if let Blue::Share(x) = m.blue
        && !(x.is_finite() && x > 0.0)
    {
        return None;
    }
    m.offsets = offsets(obs, &m);
    Some(m)
}

/// Levenberg-Marquardt on the centred residuals, from `t`, with a numerical
/// Jacobian. Deterministic: one start, no random restarts. `None` when the
/// residuals do not settle or the parameters are not separated by the spots.
fn gauss_newton(obs: &[Obs], shape: Shape, mut t: Vec<f64>, top: f64) -> Option<Vec<f64>> {
    let cost = |t: &[f64]| -> f64 { fit_residuals(obs, &Model::from_params(shape, t, top)).iter().map(|r| r * r).sum() };
    let mut c = cost(&t);
    if !c.is_finite() {
        return None;
    }
    let mut lambda = 1e-3;
    for _ in 0..200 {
        let jac = jacobian(obs, shape, top, &t)?;
        let r = fit_residuals(obs, &Model::from_params(shape, &t, top));
        let n = t.len();
        let jtj: Vec<Vec<f64>> = (0..n).map(|p| (0..n).map(|q| dot(&jac[p], &jac[q])).collect()).collect();
        let jtr: Vec<f64> = (0..n).map(|p| -dot(&jac[p], &r)).collect();
        let mut step = None;
        while lambda < 1e12 {
            let mut sys = jtj.clone();
            for p in 0..n {
                sys[p][p] += lambda * jtj[p][p].max(1e-30);
            }
            if let Some(d) = solve_linear(sys, jtr.clone()) {
                let trial: Vec<f64> = t.iter().zip(&d).map(|(a, b)| a + b).collect();
                let ct = cost(&trial);
                if ct < c {
                    step = Some((trial, ct, d));
                    break;
                }
            }
            lambda *= 3.0;
        }
        let Some((trial, ct, d)) = step else { break };
        let size = d.iter().fold(0.0f64, |acc, v| acc.max(v.abs()));
        t = trial;
        c = ct;
        lambda = (lambda / 3.0).max(1e-12);
        if size < 1e-12 {
            break;
        }
    }
    // Determined only if the parameters' directions are separated by the spots.
    let jac = jacobian(obs, shape, top, &t)?;
    let n = t.len();
    let jtj: Vec<Vec<f64>> = (0..n).map(|p| (0..n).map(|q| dot(&jac[p], &jac[q])).collect()).collect();
    let scale: Vec<f64> = (0..n).map(|p| jtj[p][p].sqrt()).collect();
    if scale.iter().any(|s| !(s.is_finite() && *s > 1e-12)) {
        return None;
    }
    let norm: Vec<Vec<f64>> = (0..n).map(|p| (0..n).map(|q| jtj[p][q] / (scale[p] * scale[q])).collect()).collect();
    (det(norm) > MIN_DET && t.iter().all(|v| v.is_finite())).then_some(t)
}

/// The Jacobian of the residuals at `t`: one column per parameter, by central differences.
fn jacobian(obs: &[Obs], shape: Shape, top: f64, t: &[f64]) -> Option<Vec<Vec<f64>>> {
    let mut cols = Vec::with_capacity(t.len());
    for j in 0..t.len() {
        let h = 1e-6 * (1.0 + t[j].abs());
        let (mut up, mut down) = (t.to_vec(), t.to_vec());
        up[j] += h;
        down[j] -= h;
        let ru = fit_residuals(obs, &Model::from_params(shape, &up, top));
        let rd = fit_residuals(obs, &Model::from_params(shape, &down, top));
        let col: Vec<f64> = ru.iter().zip(&rd).map(|(a, b)| (a - b) / (2.0 * h)).collect();
        if !col.iter().all(|v| v.is_finite()) {
            return None;
        }
        cols.push(col);
    }
    Some(cols)
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// Gaussian elimination with partial pivoting; `None` for a singular system.
fn solve_linear(mut a: Vec<Vec<f64>>, mut b: Vec<f64>) -> Option<Vec<f64>> {
    let n = b.len();
    for c in 0..n {
        let p = (c..n).max_by(|&i, &j| a[i][c].abs().total_cmp(&a[j][c].abs()))?;
        if a[p][c].is_nan() || a[p][c].abs() < 1e-300 {
            return None;
        }
        a.swap(p, c);
        b.swap(p, c);
        for r in c + 1..n {
            let f = a[r][c] / a[c][c];
            for k in c..n {
                let v = a[c][k];
                a[r][k] -= f * v;
            }
            let bc = b[c];
            b[r] -= f * bc;
        }
    }
    let mut x = vec![0.0; n];
    for c in (0..n).rev() {
        let s: f64 = (c + 1..n).map(|k| a[c][k] * x[k]).sum();
        x[c] = (b[c] - s) / a[c][c];
    }
    Some(x)
}

fn det(mut a: Vec<Vec<f64>>) -> f64 {
    let n = a.len();
    let mut d = 1.0;
    for c in 0..n {
        let Some(p) = (c..n).max_by(|&i, &j| a[i][c].abs().total_cmp(&a[j][c].abs())) else { return 0.0 };
        if a[p][c] == 0.0 {
            return 0.0;
        }
        if p != c {
            a.swap(p, c);
            d = -d;
        }
        d *= a[c][c];
        for r in c + 1..n {
            let f = a[r][c] / a[c][c];
            for k in c..n {
                let v = a[c][k];
                a[r][k] -= f * v;
            }
        }
    }
    d
}

/// Squared errors summed, with the count, for a rms.
#[derive(Default)]
struct Sum {
    sq: f64,
    n: usize,
}

impl Sum {
    fn add(&mut self, e: f64) {
        self.sq += e * e;
        self.n += 1;
    }

    fn rms(&self) -> f32 {
        if self.n == 0 { f32::NAN } else { (self.sq / self.n as f64).sqrt() as f32 }
    }
}

/// Fit the film's colour to `spots`, and say whether a curve beats one share.
///
/// Leave one slide out: each slide is predicted from the others, with each
/// object's offset taken from the other slides it appears in. A curve is
/// advised only when it predicts the held-out blue at under [`CURVE_GAIN`] of
/// one share's error, over a span of green densities wide enough to tell them
/// apart, and when it is valid everywhere it is fitted.
///
/// `black` is the film's black when known. It does not change the fit or the
/// errors: the returned curve only carries it when the curve stays valid with it.
pub fn fit_film(spots: &[Spot], black: Option<[f32; 3]>) -> FilmFit {
    let kept = informative(spots);
    let slides: BTreeSet<usize> = kept.iter().map(|o| o.slide).collect();
    let greys: Vec<f64> = kept.iter().filter(|o| o.object == 0).map(|o| o.g).collect();
    let not_enough = FilmFit {
        density: BUILT_IN,
        curve: None,
        error: FitErrors { built_in: f32::NAN, one_value: f32::NAN, curve: None, red_one_value: f32::NAN },
        slides: Vec::new(),
        advice: Advice::NotEnough,
    };
    if slides.len() < MIN_SLIDES || greys.is_empty() {
        return not_enough;
    }
    let top = top_of(&kept);
    let Some(one) = solve(&kept, Shape::OneValue, top) else { return not_enough };

    let (mut built_in, mut one_blue, mut one_red, mut curve_all) = (Sum::default(), Sum::default(), Sum::default(), Sum::default());
    let mut curve_ok = true;
    let mut per_slide = Vec::new();
    for &s in &slides {
        let train: Vec<Obs> = kept.iter().copied().filter(|o| o.slide != s).collect();
        let t = top_of(&train);
        let bi = solve(&train, Shape::BuiltIn, t);
        let ov = solve(&train, Shape::OneValue, t);
        let cv = solve(&train, Shape::Curve, t).filter(|m| m.film_curve().is_some());
        // The two errors are compared, so they must be over the same spots.
        curve_ok &= cv.is_some() && ov.is_some();
        let (mut one_s, mut curve_s) = (Sum::default(), Sum::default());
        for o in kept.iter().filter(|o| o.slide == s) {
            if let Some([_, e]) = bi.as_ref().and_then(|m| held_out(m, o)) {
                built_in.add(e);
            }
            if let Some([r, e]) = ov.as_ref().and_then(|m| held_out(m, o)) {
                one_blue.add(e);
                one_red.add(r);
                one_s.add(e);
            }
            if let Some([_, e]) = cv.as_ref().and_then(|m| held_out(m, o)) {
                curve_all.add(e);
                curve_s.add(e);
            }
        }
        per_slide.push(SlideError { slide: s, one_value: one_s.rms(), curve: cv.is_some().then(|| curve_s.rms()) });
    }
    let error = FitErrors { built_in: built_in.rms(), one_value: one_blue.rms(), curve: curve_ok.then(|| curve_all.rms()), red_one_value: one_red.rms() };

    let curve_model = solve(&kept, Shape::Curve, top).filter(|m| m.film_curve().is_some());
    let (lo, hi) = greys.iter().fold((f64::MAX, f64::MIN), |(lo, hi), &g| (lo.min(g), hi.max(g)));
    let span_ok = hi - lo >= MIN_SPAN && hi >= MIN_TOP;
    let curved = match (&curve_model, span_ok, curve_ok, error.curve) {
        (Some(m), true, true, Some(c)) if c < CURVE_GAIN * error.one_value => Some(m),
        _ => None,
    };
    let (advice, model) = match curved {
        Some(m) => (Advice::Curve, m),
        None => (Advice::OneValue, &one),
    };
    let curve = curved.and_then(|m| m.film_curve()).map(|c| with_black(c, black));
    FilmFit { density: [model.red_share() as f32, 1.0, model.blue_at_one() as f32], curve, error, slides: per_slide, advice }
}

/// The curve with the film's black, when it stays valid with it; otherwise
/// the curve as fitted, with no black.
fn with_black(c: FilmCurve, black: Option<[f32; 3]>) -> FilmCurve {
    match black {
        Some(k) if (FilmCurve { black: Some(k), ..c }).is_valid() => FilmCurve { black: Some(k), ..c },
        _ => c,
    }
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

    const RED: f32 = 0.85;
    const BLUE: f32 = 0.72;

    /// A neutral object of brightness `g`, recorded with the given shares.
    fn neutral(g: f32, red: f32, blue: f32) -> [f32; 3] {
        [g.powf(red), g, g.powf(blue)]
    }

    fn scene(w: usize, h: usize, f: impl Fn(usize, usize) -> [f32; 3]) -> Proxy {
        let mut px = Vec::with_capacity(w * h * 3);
        for y in 0..h {
            for x in 0..w {
                px.extend_from_slice(&f(x, y));
            }
        }
        Proxy::new(w, h, 1, px)
    }

    fn slide(red: f32, blue: f32) -> SlideColour {
        SlideColour { red, blue, mask: Vec::new() }
    }

    /// A 120 by 120 slide: a coloured ground, a bright saturated blue sky
    /// (larger than the whites), and two small neutral white patches.
    fn slide_scene(x: usize, y: usize) -> [f32; 3] {
        if (12..52).contains(&x) && (12..52).contains(&y) {
            return [0.99, 0.99, 0.99];
        }
        if (50..60).contains(&x) && (60..70).contains(&y) {
            return neutral(0.93, RED, BLUE);
        }
        if (80..90).contains(&x) && (80..90).contains(&y) {
            return neutral(0.91, RED, BLUE);
        }
        if y < 30 {
            return [0.15, 0.4, 0.95];
        }
        [0.6, 0.3, 0.15]
    }

    #[test]
    fn a_slides_colour_is_measured_from_its_whites() {
        let m = measure_slide(&scene(120, 120, slide_scene), None).expect("measured");
        assert!((m.red - RED).abs() < 0.01, "red {}", m.red);
        assert!((m.blue - BLUE).abs() < 0.01, "blue {}", m.blue);
    }

    #[test]
    fn a_bright_saturated_blue_area_does_not_enter_the_mask() {
        let m = measure_slide(&scene(120, 120, slide_scene), None).expect("measured");
        assert!(!m.mask.is_empty());
        assert!(m.mask.iter().all(|&[_, y]| y >= 30), "sky in the mask");
    }

    #[test]
    fn clipped_pixels_are_ignored() {
        let m = measure_slide(&scene(120, 120, slide_scene), None).expect("measured");
        assert!((m.red - RED).abs() < 0.01, "clipped pixels were measured: red {}", m.red);
        assert!(m.mask.iter().all(|&[x, y]| !((12..52).contains(&(x as usize)) && (12..52).contains(&(y as usize)))));
    }

    #[test]
    fn too_few_usable_pixels_gives_none() {
        // A 40 by 40 slide: its interior is far under 4000 pixels.
        assert!(measure_slide(&scene(40, 40, |_, _| neutral(0.9, RED, BLUE)), None).is_none());
        // A large slide where every pixel is clipped.
        assert!(measure_slide(&scene(120, 120, |_, _| [0.99; 3]), None).is_none());
    }

    #[test]
    fn whites_outside_the_region_are_ignored() {
        // A 200 by 120 slide. Whites on the left, in the region, and brighter
        // whites on the right, outside it, with other shares. Without the
        // region the right-hand whites would be the brightest and set the answer.
        let f = |x: usize, y: usize| {
            if (40..50).contains(&x) && (60..70).contains(&y) {
                return neutral(0.93, RED, BLUE);
            }
            if (130..140).contains(&x) && (60..70).contains(&y) {
                return neutral(0.94, 0.6, 0.5);
            }
            if y < 30 {
                return [0.15, 0.4, 0.95];
            }
            [0.6, 0.3, 0.15]
        };
        let region = Some([0.0, 0.0, 0.5, 1.0]);
        let m = measure_slide(&scene(200, 120, f), region).expect("measured");
        assert!((m.red - RED).abs() < 0.01, "red {}", m.red);
        assert!((m.blue - BLUE).abs() < 0.01, "blue {}", m.blue);
        assert!(m.mask.iter().all(|&[x, _]| x < 100), "pixel outside the region");
        let all = measure_slide(&scene(200, 120, f), None).expect("measured");
        assert!((all.red - 0.6).abs() < 0.01, "the right-hand whites should set the answer without a region: {}", all.red);
    }

    #[test]
    fn the_same_slide_measures_the_same_twice() {
        let p = scene(120, 120, slide_scene);
        assert_eq!(measure_slide(&p, None), measure_slide(&p, None));
    }

    #[test]
    fn combine_needs_three_slides() {
        assert!(combine(&[]).is_none());
        assert!(combine(&[slide(0.87, 0.7), slide(0.87, 0.7)]).is_none());
        assert!(!combine(&[slide(0.87, 0.7), slide(0.87, 0.7), slide(0.87, 0.7)]).expect("three").sure);
    }

    #[test]
    fn combine_is_sure_from_five_slides() {
        let five: Vec<_> = (0..5).map(|_| slide(0.87, 0.7)).collect();
        assert!(combine(&five).expect("five").sure);
    }

    #[test]
    fn combine_rejects_a_share_outside_the_range() {
        let s = [slide(1.7, 0.7), slide(1.7, 0.7), slide(1.7, 0.7)];
        assert!(combine(&s).is_none());
        let nan = [slide(f32::NAN, 0.7), slide(0.87, 0.7), slide(0.87, 0.7)];
        assert!(combine(&nan).is_none());
    }

    #[test]
    fn combine_takes_medians_and_names_the_outliers() {
        let red = [0.826, 0.87, 0.889, 0.898, 0.922, 0.859, 0.88, 0.87];
        let blue = [0.698, 0.707, 0.698, 0.675, 0.601, 0.695, 0.863, 0.586];
        let slides: Vec<_> = red.iter().zip(&blue).map(|(&r, &b)| slide(r, b)).collect();
        let g = combine(&slides).expect("eight slides");
        assert!((g.density[0] - 0.875).abs() < 0.001, "red {}", g.density[0]);
        assert_eq!(g.density[1], 1.0);
        assert!((g.density[2] - 0.6965).abs() < 0.001, "blue {}", g.density[2]);
        assert_eq!(g.outliers, vec![4, 6, 7]);
        assert!(g.sure);
    }

    fn spot(slide: usize, object: usize, density: [f32; 3]) -> Spot {
        Spot { slide, object, density }
    }

    /// The spots of one real roll: green density and blue share per slide, with
    /// red at 0.885 of green on every spot.
    fn real_spots() -> Vec<Spot> {
        let grey = [(1, 1.25, 0.746), (3, 1.34, 0.730), (4, 1.68, 0.784)];
        let object = [(1, 0.60, 0.730), (2, 0.98, 0.765), (3, 0.94, 0.757), (4, 1.79, 0.851)];
        let mut s: Vec<Spot> = grey.iter().map(|&(slide, g, share)| spot(slide, 0, [0.885 * g, g, share * g])).collect();
        s.extend(object.iter().map(|&(slide, g, share)| spot(slide, 1, [0.885 * g, g, share * g])));
        s
    }

    /// Constant shares, each blue share off by a fixed 0.01 in turn: noise, not a curve.
    fn constant_spots(red: f32, blue: f32) -> Vec<Spot> {
        let mut s = Vec::new();
        let mut k = 0;
        for (object, slides) in [(0, vec![(1, 0.6), (2, 0.9), (3, 1.1), (4, 1.4), (5, 1.7)]), (1, vec![(1, 0.8), (2, 1.0), (3, 1.3), (4, 1.6)])] {
            for (slide, g) in slides {
                let sign = if k % 2 == 0 { 1.0 } else { -1.0 };
                k += 1;
                s.push(spot(slide, object, [red * g, g, (blue + 0.01 * sign) * g]));
            }
        }
        s
    }

    /// Spots recorded through a known curve: greys at their green density, and
    /// an object at green + 0.1 (its own offset), with red at 0.885 of its u.
    fn curve_spots(a: f32, b: f32) -> Vec<Spot> {
        let c = FilmCurve { blue: [a, b], top: 2.0, black: None };
        let mut s: Vec<Spot> = [(1, 0.6), (2, 0.9), (3, 1.2), (4, 1.5), (5, 1.8)].iter().map(|&(slide, g)| spot(slide, 0, [0.885 * g, g, c.density(g)])).collect();
        s.extend([(1, 0.7), (2, 1.0), (3, 1.4), (4, 1.7)].iter().map(|&(slide, g)| spot(slide, 1, [0.885 * (g + 0.05), g, c.density(g + 0.1)])));
        s
    }

    #[test]
    fn real_roll_gets_a_curve_and_the_numbers_say_so() {
        let f = fit_film(&real_spots(), None);
        let curve = f.curve.expect("a curve for the real roll");
        println!("real: advice {:?} error {:?} curve {:?} density {:?}", f.advice, f.error, curve, f.density);
        for s in &f.slides {
            println!("real: slide {} one_value {} curve {:?}", s.slide, s.one_value, s.curve);
        }
        assert_eq!(f.advice, Advice::Curve);
        let e = f.error.curve.expect("curve error");
        assert!(e < 0.04, "curve held-out blue error {e}");
        assert!(f.error.one_value > 0.08, "one value held-out blue error {}", f.error.one_value);
    }

    #[test]
    fn constant_shares_with_small_noise_stay_one_value() {
        let f = fit_film(&constant_spots(0.88, 0.70), None);
        assert_eq!(f.advice, Advice::OneValue);
        assert!(f.curve.is_none());
        assert!((f.density[0] - 0.88).abs() < 0.01, "red {}", f.density[0]);
        assert!((f.density[2] - 0.70).abs() < 0.01, "blue {}", f.density[2]);
    }

    #[test]
    fn a_known_curve_is_recovered() {
        let f = fit_film(&curve_spots(0.6, 0.15), None);
        let c = f.curve.expect("a curve");
        assert!((c.blue[0] - 0.6).abs() < 0.02, "a {}", c.blue[0]);
        assert!((c.blue[1] - 0.15).abs() < 0.02, "b {}", c.blue[1]);
    }

    #[test]
    fn two_slides_or_no_grey_is_not_enough() {
        let two: Vec<Spot> = real_spots().into_iter().filter(|s| s.slide <= 2).collect();
        assert_eq!(fit_film(&two, None).advice, Advice::NotEnough);
        let no_grey: Vec<Spot> = real_spots().into_iter().filter(|s| s.object != 0).collect();
        let f = fit_film(&no_grey, None);
        assert_eq!(f.advice, Advice::NotEnough);
        assert!(f.curve.is_none());
        assert_eq!(f.density, BUILT_IN);
    }

    #[test]
    fn an_object_seen_in_one_slide_changes_nothing() {
        let mut more = real_spots();
        more.push(spot(2, 9, [0.5, 0.6, 0.4]));
        more.push(spot(5, 8, [0.9, 1.1, 0.8]));
        assert_eq!(fit_film(&more, None), fit_film(&real_spots(), None));
    }

    #[test]
    fn spots_at_one_density_give_no_curve() {
        let s: Vec<Spot> = (1..=4).map(|slide| spot(slide, 0, [0.88, 1.0, 0.7])).collect();
        let f = fit_film(&s, None);
        assert!(f.curve.is_none());
        assert_ne!(f.advice, Advice::Curve);
    }

    #[test]
    fn a_falling_curve_is_never_returned() {
        // The blue share falls as the density rises: a < 0 slope at the top.
        let s: Vec<Spot> = [(1, 0.6), (2, 0.9), (3, 1.2), (4, 1.5), (5, 1.8)].iter().map(|&(slide, g)| spot(slide, 0, [0.885 * g, g, (0.9 - 0.25 * (g - 0.6)) * g])).collect();
        let f = fit_film(&s, None);
        assert!(f.curve.is_none());
        assert_ne!(f.advice, Advice::Curve);
        assert!(f.curve.is_none_or(|c| c.is_valid()));
    }

    #[test]
    fn inverse_undoes_density_over_zero_to_four() {
        let c = FilmCurve { blue: [0.6, 0.15], top: 1.8, black: None };
        let mut u = 0.0f32;
        while u <= 4.0 {
            assert!((c.inverse(c.density(u)) - u).abs() < 1e-5, "u {u}: {}", c.inverse(c.density(u)));
            u += 0.01;
        }
        assert_eq!(c.inverse(0.0), 0.0);
        assert!((c.inverse(-0.6) + 1.0).abs() < 1e-6, "d <= 0 gives d / a");
    }

    #[test]
    fn validity_rules() {
        let ok = FilmCurve { blue: [0.6, 0.15], top: 1.8, black: None };
        assert!(ok.is_valid());
        assert!(!FilmCurve::none().is_valid());
        assert!(!FilmCurve { blue: [0.2, 0.0], top: 1.8, black: None }.is_valid());
        assert!(!FilmCurve { blue: [0.6, 0.0], top: 5.0, black: None }.is_valid());
        assert!(!FilmCurve { blue: [0.9, -0.3], top: 1.8, black: None }.is_valid(), "slope at top below 0.2");
        assert!(!FilmCurve { blue: [f32::NAN, 0.0], top: 1.8, black: None }.is_valid());
    }

    /// The film's black, a grey at `top` and light greys all come out neutral.
    #[test]
    fn a_black_straightens_the_curve_to_the_films_own_black() {
        let c = FilmCurve { blue: [0.56, 0.136], top: 1.8, black: Some([2.42, 2.9, 2.24]) };
        assert!(c.is_valid());
        assert!((c.inverse(2.24) - 2.9).abs() < 1e-5);
        assert!((c.red_inverse(0.885, 2.42) - 2.9).abs() < 1e-5);
        let plain = FilmCurve { black: None, ..c };
        for i in 0..=18 {
            let u = i as f32 * 0.1;
            assert!((c.density(u) - plain.density(u)).abs() < 1e-6, "below top nothing changes");
            assert!((c.red_inverse(0.885, 0.885 * u) - u).abs() < 1e-5);
        }
        for i in 1..=400 {
            let u = i as f32 * 0.01;
            assert!(c.density(u) > c.density(u - 0.01) && (c.inverse(c.density(u)) - u).abs() < 1e-5);
        }
    }

    #[test]
    fn a_black_that_does_not_fit_the_curve_is_not_valid() {
        let with = |black| FilmCurve { blue: [0.56, 0.136], top: 1.8, black: Some(black) };
        assert!(!with([2.42, 1.9, 2.24]).is_valid(), "too close to top");
        assert!(!with([2.42, 2.9, 1.5]).is_valid(), "blue nearly flat");
        assert!(!with([2.42, 2.9, f32::NAN]).is_valid());
        // Red that would run flat keeps its one share.
        assert_eq!(with([1.6, 2.9, 2.24]).red_inverse(0.885, 2.0), 2.0 / 0.885);
    }

    /// A slide with a black patch of `black` densities in its middle, and a
    /// holder of green density `holder` in the first columns, outside the
    /// picture. The rest is a mid grey.
    fn black_scene(black: [f32; 3], holder: f32) -> Proxy {
        scene(120, 120, |x, y| {
            if x < 8 {
                return [10f32.powf(-holder); 3];
            }
            if (40..60).contains(&x) && (40..60).contains(&y) {
                return [10f32.powf(-black[0]), 10f32.powf(-black[1]), 10f32.powf(-black[2])];
            }
            [0.5, 0.5, 0.5]
        })
    }

    #[test]
    fn black_is_the_median_of_the_densest_pixels() {
        let b = measure_black(&black_scene([2.4, 2.5, 2.2], 3.0), None).expect("black");
        for (got, want) in b.iter().zip([2.4, 2.5, 2.2]) {
            assert!((got - want).abs() < 0.01, "black {b:?}");
        }
    }

    #[test]
    fn black_leaves_out_the_holder_outside_the_picture() {
        // The holder is denser than the black, so it would win if it were counted.
        let b = measure_black(&black_scene([2.4, 2.5, 2.2], 3.0), None).expect("black");
        assert!((b[1] - 2.5).abs() < 0.01, "green {}", b[1]);
    }

    #[test]
    fn black_needs_a_green_density_of_at_least_2_3() {
        assert!(measure_black(&black_scene([2.4, 2.2, 2.2], 2.0), None).is_none());
        assert!(measure_black(&black_scene([2.4, 2.4, 2.2], 2.0), None).is_some());
    }

    #[test]
    fn a_light_slide_has_no_black() {
        assert!(measure_black(&scene(120, 120, |_, _| [0.5, 0.5, 0.5]), None).is_none());
    }

    #[test]
    fn combine_black_takes_the_median_of_two_or_more() {
        assert!(combine_black(&[[2.4, 2.5, 2.2]]).is_none());
        assert!(combine_black(&[[2.4, 2.5, 2.2], [2.6, 2.7, 2.4]]).is_some());
        let c = combine_black(&[[2.4, 2.5, 2.2], [2.6, 2.7, 2.4], [2.5, 2.6, 2.3]]).expect("three");
        for (got, want) in c.iter().zip([2.5, 2.6, 2.3]) {
            assert!((got - want).abs() < 1e-5, "black {c:?}");
        }
    }

    #[test]
    fn fit_film_carries_a_black_that_keeps_the_curve_valid() {
        let black = [2.42, 2.9, 2.24];
        let with = fit_film(&real_spots(), Some(black));
        let without = fit_film(&real_spots(), None);
        assert_eq!(with.advice, Advice::Curve);
        assert_eq!(with.curve.expect("a curve").black, Some(black));
        assert_eq!(with.error, without.error, "the black is not part of the fit");
        assert_eq!(with.density, without.density);
    }

    #[test]
    fn fit_film_drops_a_black_that_makes_the_curve_invalid() {
        let f = fit_film(&real_spots(), Some([2.42, 1.9, 2.24]));
        let c = f.curve.expect("the curve is still fitted");
        assert_eq!(c.black, None);
        assert_eq!(f.advice, Advice::Curve);
    }
}
