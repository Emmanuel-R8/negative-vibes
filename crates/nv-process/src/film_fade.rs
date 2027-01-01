//! How much colour a Kodachrome has lost, read off the film's own black.
//!
//! Dye that fades takes the same share off every density, so the darkest the
//! film can be gets lighter in step. A roll nearly always has something black
//! in several slides, and the film stops all of them at the same density.
//! How vivid the colours are is no such measure: a dull scene is not a faded
//! one, and on eight slides of Morocco the widest dye spread did not fall when
//! the scans were faded on purpose (DESIGN.md §7.10).

use crate::Proxy;
use crate::{aperture, film_colour};

/// Green density of the black of a Kodachrome that has not faded, on an
/// OpticFilm 8200i: three rolls of 1969 gave 3.05, 3.17 and 3.20, and this is between the
/// two films. It is the film's and not the scanner's, which reads green down to 3.4 and more.
const UNFADED: f32 = 3.12;
/// Slides needed before anything is said.
pub const MIN_SLIDES: usize = 5;
/// The darkest third of the slides must reach the same black to this much,
/// or it is only the darkest thing in each picture.
const AGREE: f32 = 0.3;
/// A loss below this is not told from a difference between two good rolls.
const LEAST: f32 = 0.06;
/// Restore Faded Colour per share of colour lost. 29 slides were faded on
/// purpose: 10% needs 20, 20% needs 40, 30% needs 60 and 40% needs 90.
const SETTING_PER_LOSS: f32 = 200.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Fading {
    /// Fewer than [`MIN_SLIDES`] slides.
    TooFew,
    /// The slides do not share a black.
    Unsure,
    NotFaded,
    /// The share of the colour that is gone, from 0 to 1.
    Faded(f32),
}

impl Fading {
    /// What Restore Faded Colour should be, 0 to 100. Nothing is added to a film
    /// that has not been shown to need it.
    pub fn setting(self) -> f32 {
        match self {
            Fading::Faded(loss) => ((loss * SETTING_PER_LOSS / 5.0).round() * 5.0).clamp(0.0, 100.0),
            _ => 0.0,
        }
    }
}

/// Green density of the darkest 1% of a slide's picture, less a tenth on every side. The mount
/// must stay out: it is darker than the film and never fades.
pub fn slide_black(proxy: &Proxy) -> Option<f32> {
    film_colour::densest(proxy, Some(aperture::picture_region(proxy))).map(|d| d[1])
}

/// What the blacks of a roll's slides say about its film.
pub fn read(blacks: &[f32]) -> Fading {
    let mut b: Vec<f32> = blacks.iter().copied().filter(|v| v.is_finite() && *v > 0.0).collect();
    if b.len() < MIN_SLIDES {
        return Fading::TooFew;
    }
    b.sort_by(|x, y| y.total_cmp(x));
    let darkest = &b[..b.len().div_ceil(3).max(3)];
    if darkest[0] - darkest[darkest.len() - 1] > AGREE {
        return Fading::Unsure;
    }
    let loss = 1.0 - darkest[darkest.len() / 2] / UNFADED;
    if loss < LEAST { Fading::NotFaded } else { Fading::Faded(loss) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The blacks the app measures on the three rolls of 1969.
    const WEDDING: [f32; 21] = [2.94, 2.88, 2.74, 3.02, 3.03, 2.88, 2.81, 3.09, 2.95, 2.93, 2.97, 3.05, 3.11, 2.97, 2.97, 2.96, 2.97, 3.0, 3.01, 2.84, 3.05];
    const MOROCCO: [f32; 8] = [2.95, 3.08, 3.04, 3.17, 2.78, 2.86, 2.62, 3.26];
    const VOYAGE: [f32; 9] = [2.95, 3.04, 3.04, 3.11, 3.24, 2.78, 3.07, 3.2, 3.11];

    fn faded(blacks: &[f32], by: f32) -> Vec<f32> {
        blacks.iter().map(|b| b * (1.0 - by)).collect()
    }

    #[test]
    fn good_rolls_need_nothing() {
        for roll in [&WEDDING[..], &MOROCCO[..], &VOYAGE[..]] {
            assert_eq!(read(roll), Fading::NotFaded);
            assert_eq!(read(roll).setting(), 0.0);
        }
    }

    #[test]
    fn the_same_rolls_faded_on_purpose_are_measured() {
        for roll in [&WEDDING[..], &MOROCCO[..], &VOYAGE[..]] {
            for (by, setting) in [(0.1, 20.0), (0.2, 40.0), (0.3, 60.0), (0.4, 80.0)] {
                let Fading::Faded(loss) = read(&faded(roll, by)) else { panic!("{by} not seen") };
                assert!((loss - by).abs() < 0.03, "{by}: {loss}");
                assert!((read(&faded(roll, by)).setting() - setting).abs() <= 5.0, "{by}: {}", read(&faded(roll, by)).setting());
            }
        }
    }

    #[test]
    fn nothing_is_claimed_without_a_common_black() {
        assert_eq!(read(&WEDDING[..4]), Fading::TooFew);
        assert_eq!(read(&[3.0, 2.95, f32::NAN, 0.0, 2.9, 2.9]), Fading::TooFew, "slides with no reading do not count");
        // Snow and sky: each picture stops at its own darkest thing.
        let bright = read(&[2.5, 2.1, 1.6, 1.4, 1.2, 1.1]);
        assert_eq!((bright, bright.setting()), (Fading::Unsure, 0.0));
    }
}
