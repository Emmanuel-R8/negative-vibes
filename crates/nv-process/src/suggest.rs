//! What the application may offer to correct, found in the picture itself.
//!
//! Nothing here changes a picture: [`suggest`] says what looks worth doing and
//! [`accept_colour`] / [`crate::auto_tone`] do it when someone agrees.

use crate::params::{ImageType, ProcessParams, ToneParams};
use crate::{Proxy, conversion, tone};

/// At or under this [`film_score`] a slide carries Kodachrome's cast.
///
/// Measured on an OpticFilm 8200i: eight 1969 Kodachromes score 1.46 to 1.60 as
/// scanned and 1.82 to 2.04 corrected, and a Fuji Provia IT8 target 1.95.
const KODACHROME_AT_MOST: f32 = 1.7;
/// At or over this it does not. Between the two nothing is said.
const ORDINARY_AT_LEAST: f32 = 1.8;
/// Mean change in encoded luminance (0 to 1) that auto levels must make to be
/// worth offering: about 13 of 255 levels.
const NOTICEABLE: f32 = 0.05;
/// How far from grey, red and blue together as a share of green, a profile may
/// leave Kodachrome's greys and still count as made for it.
const PROFILE_TOLERANCE: f32 = 0.25;
/// About how many pixels are looked at.
const SAMPLES: usize = 60_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColourFix {
    /// The slide has Kodachrome's cast and nothing is taking it out.
    CorrectKodachrome,
    /// The film type says Kodachrome and the picture does not.
    NotKodachrome,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Suggestion {
    pub colour: Option<ColourFix>,
    /// The levels were never set, and auto levels would visibly change them.
    pub levels: bool,
}

impl Suggestion {
    pub fn is_empty(self) -> bool {
        self == Suggestion::default()
    }
}

/// Red density over green plus blue density over green, each the median over
/// the picture. Two for a film whose channels agree. A blue scene lowers one
/// and raises the other, so the sum moves much less with the subject than
/// either does. `None` when too little of the picture can be measured.
fn film_score(pixels: &[[f32; 3]]) -> Option<f32> {
    let luma = |p: &[f32; 3]| 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2];
    // Near zero is scanner noise, and near clear film a density ratio means nothing.
    let mut usable: Vec<&[f32; 3]> = pixels.iter().filter(|p| p.iter().all(|v| *v > 0.0005 && *v < 1.0) && p[1] < 0.8).collect();
    if usable.len() < 1000 {
        return None;
    }
    usable.sort_unstable_by(|a, b| luma(a).total_cmp(&luma(b)));
    let cut = usable.len() / 50;
    let inner = &usable[cut..usable.len() - cut];
    let ratio = |c: usize| {
        let mut v: Vec<f32> = inner.iter().map(|p| p[c].ln() / p[1].ln()).collect();
        let mid = v.len() / 2;
        *v.select_nth_unstable_by(mid, f32::total_cmp).1
    };
    Some(ratio(0) + ratio(2))
}

/// An even sample of the picture inside its border (or its region).
fn sample(pixels: &[f32], w: usize, h: usize, region: Option<[f32; 4]>) -> Vec<[f32; 3]> {
    let (x0, x1, y0, y1) = conversion::interior(w, h, region.or(Some([0.0, 0.0, 1.0, 1.0])));
    let step = (((x1 - x0) * (y1 - y0)) as f64 / SAMPLES as f64).sqrt().ceil().max(1.0) as usize;
    let mut out = Vec::new();
    for y in (y0..y1).step_by(step) {
        for x in (x0..x1).step_by(step) {
            let i = (y * w + x) * 3;
            out.push([pixels[i], pixels[i + 1], pixels[i + 2]]);
        }
    }
    out
}

/// Whether a scanner profile was made for this film: Kodachrome's greys, put
/// through it, come out grey. Asked of the profile and not of the picture,
/// because a profile for another film clips the shadows of a dark slide and
/// what is left scores like an ordinary one (two of the eight slides).
fn neutralises_kodachrome(profile: &crate::InputProfile) -> bool {
    let mut greys: Vec<f32> = (1..=12).flat_map(|i| conversion::KODACHROME_DENSITY.map(|d| (i as f32 * 0.05).powf(d))).collect();
    let n = greys.len() as f32 / 3.0;
    profile.apply(&mut greys);
    let off: f32 = greys.chunks_exact(3).map(|p| ((p[0] - p[1]).abs() + (p[2] - p[1]).abs()) / p[1].max(0.01)).sum();
    off / n < PROFILE_TOLERANCE
}

