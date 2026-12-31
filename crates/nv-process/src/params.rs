use nv_film::FilmProfile;
use serde::{Deserialize, Serialize};

/// The version of what given settings render to. Rolls record the version they
/// were made with, so any change to the pipeline or its defaults that alters the
/// picture for the same settings must raise it and keep the old behaviour for
/// lower versions. Settings without a version were made before it was recorded
/// and mean version 1. No code branches on it yet: only version 1 exists, and a
/// version above this one renders as the newest known.
pub const LOOK_VERSION: u32 = 1;

/// A missing `look` means version 1, never [`LOOK_VERSION`]: whatever was
/// saved before versions existed must keep rendering as it did.
fn default_look() -> u32 {
    1
}

pub use crate::curves::{Curve, Curves};
pub use crate::deconv::DeconvParams;
pub use crate::detail::DetailParams;
pub use crate::dust::DustParams;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ImageType {
    ColourNegative,
    BwNegative,
    Positive,
    /// Kodachrome slides: the positive path, but its dyes are not transparent
    /// to infrared, so the infrared channel cannot find its dust (F§3).
    Kodachrome,
}

impl ImageType {
    /// Whether infrared shows the dust and not the picture, so that dust can
    /// be found in it: colour negatives and E-6 slides, whose dyes let it
    /// through. Kodachrome's cyan dye blocks part of it, and silver all of it.
    pub fn supports_infrared(self) -> bool {
        matches!(self, ImageType::ColourNegative | ImageType::Positive)
    }

    /// Whether an infrared pass is worth keeping with the scan. Kodachrome's
    /// is not used for dust yet, but getting it later would need a rescan.
    pub fn records_infrared(self) -> bool {
        self != ImageType::BwNegative
    }

    /// Slides, which are not inverted.
    pub fn is_positive(self) -> bool {
        matches!(self, ImageType::Positive | ImageType::Kodachrome)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConversionParams {
    /// Override film base [R,G,B] in [0,1]. `None` → auto-estimate from borders.
    pub film_base: Option<[f32; 3]>,
    /// Exposure offset in stops (applied as `2^stops` multiplier on density scale).
    pub exposure: f32,
    /// High-percentile clip fraction for D_max (default 0.0016 = 0.16%).
    pub tolerance: f32,
    /// Apply dye-gamma alignment (CCR) from film profile.
    pub auto_ccr: bool,
    /// Colour cast removal in [0, 1]: how far red and blue are lined up with
    /// green along the picture's own neutral axis (DESIGN.md §7.4 step 5).
    /// On Kodachrome slides it instead undoes the film's fixed per-channel
    /// contrast mismatch and shares one white, see `conversion::normalise_positive`.
    pub cast_removal: f32,
    /// Per-channel `D_max` fixed by roll analysis. `None` measures it on the
    /// picture, which makes every frame of a roll find its own range.
    pub d_max: Option<[f32; 3]>,
    /// `(offset, slope)` of red and blue against green, fixed by roll
    /// analysis. `None` fits it on the picture.
    pub cast_fit: Option<[[f32; 2]; 3]>,
    /// The part of the image that is picture, as fractions `[x0, y0, x1, y1]`
    /// (the frame's crop on a preview that holds several frames). Automatic
    /// measurements look inside it. `None` means the whole image, less its
    /// border.
    pub region: Option<[f32; 4]>,
    /// `(min, max)` per channel that a positive is normalised to, fixed from
    /// the whole picture so tiles of it agree. `None` measures the pixels it is given.
    #[serde(default)]
    pub positive_range: Option<[[f32; 2]; 3]>,
    /// Red and blue density of a Kodachrome as shares of green, measured from a
    /// group of its slides ([`crate::film_colour`]). `None` is the built-in
    /// `KODACHROME_DENSITY` measured on eight Kodachromes.
    #[serde(default)]
    pub film_density: Option<[f32; 3]>,
    /// Blue density of a Kodachrome as a curve of green density, fitted from
    /// slides of one roll ([`crate::film_colour::FilmCurve`]). `None`, or an
    /// invalid curve, uses the one share of `film_density` for blue.
    #[serde(default)]
    pub film_curve: Option<crate::film_colour::FilmCurve>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToneParams {
    /// Output black point in [0,1]. Pixels at or below map to 0.
    pub black_point: f32,
    /// Output white point in [0,1]. Pixels at or above map to 1.
    pub white_point: f32,
    /// Midtone gamma (>1 = brighter midtones). Applied as x^(1/midtone).
    pub midtone: f32,
    /// Contrast boost in [-1, 1]. 0 = none; positive = more contrast.
    pub contrast: f32,
    /// Per-channel gain applied to the converted image before the points
    /// (white balance). The grey pipette sets it.
    pub balance: [f32; 3],
    /// Master and per-channel curves, applied last, in the perceptual encoding.
    pub curves: Curves,
}

impl Default for ToneParams {
    fn default() -> Self {
        Self { black_point: 0.0, white_point: 1.0, midtone: 1.0, contrast: 0.0, balance: [1.0; 3], curves: Curves::default() }
    }
}

/// All adjustable processing parameters for one frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProcessParams {
    pub image_type: ImageType,
    pub profile: FilmProfile,
    pub conversion: ConversionParams,
    pub tone: ToneParams,
    /// Dust removal (stage 2).
    #[serde(default)]
    pub dust: DustParams,
    /// Deconvolution against the scanner's measured spread function (stage 3b),
    /// before conversion because that is where the blur happened.
    #[serde(default)]
    pub deconv: crate::deconv::DeconvParams,
    /// Sharpening and noise reduction (stage 7).
    #[serde(default)]
    pub detail: DetailParams,
    /// Saturation, colour wheel, faded-colour restoration, colour-to-grey (stage 6).
    #[serde(default)]
    pub colour: crate::colour::ColourParams,
    /// The scanner's IT8 profile, for slides (F§11).
    #[serde(default)]
    pub input: Option<crate::input::InputProfile>,
    /// The [`LOOK_VERSION`] these settings render to.
    #[serde(default = "default_look")]
    pub look: u32,
}

impl ProcessParams {
    pub(crate) fn uses_infrared(&self) -> bool {
        self.image_type.supports_infrared() && self.dust.method == crate::DustMethod::Infrared
    }

    /// The render and its tile margins must agree, including for manual repairs.
    pub(crate) fn dust_active(&self, has_ir: bool) -> bool {
        self.dust.mode != crate::DustMode::Off && (self.dust.method == crate::DustMethod::Software || (has_ir && self.uses_infrared()) || !self.dust.include.is_empty())
    }
}
