//! The colour a film gives its slides, measured from the slides themselves.
//!
//! [`measure_slide`] reads one slide's red and blue density as shares of its
//! green. [`combine`] takes the median over a group of slides, which is the
//! film's colour for a roll, and names the slides that disagree with it.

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
}