fn colour_fix(proxy: &Proxy, params: &ProcessParams) -> Option<ColourFix> {
    if !params.image_type.is_positive() {
        return None;
    }
    let raw = sample(&proxy.pixels, proxy.width, proxy.height, params.conversion.region);
    let score = film_score(&raw)?;
    let kodachrome = params.image_type == ImageType::Kodachrome;
    if score <= KODACHROME_AT_MOST {
        return match &params.input {
            // A profile made from a Kodachrome target takes the cast out by
            // itself; one made from another film leaves it in.
            Some(profile) => (!neutralises_kodachrome(profile)).then_some(ColourFix::CorrectKodachrome),
            // A strength someone chose is theirs; only none at all is a gap.
            None => (!kodachrome || params.conversion.cast_removal <= 0.0).then_some(ColourFix::CorrectKodachrome),
        };
    }
    (kodachrome && params.input.is_none() && score >= ORDINARY_AT_LEAST).then_some(ColourFix::NotKodachrome)
}

/// `params` with the colour suggestion taken up.
pub fn accept_colour(params: &ProcessParams, fix: ColourFix) -> ProcessParams {
    let mut p = params.clone();
    match fix {
        ColourFix::CorrectKodachrome => {
            p.image_type = ImageType::Kodachrome;
            p.input = None;
            // A strength someone chose stays; none at all would correct nothing.
            if p.conversion.cast_removal <= 0.0 {
                p.conversion.cast_removal = 1.0;
            }
        }
        ColourFix::NotKodachrome => p.image_type = ImageType::Positive,
    }
    p
}

