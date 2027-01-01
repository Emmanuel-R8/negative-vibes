//! Balancing light and dark areas (DESIGN.md §7.11): a picture lit in two ways,
//! a doorway in the sun seen from a dark corridor, has no one brightness curve
//! that shows both.
//!
//! The picture's log light is split by a guided filter (He, Sun and Tang 2013)
//! into its lighting, which is smooth but keeps its edges, and the detail on
//! top. The lighting is compressed towards the middle and the detail is left
//! as it is. The filter's coefficients are kept on a small grid and spread over
//! the pixels (its "fast" form), so a tile, the loupe and the preview all use
//! what was measured once on the whole picture.

use crate::detail::Placement;

/// Cells along the longer side of the grid.
const CELLS: usize = 192;
/// Reach of the filter, as a share of the longer side.
const REACH: f32 = 0.04;
/// A variation in light smaller than this (in stops, squared) is detail.
const DETAIL: f32 = 0.9;
/// The darkest light told apart, in linear light: 1/4096.
const FLOOR: f32 = 1.0 / 4096.0;
/// What the lighting is pulled towards: middle grey.
const MIDDLE: f32 = 0.18;
/// How strongly the lighting is pulled there. The pull fades to nothing at
/// white and at [`BLACK`] stops under the middle, so white things stay white
/// and black ones black. Under 1, or darker could come out lighter.
const PULL: f32 = 0.7;
const BLACK: f32 = 8.0;
/// Stops between the two kinds of light where balancing starts, and where it is
/// whole. Of 39 Kodachromes, a sunlit doorway seen from a dark passage has 6.1
/// and a bright sky under a shaded roof 5.3; the other 37 have 4.7 or less.
const ORDINARY: f32 = 4.8;
const TWO_LIGHTS: f32 = 5.3;

/// The lighting of one picture, and how far to even it out.
#[derive(Debug, Clone, PartialEq)]
pub struct LightMap {
    w: usize,
    h: usize,
    /// Slope and offset of the lighting against log light, per cell.
    fit: Vec<[f32; 2]>,
    /// The part of the scan it was measured on, in scan pixels: left, top, width, height.
    area: [f32; 4],
    /// 0 leaves the picture alone, 1 is the most.
    strength: f32,
}

fn luminance(p: &[f32]) -> f32 {
    0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2]
}

/// Mean over a square of `2r + 1` cells, clipped at the edges.
fn box_mean(v: &[f32], w: usize, h: usize, r: usize) -> Vec<f32> {
    let line = |src: &[f32], n: usize, at: &dyn Fn(usize) -> usize, out: &mut [f32]| {
        let mut sum = vec![0f64; n + 1];
        for i in 0..n {
            sum[i + 1] = sum[i] + f64::from(src[at(i)]);
        }
        for i in 0..n {
            let (a, b) = (i.saturating_sub(r), (i + r + 1).min(n));
            out[at(i)] = ((sum[b] - sum[a]) / (b - a) as f64) as f32;
        }
    };
    let (mut rows, mut out) = (vec![0f32; w * h], vec![0f32; w * h]);
    for y in 0..h {
        line(v, w, &|x| y * w + x, &mut rows);
    }
    for x in 0..w {
        line(&rows, h, &|y| y * w + x, &mut out);
    }
    out
}

/// Mean log light of each cell of a grid over the picture.
fn cells(pixels: &[f32], w: usize, h: usize) -> (usize, usize, Vec<f32>) {
    let long = w.max(h).max(1);
    let cell = long as f32 / CELLS.min(long) as f32;
    let (gw, gh) = (((w as f32 / cell).round() as usize).max(1), ((h as f32 / cell).round() as usize).max(1));
    let (mut sum, mut count) = (vec![0f32; gw * gh], vec![0f32; gw * gh]);
    for (y, row) in pixels.chunks_exact((w * 3).max(1)).take(h).enumerate() {
        for (x, px) in row.chunks_exact(3).enumerate() {
            let g = (y * gh / h) * gw + x * gw / w;
            sum[g] += luminance(px).max(FLOOR).log2();
            count[g] += 1.0;
        }
    }
    (gw, gh, sum.iter().zip(&count).map(|(s, n)| s / n.max(1.0)).collect())
}

