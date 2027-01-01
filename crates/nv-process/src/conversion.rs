use crate::params::{ImageType, ProcessParams};

/// What a picture says about its own conversion: the range and the colour
/// axis. Roll analysis collects these over a roll and fixes their median.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Measured {
    pub d_max: [f32; 3],
    /// `(offset, slope)` per channel; green is `(0, 1)`.
    pub cast_fit: [[f32; 2]; 3],
}

const IDENTITY: [[f32; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// Density above base, profile gamma, dye crosstalk and cast alignment: stage 4 up to the
/// point where the range is measured. Also returns the cast fit used.
fn density_stage(pixels: &[f32], w: usize, h: usize, params: &ProcessParams) -> (Vec<f32>, [[f32; 2]; 3]) {
    let p = &params.conversion;
    let profile = &params.profile;

    // Film base: the override (set from the rebate, a pipette or roll
    // analysis), or the profile's.
    let base = p.film_base.unwrap_or(profile.base_rgb);
    let base = [base[0].max(0.001), base[1].max(0.001), base[2].max(0.001)];

    let n = pixels.len() / 3;
    let mut density = vec![0.0f32; n * 3];

    // Step 1: density above base D_c = log10(b_c / T_c), clamped >= 0.
    for i in 0..n {
        for c in 0..3 {
            let t = pixels[i * 3 + c].max(0.0001);
            density[i * 3 + c] = (base[c] / t).log10().max(0.0);
        }
    }

    // Step 2: dye-gamma alignment from the film profile.
    if p.auto_ccr {
        let g = profile.gamma;
        for i in 0..n {
            for c in 0..3 {
                density[i * 3 + c] = density[i * 3 + c].powf(g[c]);
            }
        }
    }

    // Step 2a: dye crosstalk. Each dye absorbs a little in the other
    // channels; the profile's matrix takes that back out of the density.
    if p.auto_ccr && profile.crosstalk != IDENTITY {
        let m = profile.crosstalk;
        for px in density.chunks_exact_mut(3) {
            let d = [px[0], px[1], px[2]];
            for c in 0..3 {
                px[c] = (m[c][0] * d[0] + m[c][1] * d[1] + m[c][2] * d[2]).max(0.0);
            }
        }
    }

    // Step 2b: colour cast removal. Line red and blue density up with green
    // along the picture's own neutral axis (or the roll's), so neutral things
    // come out neutral through the midtones as well as at the ends.
    let fit = p.cast_fit.unwrap_or_else(|| {
        let f = cast_fit(&density, w, h, p.region);
        [[f[0].0, f[0].1], [f[1].0, f[1].1], [f[2].0, f[2].1]]
    });
    if p.cast_removal > 0.0 {
        let k = p.cast_removal.clamp(0.0, 1.0);
        for i in 0..n {
            for c in [0usize, 2] {
                let d = density[i * 3 + c];
                let aligned = (d - fit[c][0]) / fit[c][1];
                density[i * 3 + c] = (d + (aligned - d) * k).max(0.0);
            }
        }
    }
    (density, fit)
}

/// Measure a picture's own range and colour axis, ignoring any roll-wide
/// values in `params`.
pub fn measure_negative(pixels: &[f32], w: usize, h: usize, params: &ProcessParams) -> Measured {
    let mut own = params.clone();
    own.conversion.d_max = None;
    own.conversion.cast_fit = None;
    freeze_negative(pixels, w, h, &own)
}

/// The range and colour axis `params` convert with: the values it fixes, and
/// for the rest, those measured on this picture.
pub fn freeze_negative(pixels: &[f32], w: usize, h: usize, params: &ProcessParams) -> Measured {
    let mut p = params.clone();
    p.conversion.d_max = None;
    let (density, cast_fit) = density_stage(pixels, w, h, &p);
    let d_max = params.conversion.d_max.unwrap_or_else(|| interior_percentile(&density, w, h, 1.0 - params.conversion.tolerance, params.conversion.region));
    Measured { d_max, cast_fit }
}

/// Stage 4 — colour negative inversion (§7.4 of DESIGN.md).
///
/// Input:  linear f32 [0,1] transmission values (T_c).
/// Output: linear f32 [0,1] positive light values ready for tone stage.
pub fn convert_negative(pixels: &[f32], w: usize, h: usize, params: &ProcessParams) -> Vec<f32> {
    let p = &params.conversion;
    let profile = &params.profile;
    let (density, _) = density_stage(pixels, w, h, params);
    let n = pixels.len() / 3;

    // Step 3: D_max per channel from a high percentile of the IMAGE.
    //
    // The scan window is wider than the film frame, so its edges are the
    // black surround -- about 11% of the pixels on this scanner. Those are
    // the densest thing in the buffer by a wide margin (transmission near
    // zero gives density near the 1e-4 clamp, about 3.7), so taking the
    // percentile over the whole buffer measured the surround rather than
    // the picture and squashed the real image into the bottom fifth of the
    // range. Sample the interior only, the same region estimate_film_base()
    // treats as "not border".
    let tol = p.tolerance;
    let d_max = p.d_max.unwrap_or_else(|| interior_percentile(&density, w, h, 1.0 - tol, p.region));

    // Step 4: exposure offset (stops).
    let exp_scale = 2.0f32.powf(p.exposure);

    // Step 5: normalise density to [0,1] and apply a simple S-curve (toe+shoulder).
    let toe = profile.curve_toe;
    let shoulder = profile.curve_shoulder;

    let mut out = vec![0.0f32; n * 3];
    for i in 0..n {
        for c in 0..3 {
            // Floor at 0.3 density units: prevents noise amplification when
            // the film base estimate is wrong or the image has very low contrast.
            let dmax = d_max[c].max(0.3);
            let dn = (density[i * 3 + c] / dmax * exp_scale).clamp(0.0, 1.0);
            out[i * 3 + c] = scurve(dn, toe, shoulder);
        }
    }
    out
}

/// How much of each end of a positive's range is ignored when it is measured:
/// the dust, specks and hot pixels of a full-resolution scan (a few dozen
/// pixels in two million) would otherwise set the maximum and darken the whole
/// frame against its own, smaller preview.
const RANGE_TRIM: f64 = 0.0001;
/// The most samples per channel looked at to find the trimmed range.
const RANGE_SAMPLES: usize = 1 << 20;

/// The `(min, max)` per channel a positive is scaled by: the fixed range, or
/// the one found in `pixels`, with the outermost 0.01% at each end ignored.
pub fn positive_range(pixels: &[f32], params: &ProcessParams) -> ([f32; 3], [f32; 3]) {
    if let Some(r) = params.conversion.positive_range {
        return ([r[0][0], r[1][0], r[2][0]], [r[0][1], r[1][1], r[2][1]]);
    }
    let n = pixels.len() / 3;
    if n == 0 {
        return ([f32::MAX; 3], [f32::MIN; 3]);
    }
    let step = n.div_ceil(RANGE_SAMPLES);
    let mut min = [0.0f32; 3];
    let mut max = [0.0f32; 3];
    for c in 0..3 {
        let mut v: Vec<f32> = pixels.chunks_exact(3).step_by(step).map(|px| px[c]).collect();
        let last = v.len() - 1;
        let k = (v.len() as f64 * RANGE_TRIM) as usize;
        let (_, lo, _) = v.select_nth_unstable_by(k, f32::total_cmp);
        min[c] = *lo;
        let (_, hi, _) = v.select_nth_unstable_by(last - k, f32::total_cmp);
        max[c] = *hi;
    }
    (min, max)
}

/// Measured on matte white objects (cloth, plaster, marble) in eight 1969
/// Kodachromes scanned on an OpticFilm 8200i; valid for that film and scanner.
/// Red and blue density as fractions of green, at every brightness.
pub(crate) const KODACHROME_DENSITY: [f32; 3] = [0.888, 1.0, 0.687];

/// Stage 4 — positive normalisation (slides / direct positives).
/// Scales each channel to [0,1] using per-channel min/max.
///
/// On Kodachrome, `conversion.cast_removal` (in [0, 1]) also undoes the film's
/// colour cast: each channel is raised to `1 / KODACHROME_DENSITY[c]`, which
/// makes neutral objects' channels equal, and then all channels share one
/// white, so the blend with the plain result is a true neutral. A valid
/// `film_curve` replaces blue's share with the curve. Any other image type,
/// or a strength of 0, gets the plain per-channel scaling.
pub fn normalise_positive(pixels: &[f32], params: &ProcessParams) -> Vec<f32> {
    let n = pixels.len() / 3;
    let (min, max) = positive_range(pixels, params);
    let mut out = vec![0.0f32; n * 3];
    for i in 0..n {
        for c in 0..3 {
            let range = (max[c] - min[c]).max(0.001);
            out[i * 3 + c] = ((pixels[i * 3 + c] - min[c]) / range).clamp(0.0, 1.0);
        }
    }
    let k = params.conversion.cast_removal.clamp(0.0, 1.0);
    if params.image_type != ImageType::Kodachrome || k == 0.0 {
        return out;
    }
    // Once per picture: the exponents, and the one white every channel shares.
    // A share from a user's roll file that is not a density falls back to the
    // built-in one for its channel.
    let film = params.conversion.film_density.unwrap_or(KODACHROME_DENSITY);
    let film = [0, 1, 2].map(|c| if film[c].is_finite() && film[c] > 0.05 { film[c] } else { KODACHROME_DENSITY[c] });
    let e: [f32; 3] = film.map(|d| 1.0 / d);
    let curve = params.conversion.film_curve.filter(|c| c.is_valid());
    // Blue through the curve when there is one: a light value's density,
    // -log10 v, is taken back to u by the curve's inverse, and 10^-u is the
    // light value a neutral of that u has. Clamped so black is finite.
    let mapped = |c: usize, v: f32| -> f32 {
        match curve {
            Some(cv) if c == 2 => 10f32.powf(-cv.inverse(-v.max(1e-6).log10())),
            Some(cv) if c == 0 && cv.black.is_some() => 10f32.powf(-cv.red_inverse(film[0], -v.max(1e-6).log10())),
            _ => v.max(0.0).powf(e[c]),
        }
    };
    let top = (0..3).map(|c| mapped(c, max[c])).fold(0.001f32, f32::max);
    for i in 0..n {
        for c in 0..3 {
            let plain = out[i * 3 + c];
            let corrected = (mapped(c, pixels[i * 3 + c]) / top).clamp(0.0, 1.0);
            out[i * 3 + c] = plain + (corrected - plain) * k;
        }
    }
    out
}

/// Stage 4 for a positive that has been through the scanner's IT8 profile.
///
/// The profile already says what colour and how much light each value is, so
/// nothing is stretched to fit: stretching each channel to its own range, as
/// `normalise_positive` does for an uncalibrated scan, is an automatic white
/// balance and contrast change, and it undoes the calibration (a real IT8
/// scan came back at an average error of 17 through that stretch against
/// 2.8 for the profile alone). Only the exposure offset applies.
pub fn calibrated_positive(pixels: &[f32], params: &ProcessParams) -> Vec<f32> {
    let scale = 2.0f32.powf(params.conversion.exposure);
    pixels.iter().map(|v| (v * scale).clamp(0.0, 1.0)).collect()
}

/// S-curve with configurable toe and shoulder fractions.
/// toe/shoulder in [0, 0.5]; sharpens the midtones, compresses extremes.
fn scurve(t: f32, toe: f32, shoulder: f32) -> f32 {
    // Piecewise: linear toe, cubic mid, linear shoulder.
    if t < toe {
        // Slope 0.5: the toe compresses the shadows and meets the cubic
        // segment exactly at toe*0.5, which is where the mid branch starts.
        // This was `t * 0.5 / toe`, slope 4.17 for the default toe of 0.12 --
        // it expanded the shadows instead of compressing them, and jumped
        // from 0.50 to 0.06 across t = toe. Pixels either side of that edge
        // landed eight stops apart, which is what put the colour speckle
        // through the dark parts of every frame.
        t * 0.5
    } else if t > 1.0 - shoulder {
        let s = (t - (1.0 - shoulder)) / shoulder;
        1.0 - shoulder * 0.5 + s * shoulder * 0.5
    } else {
        // Smooth cubic between toe and shoulder.
        let lo = toe;
        let hi = 1.0 - shoulder;
        let range = hi - lo;
        let x = (t - lo) / range;
        // Hermite smoothstep: 3x²-2x³
        let smooth = x * x * (3.0 - 2.0 * x);
        // Map [0,1] → [toe*0.5, 1.0-shoulder*0.5]
        let out_lo = toe * 0.5;
        let out_hi = 1.0 - shoulder * 0.5;
        out_lo + smooth * (out_hi - out_lo)
    }
}

/// Fit `D_c = a_c + s_c · D_g` for red and blue over the interior of the
/// picture, using the middle 80% of green density (the ends are clipped
/// highlights and shadows, which are not on the neutral axis). Returns
/// `(a, s)` per channel; green is the reference and the identity.
///
/// Least squares on a natural scene follows the dominant axis, which is
/// brightness: most of the picture is closer to neutral than to any one
/// colour. Slopes outside 0.5–2 are not film, they are a failed fit, and
/// are not applied.
fn cast_fit(density: &[f32], w: usize, h: usize, region: Option<[f32; 4]>) -> [(f32, f32); 3] {
    let identity = [(0.0, 1.0); 3];
    let (x0, x1, y0, y1) = interior(w, h, region);

    // Green's 10th and 90th percentiles, from a histogram.
    let scale = DENSITY_BINS as f32 / DENSITY_RANGE;
    let mut hist = vec![0u32; DENSITY_BINS];
    for y in y0..y1 {
        for x in x0..x1 {
            hist[((density[(y * w + x) * 3 + 1] * scale) as usize).min(DENSITY_BINS - 1)] += 1;
        }
    }
    let total: u32 = hist.iter().sum();
    if total < 100 {
        return identity;
    }
    let at = |frac: f32| -> f32 {
        let target = (total as f32 * frac) as u32;
        let mut seen = 0;
        for (i, n) in hist.iter().enumerate() {
            seen += n;
            if seen >= target.max(1) {
                return i as f32 / scale;
            }
        }
        DENSITY_RANGE
    };
    let (lo, hi) = (at(0.10), at(0.90));
    if hi - lo < 0.05 {
        return identity;
    }

    // Sums in f64: millions of values near 1 lose digits in f32.
    let (mut n, mut sg, mut sgg) = (0f64, 0f64, 0f64);
    let (mut sc, mut sgc) = ([0f64; 3], [0f64; 3]);
    for y in y0..y1 {
        for x in x0..x1 {
            let i = (y * w + x) * 3;
            let g = density[i + 1];
            if g < lo || g > hi {
                continue;
            }
            let g = g as f64;
            n += 1.0;
            sg += g;
            sgg += g * g;
            for c in [0usize, 2] {
                let v = density[i + c] as f64;
                sc[c] += v;
                sgc[c] += g * v;
            }
        }
    }
    let var = sgg / n - (sg / n) * (sg / n);
    if n < 100.0 || var < 1e-6 {
        return identity;
    }
    let mut fit = identity;
    for c in [0usize, 2] {
        let slope = (sgc[c] / n - (sg / n) * (sc[c] / n)) / var;
        if (0.5..=2.0).contains(&slope) {
            fit[c] = ((sc[c] / n - slope * sg / n) as f32, slope as f32);
        }
    }
    fit
}

/// Pixel bounds `(x0, x1, y0, y1)` of the part of the image to measure: the
/// frame's region with a tenth of it trimmed off every side, or, with no
/// region, the whole image less its outer twelfth (rebate and holder).
pub(crate) fn interior(w: usize, h: usize, region: Option<[f32; 4]>) -> (usize, usize, usize, usize) {
    let (x0, x1, y0, y1) = match region {
        Some([a, b, c, d]) => {
            let (rw, rh) = ((c - a).max(0.0), (d - b).max(0.0));
            (a + rw * 0.1, c - rw * 0.1, b + rh * 0.1, d - rh * 0.1)
        }
        None => (1.0 / 12.0, 11.0 / 12.0, 1.0 / 12.0, 11.0 / 12.0),
    };
    let px = |f: f32, n: usize| ((f.clamp(0.0, 1.0) * n as f32).round() as usize).min(n);
    let (ix0, ix1, iy0, iy1) = (px(x0, w), px(x1, w), px(y0, h), px(y1, h));
    // Too small to measure (a tiny proxy or a sliver): use everything.
    if ix1 < ix0 + 4 || iy1 < iy0 + 4 { (0, w, 0, h) } else { (ix0, ix1, iy0, iy1) }
}

/// Largest density the histogram resolves; transmission is clamped at 1e-4,
/// which is density 4.
const DENSITY_RANGE: f32 = 4.5;
const DENSITY_BINS: usize = 4096;

/// Per-channel `p`-th percentile (p in [0,1]) over the interior of the frame,
/// excluding the outer twelfth on each side -- the film rebate and the black
/// surround beyond it, which are not picture.
///
/// Uses a histogram rather than a sort: this runs on every parameter change,
/// and the answer is only needed to a thousandth of a density unit.
fn interior_percentile(pixels: &[f32], w: usize, h: usize, p: f32, region: Option<[f32; 4]>) -> [f32; 3] {
    let (x0, x1, y0, y1) = interior(w, h, region);

    let mut hist = vec![[0u32; 3]; DENSITY_BINS];
    let scale = DENSITY_BINS as f32 / DENSITY_RANGE;
    for y in y0..y1 {
        for x in x0..x1 {
            let i = (y * w + x) * 3;
            for c in 0..3 {
                let bin = ((pixels[i + c] * scale) as usize).min(DENSITY_BINS - 1);
                hist[bin][c] += 1;
            }
        }
    }

    let total = ((x1 - x0) * (y1 - y0)) as f32;
    let target = (total * p).ceil() as u32;
    let mut result = [0.0f32; 3];
    for c in 0..3 {
        let mut seen = 0u32;
        for (bin, counts) in hist.iter().enumerate() {
            seen += counts[c];
            if seen >= target.max(1) {
                result[c] = (bin as f32 + 1.0) / scale;
                break;
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::scurve;
    use crate::film_colour::FilmCurve;
    use crate::params::{ConversionParams, ImageType, ProcessParams, ToneParams};
    use nv_film::FilmProfile;

    /// A grey ramp in green density, with red and blue sitting on lines of
    /// their own: the cast of a scan whose film base was a little off.
    fn cast_ramp(w: usize, h: usize) -> (Vec<f32>, [f32; 3]) {
        let base = [0.6f32, 0.3, 0.18];
        let mut px = Vec::new();
        for _y in 0..h {
            for x in 0..w {
                let dg = 0.1 + 1.6 * x as f32 / w as f32;
                let d = [0.30 + 1.35 * dg, dg, 0.10 + 0.70 * dg];
                for c in 0..3 {
                    px.push(base[c] * 10f32.powf(-d[c].max(0.0)));
                }
            }
        }
        (px, base)
    }

    fn params(base: [f32; 3], cast_removal: f32) -> ProcessParams {
        ProcessParams {
            image_type: ImageType::ColourNegative,
            profile: FilmProfile::identity(),
            conversion: ConversionParams {
                film_base: Some(base),
                exposure: 0.0,
                tolerance: 0.0016,
                auto_ccr: false,
                cast_removal,
                d_max: None,
                cast_fit: None,
                region: None,
                positive_range: None,
                film_density: None,
                film_curve: None,
            },
            tone: ToneParams::default(),
            deconv: crate::deconv::DeconvParams::default(),
            dust: Default::default(),
            detail: Default::default(),
            colour: Default::default(),
            input: None,
            look: 1,
        }
    }

    fn spread(out: &[f32], w: usize, h: usize) -> f32 {
        // Largest channel difference over the middle of the ramp.
        let mut worst = 0f32;
        for y in h / 4..h * 3 / 4 {
            for x in w / 4..w * 3 / 4 {
                let p = &out[(y * w + x) * 3..][..3];
                worst = worst.max((p[0] - p[1]).abs()).max((p[2] - p[1]).abs());
            }
        }
        worst
    }

    #[test]
    fn cast_removal_makes_a_biased_ramp_neutral() {
        let (w, h) = (240, 60);
        let (px, base) = cast_ramp(w, h);
        let off = super::convert_negative(&px, w, h, &params(base, 0.0));
        let on = super::convert_negative(&px, w, h, &params(base, 1.0));
        assert!(spread(&off, w, h) > 0.08, "test image has no cast: {}", spread(&off, w, h));
        assert!(spread(&on, w, h) < 0.02, "cast left: {}", spread(&on, w, h));
    }

    #[test]
    fn cast_removal_is_continuous_in_its_strength() {
        let (w, h) = (240, 60);
        let (px, base) = cast_ramp(w, h);
        let s = |k| spread(&super::convert_negative(&px, w, h, &params(base, k)), w, h);
        assert!(s(0.0) > s(0.5) && s(0.5) > s(1.0), "{} {} {}", s(0.0), s(0.5), s(1.0));
    }

    #[test]
    fn a_flat_picture_is_left_alone() {
        let (w, h) = (60, 60);
        let px = vec![0.3f32; w * h * 3];
        let a = super::convert_negative(&px, w, h, &params([0.6, 0.3, 0.18], 0.0));
        let b = super::convert_negative(&px, w, h, &params([0.6, 0.3, 0.18], 1.0));
        assert_eq!(a, b);
    }

    const TOE: f32 = 0.12;
    const SHOULDER: f32 = 0.18;

    /// The three segments have to meet. They did not: the toe ended at 0.5
    /// while the cubic started at 0.06, so pixels a hair either side of
    /// t = toe came out eight stops apart and every shadow was full of
    /// colour speckle.
    #[test]
    fn segments_join_without_a_step() {
        let below = scurve(TOE - 1e-4, TOE, SHOULDER);
        let above = scurve(TOE + 1e-4, TOE, SHOULDER);
        assert!((below - above).abs() < 1e-3, "toe join: {below} vs {above}");

        let below = scurve(1.0 - SHOULDER - 1e-4, TOE, SHOULDER);
        let above = scurve(1.0 - SHOULDER + 1e-4, TOE, SHOULDER);
        assert!((below - above).abs() < 1e-3, "shoulder join: {below} vs {above}");
    }

    /// A toe compresses the shadows; it must not amplify them.
    #[test]
    fn the_toe_compresses() {
        let t = TOE * 0.5;
        assert!(scurve(t, TOE, SHOULDER) < t, "toe should darken, not lift");
    }

    #[test]
    fn monotonic_over_the_whole_range() {
        let mut prev = -1.0f32;
        for i in 0..=1000 {
            let v = scurve(i as f32 / 1000.0, TOE, SHOULDER);
            assert!(v >= prev - 1e-6, "not monotonic at t={}", i as f32 / 1000.0);
            prev = v;
        }
    }

    #[test]
    fn endpoints_are_sane() {
        assert!(scurve(0.0, TOE, SHOULDER).abs() < 1e-6);
        assert!(scurve(1.0, TOE, SHOULDER) <= 1.0);
    }

    /// A neutral ramp on Kodachrome: red and blue density are fixed fractions of
    /// green (0.888 and 0.687), so each channel is g raised to its own power.
    fn kodachrome_ramp(w: usize, h: usize) -> Vec<f32> {
        let mut px = Vec::new();
        for _y in 0..h {
            for x in 0..w {
                let g = 0.02 + 0.88 * x as f32 / (w - 1) as f32;
                px.extend_from_slice(&[g.powf(0.888), g, g.powf(0.687)]);
            }
        }
        px
    }

    fn positive_params(image_type: ImageType, cast_removal: f32) -> ProcessParams {
        ProcessParams { image_type, ..params([0.6, 0.3, 0.18], cast_removal) }
    }

    /// The window changes the film profile with the film type, which must not change a slide.
    #[test]
    fn a_slide_does_not_depend_on_the_film_profile() {
        let px = kodachrome_ramp(200, 4);
        let proxy = crate::Proxy::new(200, 4, 1, px);
        for t in [ImageType::Positive, ImageType::Kodachrome] {
            let p = ProcessParams { profile: FilmProfile::generic_colour_negative(), ..positive_params(t, 1.0) };
            let with = |profile| crate::render(&proxy, &ProcessParams { profile, ..p.clone() });
            assert_eq!(with(FilmProfile::generic_colour_negative()), with(FilmProfile::generic_positive()), "{t:?}");
        }
    }

    /// Kodachrome's cast is a per-channel contrast mismatch on neutral objects.
    /// Raising each channel to the inverse slope and sharing one white undoes
    /// it, so every neutral of the ramp comes out with equal channels.
    #[test]
    fn kodachrome_neutral_ramp_comes_out_neutral() {
        let (w, h) = (200, 4);
        let px = kodachrome_ramp(w, h);
        let on = super::normalise_positive(&px, &positive_params(ImageType::Kodachrome, 1.0));
        for p in on.chunks_exact(3) {
            assert!((p[0] - p[1]).abs() < 0.01 && (p[2] - p[1]).abs() < 0.01, "cast left: {p:?}");
        }
        // Without the correction the same ramp keeps the cast it was measured with.
        let off = super::normalise_positive(&px, &positive_params(ImageType::Kodachrome, 0.0));
        assert!(off.chunks_exact(3).any(|p| (p[0] - p[1]).abs().max((p[2] - p[1]).abs()) > 0.05), "test image has no cast");
    }

    /// The correction is continuous in its strength: more cast removal, less spread.
    #[test]
    fn kodachrome_cast_removal_is_continuous_in_its_strength() {
        let (w, h) = (240, 60);
        let px = kodachrome_ramp(w, h);
        let s = |k| spread(&super::normalise_positive(&px, &positive_params(ImageType::Kodachrome, k)), w, h);
        assert!(s(0.0) > s(0.5) && s(0.5) > s(1.0), "{} {} {}", s(0.0), s(0.5), s(1.0));
    }

    /// A positive has no dye cast to undo, so cast removal leaves it untouched.
    #[test]
    fn a_positive_slide_ignores_cast_removal() {
        let (w, h) = (240, 60);
        let px = kodachrome_ramp(w, h);
        let a = super::normalise_positive(&px, &positive_params(ImageType::Positive, 0.0));
        let b = super::normalise_positive(&px, &positive_params(ImageType::Positive, 1.0));
        assert_eq!(a, b);
    }

    /// A ramp recorded with the given shares instead of the built-in ones.
    fn ramp_with(w: usize, h: usize, red: f32, blue: f32) -> Vec<f32> {
        let mut px = Vec::new();
        for _y in 0..h {
            for x in 0..w {
                let g = 0.02 + 0.88 * x as f32 / (w - 1) as f32;
                px.extend_from_slice(&[g.powf(red), g, g.powf(blue)]);
            }
        }
        px
    }

    fn with_film(mut p: ProcessParams, film: Option<[f32; 3]>) -> ProcessParams {
        p.conversion.film_density = film;
        p
    }

    /// The built-in shares given explicitly are the same conversion as `None`, bit for bit.
    #[test]
    fn the_built_in_shares_given_explicitly_are_the_same_as_none() {
        let px = kodachrome_ramp(200, 4);
        let none = super::normalise_positive(&px, &positive_params(ImageType::Kodachrome, 1.0));
        let some = super::normalise_positive(&px, &with_film(positive_params(ImageType::Kodachrome, 1.0), Some(super::KODACHROME_DENSITY)));
        assert_eq!(none, some);
    }

    /// A film with other shares is neutral when they are given, and keeps its cast without them.
    #[test]
    fn a_film_with_other_shares_is_neutral_when_they_are_given() {
        let (w, h) = (200, 4);
        let px = ramp_with(w, h, 0.8, 0.6);
        let on = super::normalise_positive(&px, &with_film(positive_params(ImageType::Kodachrome, 1.0), Some([0.8, 1.0, 0.6])));
        for p in on.chunks_exact(3) {
            assert!((p[0] - p[1]).abs() < 0.01 && (p[2] - p[1]).abs() < 0.01, "cast left: {p:?}");
        }
        let off = super::normalise_positive(&px, &positive_params(ImageType::Kodachrome, 1.0));
        let cast = off.chunks_exact(3).map(|p| (p[0] - p[1]).abs().max((p[2] - p[1]).abs())).fold(0.0f32, f32::max);
        assert!(cast > 0.02, "test image has no cast: {cast}");
    }

    /// A share that is not a density (NaN, or no more than 0.05) falls back to the built-in one.
    #[test]
    fn a_share_that_is_not_a_density_falls_back_to_the_built_in() {
        let px = kodachrome_ramp(200, 4);
        let none = super::normalise_positive(&px, &positive_params(ImageType::Kodachrome, 1.0));
        let bad = super::normalise_positive(&px, &with_film(positive_params(ImageType::Kodachrome, 1.0), Some([f32::NAN, 1.0, 0.0])));
        assert_eq!(none, bad);
    }

    /// An empty Kodachrome picture has no range to measure and must not panic.
    #[test]
    fn an_empty_kodachrome_picture_does_not_panic() {
        assert!(super::normalise_positive(&[], &positive_params(ImageType::Kodachrome, 1.0)).is_empty());
    }

    const CURVE: FilmCurve = FilmCurve { blue: [0.6, 0.15], top: 1.8, black: None };

    /// A neutral ramp recorded through `curve`: red at 0.885 of green, blue at
    /// the curve's density, as light values (10 to the minus density).
    fn curved_ramp(w: usize, h: usize, curve: FilmCurve) -> Vec<f32> {
        let mut px = Vec::new();
        for _y in 0..h {
            for x in 0..w {
                let g = 0.1 + 1.7 * x as f32 / (w - 1) as f32;
                px.extend_from_slice(&[10f32.powf(-0.885 * g), 10f32.powf(-g), 10f32.powf(-curve.density(g))]);
            }
        }
        px
    }

    fn with_curve(mut p: ProcessParams, curve: Option<FilmCurve>) -> ProcessParams {
        p.conversion.film_curve = curve;
        p
    }

    fn bits(v: &[f32]) -> Vec<u32> {
        v.iter().map(|x| x.to_bits()).collect()
    }

    /// The Kodachrome correction as it was before curves existed: the reference
    /// that `None` must match bit for bit.
    fn plain_kodachrome(pixels: &[f32], params: &ProcessParams) -> Vec<f32> {
        let n = pixels.len() / 3;
        let (min, max) = super::positive_range(pixels, params);
        let mut out = vec![0.0f32; n * 3];
        for i in 0..n {
            for c in 0..3 {
                let range = (max[c] - min[c]).max(0.001);
                out[i * 3 + c] = ((pixels[i * 3 + c] - min[c]) / range).clamp(0.0, 1.0);
            }
        }
        let k = params.conversion.cast_removal.clamp(0.0, 1.0);
        let film = params.conversion.film_density.unwrap_or(super::KODACHROME_DENSITY);
        let film = [0, 1, 2].map(|c| if film[c].is_finite() && film[c] > 0.05 { film[c] } else { super::KODACHROME_DENSITY[c] });
        let e: [f32; 3] = film.map(|d| 1.0 / d);
        let top = (0..3).map(|c| max[c].max(0.0).powf(e[c])).fold(0.001f32, f32::max);
        for i in 0..n {
            for c in 0..3 {
                let plain = out[i * 3 + c];
                let corrected = (pixels[i * 3 + c].max(0.0).powf(e[c]) / top).clamp(0.0, 1.0);
                out[i * 3 + c] = plain + (corrected - plain) * k;
            }
        }
        out
    }

    /// A film whose blue share grows with density is neutral through its curve.
    #[test]
    fn a_curve_makes_a_curved_neutral_ramp_neutral() {
        let (w, h) = (200, 4);
        // The scene's red is 0.885 of green, so the red share is given to match it.
        let shares = with_film(positive_params(ImageType::Kodachrome, 1.0), Some([0.885, 1.0, 0.687]));
        let px = curved_ramp(w, h, CURVE);
        let on = super::normalise_positive(&px, &with_curve(shares.clone(), Some(CURVE)));
        for p in on.chunks_exact(3) {
            assert!((p[0] - p[1]).abs() < 1e-3 && (p[2] - p[1]).abs() < 1e-3, "cast left: {p:?}");
        }
        // The same scene with the one share and no curve keeps its cast.
        let off = super::normalise_positive(&px, &shares);
        let cast = off.chunks_exact(3).map(|p| (p[0] - p[1]).abs().max((p[2] - p[1]).abs())).fold(0.0f32, f32::max);
        assert!(cast > 0.02, "test image has no cast without the curve: {cast}");
    }

    /// A curve that is a straight line through the built-in share is that share.
    #[test]
    fn a_straight_curve_matches_the_one_share() {
        let px = curved_ramp(200, 4, FilmCurve { blue: [0.687, 0.0], top: 1.8, black: None });
        let plain = super::normalise_positive(&px, &positive_params(ImageType::Kodachrome, 1.0));
        let line = super::normalise_positive(&px, &with_curve(positive_params(ImageType::Kodachrome, 1.0), Some(FilmCurve { blue: [0.687, 0.0], top: 1.8, black: None })));
        for (a, b) in plain.iter().zip(&line) {
            assert!((a - b).abs() < 1e-5, "{a} vs {b}");
        }
    }

    /// With no curve the output is what it was before curves, bit for bit.
    #[test]
    fn none_is_bit_for_bit_the_plain_correction() {
        let px = curved_ramp(200, 4, CURVE);
        for k in [0.0, 0.5, 1.0] {
            let p = positive_params(ImageType::Kodachrome, k);
            assert_eq!(bits(&super::normalise_positive(&px, &p)), bits(&plain_kodachrome(&px, &p)), "cast removal {k}");
        }
        let shares = with_film(positive_params(ImageType::Kodachrome, 1.0), Some([0.8, 1.0, 0.6]));
        assert_eq!(bits(&super::normalise_positive(&px, &shares)), bits(&plain_kodachrome(&px, &shares)));
    }

    /// An invalid curve is ignored: it renders exactly like `None`.
    #[test]
    fn an_invalid_curve_renders_like_none() {
        let px = curved_ramp(200, 4, CURVE);
        let none = bits(&super::normalise_positive(&px, &positive_params(ImageType::Kodachrome, 1.0)));
        for bad in [FilmCurve::none(), FilmCurve { blue: [0.9, -0.3], top: 1.8, black: None }, FilmCurve { blue: [f32::NAN, 0.1], top: 1.8, black: None }] {
            let got = super::normalise_positive(&px, &with_curve(positive_params(ImageType::Kodachrome, 1.0), Some(bad)));
            assert_eq!(bits(&got), none, "{bad:?}");
        }
    }

    /// A curve only applies with cast removal on Kodachrome.
    #[test]
    fn a_curve_is_ignored_without_cast_removal_or_on_other_films() {
        let px = curved_ramp(200, 4, CURVE);
        let zero = positive_params(ImageType::Kodachrome, 0.0);
        assert_eq!(bits(&super::normalise_positive(&px, &with_curve(zero.clone(), Some(CURVE)))), bits(&super::normalise_positive(&px, &zero)));
        let pos = positive_params(ImageType::Positive, 1.0);
        assert_eq!(bits(&super::normalise_positive(&px, &with_curve(pos.clone(), Some(CURVE)))), bits(&super::normalise_positive(&px, &pos)));
    }
}

#[cfg(test)]
mod crosstalk_tests {
    use super::*;
    use crate::params::*;
    use nv_film::FilmProfile;

    fn params(m: [[f32; 3]; 3]) -> ProcessParams {
        let mut profile = FilmProfile::identity();
        profile.crosstalk = m;
        ProcessParams {
            image_type: ImageType::ColourNegative,
            profile,
            conversion: ConversionParams {
                film_base: Some([1.0; 3]),
                exposure: 0.0,
                tolerance: 0.0016,
                auto_ccr: true,
                cast_removal: 0.0,
                d_max: Some([1.0; 3]),
                cast_fit: Some([[0.0, 1.0]; 3]),
                region: None,
                positive_range: None,
                film_density: None,
                film_curve: None,
            },
            tone: ToneParams::default(),
            deconv: crate::deconv::DeconvParams::default(),
            dust: Default::default(),
            detail: Default::default(),
            colour: Default::default(),
            input: None,
            look: 1,
        }
    }

    #[test]
    fn a_matrix_removes_leaked_density() {
        // Red carries 0.4 density; the dyes leak 0.25 of it into green.
        let t = [10f32.powf(-0.4), 10f32.powf(-0.1), 1.0];
        let plain = convert_negative(&t, 1, 1, &params(IDENTITY));
        let m = [[1.0, 0.0, 0.0], [-0.25, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let fixed = convert_negative(&t, 1, 1, &params(m));
        assert!(plain[1] > 0.0);
        assert!(fixed[1].abs() < 1e-4, "green should lose all its density: {:?}", fixed);
        assert_eq!(plain[0], fixed[0]);
    }

    #[test]
    fn a_few_hot_pixels_do_not_set_a_positives_range() {
        let mut p = params(IDENTITY);
        p.image_type = ImageType::Positive;
        // 100 000 pixels in [0, 0.2], then 5 specks (0.005%) at 0.66.
        let mut px: Vec<f32> = (0..100_000).flat_map(|i| [0.2 * i as f32 / 99_999.0; 3]).collect();
        for i in 1..=5 {
            px[i * 3000..i * 3000 + 3].fill(0.66);
        }
        let (min, max) = positive_range(&px, &p);
        assert!(min.iter().all(|&m| m < 0.001), "{min:?}");
        assert!(max.iter().all(|&m| (0.19..=0.2).contains(&m)), "{max:?}");
        // The same picture without the specks gives the same range.
        let clean: Vec<f32> = (0..100_000).flat_map(|i| [0.2 * i as f32 / 99_999.0; 3]).collect();
        let (_, max2) = positive_range(&clean, &p);
        assert!((max[0] - max2[0]).abs() < 0.001);
    }
}