/// What is worth offering for this picture as it stands. Runs in a fraction of
/// a render: dust removal and deblurring are left out of the measurement.
pub fn suggest(proxy: &Proxy, params: &ProcessParams) -> Suggestion {
    if proxy.is_empty() {
        return Suggestion::default();
    }
    let colour = colour_fix(proxy, params);
    // Levels someone has touched are left alone.
    let levels = params.tone == ToneParams::default() && {
        let mut p = colour.map_or_else(|| params.clone(), |fix| accept_colour(params, fix));
        p.dust.mode = crate::DustMode::Off;
        p.deconv.strength = 0.0;
        let auto = crate::auto_tone(proxy, &p);
        let converted = crate::convert(proxy, &p);
        let before: Vec<f32> = sample(&converted, proxy.width, proxy.height, p.conversion.region).into_iter().flatten().collect();
        let after = tone::apply_tone(&before, &auto);
        let encoded = |v: &[f32]| crate::srgb_oetf(0.2126 * v[0] + 0.7152 * v[1] + 0.0722 * v[2]);
        let n = (before.len() / 3).max(1) as f32;
        let change = before.chunks_exact(3).zip(after.chunks_exact(3)).map(|(a, b)| (encoded(a) - encoded(b)).abs()).sum::<f32>() / n;
        change > NOTICEABLE
    };
    Suggestion { colour, levels }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nv_film::FilmProfile;

    const W: usize = 240;
    const H: usize = 160;

    /// A picture with neutrals, a blue half and an ochre part, as a film whose
    /// channels agree would record it, then through `slopes` of density.
    fn proxy(slopes: [f32; 3]) -> Proxy {
        let mut buf = nv_image::FrameBuf::new(W as u32, Some(H as u32), 16, 3);
        let mut bytes = Vec::new();
        for y in 0..H {
            for x in 0..W {
                let g = 0.01 * 60f32.powf(x as f32 / W as f32);
                let tint = match y * 4 / H {
                    0 | 1 => [0.8, 1.0, 1.35],
                    2 => [1.4, 1.0, 0.7],
                    _ => [1.0; 3],
                };
                for c in 0..3 {
                    let v = (g * tint[c]).min(0.95).powf(slopes[c]);
                    bytes.extend_from_slice(&((v * 65535.0) as u16).to_ne_bytes());
                }
            }
        }
        buf.append(&bytes);
        Proxy::from_raw(&buf, usize::MAX)
    }

    fn params(kind: ImageType) -> ProcessParams {
        let mut p = crate::default_params_for(&FilmProfile::generic_positive());
        p.image_type = kind;
        p
    }

    const CAST: [f32; 3] = [0.888, 1.0, 0.687];
    const EVEN: [f32; 3] = [1.0; 3];

    #[test]
    fn a_kodachrome_set_as_an_ordinary_slide_is_noticed() {
        let p = proxy(CAST);
        assert_eq!(suggest(&p, &params(ImageType::Positive)).colour, Some(ColourFix::CorrectKodachrome));
        // Set right, there is nothing left to say.
        assert_eq!(suggest(&p, &params(ImageType::Kodachrome)).colour, None);
    }

    #[test]
    fn an_ordinary_slide_is_not_called_kodachrome() {
        let p = proxy(EVEN);
        assert_eq!(suggest(&p, &params(ImageType::Positive)).colour, None);
        assert_eq!(suggest(&p, &params(ImageType::Kodachrome)).colour, Some(ColourFix::NotKodachrome));
    }

    #[test]
    fn a_profile_that_leaves_the_cast_in_is_noticed_and_one_that_removes_it_is_not() {
        let p = proxy(CAST);
        let curve = |e: f32| (0..256).map(|i| (i as f32 / 255.0).powf(e)).collect::<Vec<f32>>();
        let profile =
            |e: [f32; 3]| crate::InputProfile { name: "test".into(), matrix: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], trc: [curve(e[0]), curve(e[1]), curve(e[2])] };
        let mut q = params(ImageType::Kodachrome);
        q.input = Some(profile([1.0; 3]));
        assert_eq!(suggest(&p, &q).colour, Some(ColourFix::CorrectKodachrome));
        q.input = Some(profile([1.0 / CAST[0], 1.0, 1.0 / CAST[2]]));
        assert_eq!(suggest(&p, &q).colour, None);
    }

    /// The Provia profile of the scans this was measured on, and a slide so
    /// dark that the profile clips most of its shadows.
    #[test]
    fn a_provia_profile_on_a_dark_kodachrome_is_noticed() {
        let line: Vec<f32> = (0..256).map(|i| (i as f32 / 255.0 - 0.012).max(0.0)).collect();
        let provia = crate::InputProfile {
            name: "it8-E130102".into(),
            matrix: [[2.158, -0.252, -0.253], [-0.203, 1.919, -0.01], [-0.041, -0.375, 2.48]],
            trc: [line.clone(), line.clone(), line],
        };
        assert!(!neutralises_kodachrome(&provia));
        let mut dark = proxy(CAST);
        dark.pixels.iter_mut().for_each(|v| *v = v.powf(1.4));
        let mut q = params(ImageType::Kodachrome);
        q.input = Some(provia);
        assert_eq!(suggest(&dark, &q).colour, Some(ColourFix::CorrectKodachrome));
    }

    #[test]
    fn a_strength_someone_chose_is_left_alone_and_none_at_all_is_not() {
        let p = proxy(CAST);
        let mut q = params(ImageType::Kodachrome);
        q.conversion.cast_removal = 0.4;
        assert_eq!(suggest(&p, &q).colour, None);
        q.conversion.cast_removal = 0.0;
        assert_eq!(suggest(&p, &q).colour, Some(ColourFix::CorrectKodachrome));
    }

    #[test]
    fn accepting_keeps_a_strength_someone_chose() {
        let mut q = params(ImageType::Positive);
        for (had, gets) in [(0.0, 1.0), (0.4, 0.4), (1.0, 1.0)] {
            q.conversion.cast_removal = had;
            assert_eq!(accept_colour(&q, ColourFix::CorrectKodachrome).conversion.cast_removal, gets);
        }
    }

    #[test]
    fn negatives_get_no_colour_suggestion() {
        for kind in [ImageType::ColourNegative, ImageType::BwNegative] {
            assert_eq!(suggest(&proxy(CAST), &params(kind)).colour, None);
        }
    }

    #[test]
    fn once_taken_up_there_is_nothing_more_to_suggest() {
        for (slopes, kind) in [(CAST, ImageType::Positive), (EVEN, ImageType::Kodachrome)] {
            let p = proxy(slopes);
            let before = params(kind);
            let s = suggest(&p, &before);
            let mut after = accept_colour(&before, s.colour.unwrap());
            after.tone = crate::auto_tone(&p, &after);
            assert!(suggest(&p, &after).is_empty(), "{kind:?}: {:?}", suggest(&p, &after));
        }
    }

    #[test]
    fn levels_someone_set_are_not_questioned() {
        let p = proxy(CAST);
        let mut q = params(ImageType::Kodachrome);
        assert!(suggest(&p, &q).levels, "the test picture needs its levels set");
        q.tone.midtone = 1.1;
        assert!(!suggest(&p, &q).levels);
    }

    #[test]
    fn too_little_picture_says_nothing() {
        let mut buf = nv_image::FrameBuf::new(96, Some(64), 8, 3);
        buf.append(&[0; 96 * 64 * 3]);
        let p = Proxy::from_raw(&buf, usize::MAX);
        assert!(suggest(&p, &params(ImageType::Kodachrome)).is_empty());
    }
}