/// The guided filter: slope and offset of the lighting against log light.
fn fit(l: &[f32], gw: usize, gh: usize) -> Vec<[f32; 2]> {
    let r = ((gw.max(gh) as f32 * REACH).round() as usize).max(1);
    let mean = |v: &[f32]| box_mean(v, gw, gh, r);
    let (m, sq) = (mean(l), mean(&l.iter().map(|v| v * v).collect::<Vec<_>>()));
    let slope: Vec<f32> = m.iter().zip(&sq).map(|(m, s)| (s - m * m).max(0.0)).map(|var| var / (var + DETAIL)).collect();
    let offset: Vec<f32> = slope.iter().zip(&m).map(|(a, m)| m * (1.0 - a)).collect();
    mean(&slope).into_iter().zip(mean(&offset)).map(|(a, b)| [a, b]).collect()
}

/// The stops between the two kinds of light: Otsu's split, the one that leaves
/// each side most alike, and the distance between the means of the two.
fn apart(mut v: Vec<f32>) -> f32 {
    v.sort_by(f32::total_cmp);
    let n = v.len();
    let total: f64 = v.iter().map(|x| f64::from(*x)).sum();
    let (mut below, mut most, mut stops) = (0f64, 0f64, 0f64);
    for i in 1..n {
        below += f64::from(v[i - 1]);
        let gap = (total - below) / (n - i) as f64 - below / i as f64;
        let between = (i * (n - i)) as f64 * gap * gap;
        if between > most {
            (most, stops) = (between, gap);
        }
    }
    stops as f32
}

/// How far a picture needs its light evened out, 0 to 1. Asked of the film
/// (`converted`, before any levels), so moving the levels does not switch it on
/// or off. `region` is the picture, as fractions: a dark mount is not shade.
pub fn strength(converted: &[f32], w: usize, h: usize, region: [f32; 4]) -> f32 {
    if w < 4 || h < 4 || converted.len() < w * h * 3 {
        return 0.0;
    }
    let (gw, gh, l) = cells(converted, w, h);
    let fit = fit(&l, gw, gh);
    // A little inside the edge, where the mount's shadow falls.
    let span = |a: f32, b: f32, n: usize| {
        let inset = (b - a) / 20.0;
        (((a + inset) * n as f32).ceil() as usize)..(((b - inset) * n as f32) as usize).min(n)
    };
    let across = span(region[0], region[2], gw);
    let lighting = span(region[1], region[3], gh).flat_map(|y| across.clone().map(move |x| y * gw + x)).map(|i| fit[i][0] * l[i] + fit[i][1]).collect();
    ((apart(lighting) - ORDINARY) / (TWO_LIGHTS - ORDINARY)).clamp(0.0, 1.0)
}

impl LightMap {
    /// Measure a toned picture (linear RGB, `w × h × 3`) that sits at `place`.
    pub fn measure(toned: &[f32], w: usize, h: usize, factor: usize, place: Placement, strength: f32) -> Self {
        let f = factor.max(1) as f32;
        let area = [place.origin.0 as f32, place.origin.1 as f32, w as f32 * f, h as f32 * f];
        if strength <= 0.0 {
            return Self { w: 0, h: 0, fit: Vec::new(), area, strength: 0.0 };
        }
        let (gw, gh, l) = cells(toned, w, h);
        Self { w: gw, h: gh, fit: fit(&l, gw, gh), area, strength }
    }

    /// Even out the light of a toned picture, or of a block of it.
    pub fn apply(&self, toned: &mut [f32], w: usize, factor: usize, place: Placement) {
        if self.strength <= 0.0 || w == 0 {
            return;
        }
        let f = factor.max(1) as f32;
        let middle = MIDDLE.log2();
        // Cells either side of a pixel, and how far between them it is.
        let at = |o: usize, i: usize, start: f32, size: f32, n: usize| {
            let g = ((o as f32 - start + (i as f32 + 0.5) * f) / size * n as f32 - 0.5).clamp(0.0, (n - 1) as f32);
            (g as usize, (g as usize + 1).min(n - 1), g.fract())
        };
        let columns: Vec<_> = (0..w).map(|x| at(place.origin.0, x, self.area[0], self.area[2], self.w)).collect();
        for (y, row) in toned.chunks_exact_mut(w * 3).enumerate() {
            let (y0, y1, ty) = at(place.origin.1, y, self.area[1], self.area[3], self.h);
            for (px, &(x0, x1, tx)) in row.chunks_exact_mut(3).zip(&columns) {
                let mix = |k: usize| {
                    let c = |x: usize, y: usize| self.fit[y * self.w + x][k];
                    let (top, low) = (c(x0, y0) * (1.0 - tx) + c(x1, y0) * tx, c(x0, y1) * (1.0 - tx) + c(x1, y1) * tx);
                    top * (1.0 - ty) + low * ty
                };
                let l = luminance(px).max(FLOOR).log2();
                let away = mix(0) * l + mix(1) - middle;
                let end = if away < 0.0 { BLACK } else { -middle };
                let gain = (-away * PULL * (1.0 - away.abs() / end).max(0.0) * self.strength).exp2();
                // Never past white, and all three together, so no colour shifts.
                let top = px[0].max(px[1]).max(px[2]);
                let gain = if gain > 1.0 { gain.min((1.0 / top.max(1e-6)).max(1.0)) } else { gain };
                px.iter_mut().for_each(|v| *v *= gain);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: usize = 300;
    const H: usize = 200;
    const WHOLE: Placement = Placement { origin: (0, 0), full: (W, H) };
    const ALL: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

    /// A bright doorway in a wall, both with fine texture.
    fn doorway(door: f32, wall: f32) -> Vec<f32> {
        (0..W * H)
            .flat_map(|i| {
                let (x, y) = (i % W, i / W);
                let base = if (100..210).contains(&x) && (40..160).contains(&y) { door } else { wall };
                let v = base * if (x / 2 + y / 2) % 2 == 0 { 1.1 } else { 0.9 };
                [v, v * 0.8, v * 0.6]
            })
            .collect()
    }

    fn balanced(mut px: Vec<f32>, strength: f32) -> Vec<f32> {
        LightMap::measure(&px, W, H, 1, WHOLE, strength).apply(&mut px, W, 1, WHOLE);
        px
    }

    fn at(px: &[f32], x: usize, y: usize) -> f32 {
        luminance(&px[(y * W + x) * 3..])
    }

    #[test]
    fn only_a_picture_lit_in_two_ways_is_balanced() {
        assert_eq!(strength(&doorway(0.8, 0.8 / 64.0), W, H, ALL), 1.0);
        assert_eq!(strength(&doorway(0.8, 0.8 / 16.0), W, H, ALL), 0.0);
        assert_eq!(strength(&doorway(0.02, 0.02), W, H, ALL), 0.0, "dark all over is not two lights");
    }

    #[test]
    fn a_dark_mount_is_not_shade() {
        let px: Vec<f32> = (0..W * H).flat_map(|i| if (60..240).contains(&(i % W)) { [0.5; 3] } else { [0.0; 3] }).collect();
        assert_eq!(strength(&px, W, H, ALL), 1.0);
        assert_eq!(strength(&px, W, H, [0.2, 0.0, 0.8, 1.0]), 0.0);
    }

    #[test]
    fn shade_is_lifted_and_white_and_colour_and_texture_stay() {
        let before = doorway(0.5, 0.01);
        let after = balanced(before.clone(), 1.0);
        assert!(at(&after, 40, 100) > 1.5 * at(&before, 40, 100), "the shade was not lifted");
        let texture = |px: &[f32]| at(px, 40, 100) / at(px, 42, 100);
        assert!((texture(&after) / texture(&before) - 1.0).abs() < 0.05, "the texture changed");
        for (a, b) in after.chunks_exact(3).zip(before.chunks_exact(3)) {
            assert!((a[1] / a[0] - b[1] / b[0]).abs() < 1e-3, "the colour shifted");
        }
        let white = balanced(vec![1.0; W * H * 3], 1.0);
        assert!(white.iter().all(|v| (*v - 1.0).abs() < 1e-3), "white did not stay white");
        assert_eq!(balanced(before.clone(), 0.0), before);
    }

    /// More light on the film never comes out darker.
    #[test]
    fn brighter_stays_brighter() {
        let out: Vec<f32> = (0..60).map(|i| balanced(vec![(-(i as f32) / 6.0).exp2(); W * H * 3], 1.0)[0]).collect();
        assert!(out.windows(2).all(|p| p[0] > p[1]), "{out:?}");
    }

    #[test]
    fn a_block_matches_the_whole_picture_even_on_a_cut_map() {
        let px = doorway(0.5, 0.01);
        let map = LightMap::measure(&px, W, H, 2, Placement { origin: (50, 30), full: (900, 700) }, 1.0);
        let mut whole = px.clone();
        map.apply(&mut whole, W, 2, Placement { origin: (50, 30), full: (900, 700) });
        let mut block: Vec<f32> = (20..80).flat_map(|y| px[(y * W + 90) * 3..(y * W + 150) * 3].to_vec()).collect();
        map.apply(&mut block, 60, 2, Placement { origin: (50 + 180, 30 + 40), full: (900, 700) });
        for y in 0..60 {
            for x in 0..60 {
                assert!((at(&whole, 90 + x, 20 + y) - luminance(&block[(y * 60 + x) * 3..])).abs() < 1e-5);
            }
        }
    }
}
