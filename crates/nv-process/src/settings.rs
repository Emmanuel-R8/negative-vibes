//! Settings that live in `roll.json`: every field optional, so the same
//! struct serves as the roll's defaults and as a frame's overrides
//! (DESIGN.md §6.1). A frame's effective parameters are the defaults, then
//! the roll's settings, then the frame's own.

use serde::{Deserialize, Serialize};

use crate::params::{ImageType, ProcessParams, ToneParams};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The [`crate::LOOK_VERSION`] these settings were made with.
    pub look: Option<u32>,
    pub image_type: Option<ImageType>,
    /// Film profile id.
    pub profile: Option<String>,
    /// The whole film profile as it was when chosen. Editing or deleting a user
    /// profile later must not change a saved picture, so the look carries its
    /// own copy. Without it, `profile` is looked up in the library.
    pub film: Option<nv_film::FilmProfile>,
    pub film_base: Option<[f32; 3]>,
    pub d_max: Option<[f32; 3]>,
    pub cast_fit: Option<[[f32; 2]; 3]>,
    /// Kodachrome's red and blue shares, measured from a roll's slides.
    pub film_density: Option<[f32; 3]>,
    /// Kodachrome's blue curve, fitted from a roll's slides. [`FilmCurve::none`]
    /// means "no curve", so taking one off is recorded.
    pub film_curve: Option<crate::film_colour::FilmCurve>,
    pub exposure: Option<f32>,
    pub cast_removal: Option<f32>,
    pub black_point: Option<f32>,
    pub white_point: Option<f32>,
    pub midtone: Option<f32>,
    pub contrast: Option<f32>,
    pub balance: Option<[f32; 3]>,
    pub curves: Option<crate::curves::Curves>,
    pub dust_mode: Option<crate::dust::DustMode>,
    pub dust_detection: Option<u8>,
    pub dust_method: Option<crate::dust::DustMethod>,
    pub dust_defect: Option<crate::dust::DefectType>,
    /// Brush strokes belong to one frame's picture: they are always a frame's
    /// own, whatever scope an edit was made in.
    pub dust_exclude: Option<Vec<crate::dust::Stroke>>,
    pub dust_include: Option<Vec<crate::dust::Stroke>>,
    /// How much of the scanner's measured blur to undo, in percent. The
    /// resolution it is matched against is not here: that belongs to the
    /// scan, not to a look, and a look copied onto a frame scanned at some
    /// other resolution must not carry the wrong one with it.
    pub deconv_strength: Option<f32>,
    pub usm_enabled: Option<bool>,
    pub usm_amount: Option<f32>,
    pub usm_radius: Option<f32>,
    pub usm_threshold: Option<u8>,
    pub noise: Option<crate::detail::NoiseLevel>,
    pub local_contrast: Option<f32>,
    /// Even out a slide lit in two ways, as far as it needs.
    pub light_balance: Option<bool>,
    pub saturation: Option<f32>,
    pub acr: Option<f32>,
    pub wheel: Option<[[f32; 2]; 3]>,
    pub selective: Option<[[f32; 3]; 6]>,
    pub grey_enabled: Option<bool>,
    pub grey_weights: Option<[f32; 3]>,
    pub input: Option<crate::input::InputProfile>,
}

macro_rules! each_field {
    ($m:ident) => {
        $m!(
            look,
            image_type,
            profile,
            film,
            film_base,
            d_max,
            cast_fit,
            film_density,
            film_curve,
            exposure,
            cast_removal,
            black_point,
            white_point,
            midtone,
            contrast,
            balance,
            curves,
            dust_mode,
            dust_detection,
            dust_method,
            dust_defect,
            dust_exclude,
            dust_include,
            deconv_strength,
            usm_enabled,
            usm_amount,
            usm_radius,
            usm_threshold,
            noise,
            local_contrast,
            light_balance,
            saturation,
            acr,
            wheel,
            selective,
            grey_enabled,
            grey_weights,
            input
        )
    };
}

impl Settings {
    pub fn is_empty(&self) -> bool {
        *self == Settings::default()
    }

    /// Put these settings on top of `p`.
    pub fn apply_to(&self, p: &mut ProcessParams) {
        if let Some(v) = self.look {
            p.look = v;
        }
        if let Some(v) = self.image_type {
            p.image_type = v;
        }
        // The copy saved with the settings wins when it is the profile named
        // here, or when none is named. Otherwise the id is looked up, so a
        // hand-written id still finds its profile.
        match (&self.film, &self.profile) {
            (Some(film), named) if named.as_ref().is_none_or(|id| *id == film.id) => p.profile = film.clone(),
            _ => {
                if let Some(id) = &self.profile
                    && let Some(profile) = nv_film::find_profile(id)
                {
                    p.profile = profile;
                }
            }
        }
        if let Some(v) = self.film_base {
            p.conversion.film_base = Some(v);
        }
        if let Some(v) = self.d_max {
            p.conversion.d_max = Some(v);
        }
        if let Some(v) = self.cast_fit {
            p.conversion.cast_fit = Some(v);
        }
        if let Some(v) = self.film_density {
            p.conversion.film_density = Some(v);
        }
        if let Some(v) = self.film_curve {
            // The stored "none" is how taking the curve off is recorded.
            p.conversion.film_curve = (v != crate::film_colour::FilmCurve::none()).then_some(v);
        }
        if let Some(v) = self.exposure {
            p.conversion.exposure = v;
        }
        if let Some(v) = self.cast_removal {
            p.conversion.cast_removal = v;
        }
        if let Some(v) = self.black_point {
            p.tone.black_point = v;
        }
        if let Some(v) = self.white_point {
            p.tone.white_point = v;
        }
        if let Some(v) = self.midtone {
            p.tone.midtone = v;
        }
        if let Some(v) = self.contrast {
            p.tone.contrast = v;
        }
        if let Some(v) = self.balance {
            p.tone.balance = v;
        }
        if let Some(v) = &self.curves {
            p.tone.curves = v.clone();
        }
        if let Some(v) = self.dust_mode {
            p.dust.mode = v;
        }
        if let Some(v) = self.dust_detection {
            p.dust.detection = v;
        }
        if let Some(v) = self.dust_method {
            p.dust.method = v;
        }
        if let Some(v) = self.dust_defect {
            p.dust.defect = v;
        }
        if let Some(v) = &self.dust_exclude {
            p.dust.exclude = v.clone();
        }
        if let Some(v) = &self.dust_include {
            p.dust.include = v.clone();
        }
        if let Some(v) = self.deconv_strength {
            p.deconv.strength = v;
        }
        if let Some(v) = self.usm_enabled {
            p.detail.usm.enabled = v;
        }
        if let Some(v) = self.usm_amount {
            p.detail.usm.amount = v;
        }
        if let Some(v) = self.usm_radius {
            p.detail.usm.radius = v;
        }
        if let Some(v) = self.usm_threshold {
            p.detail.usm.threshold = v;
        }
        if let Some(v) = self.noise {
            p.detail.noise = v;
        }
        if let Some(v) = self.local_contrast {
            p.detail.local_contrast = v;
        }
        if let Some(v) = self.light_balance {
            p.detail.light_balance = v;
        }
        if let Some(v) = self.saturation {
            p.colour.saturation = v;
        }
        if let Some(v) = self.acr {
            p.colour.acr = v;
        }
        if let Some(v) = self.wheel {
            p.colour.wheel = v;
        }
        if let Some(v) = self.selective {
            p.colour.selective = v;
        }
        if let Some(v) = self.grey_enabled {
            p.colour.grey.enabled = v;
        }
        if let Some(v) = self.grey_weights {
            p.colour.grey.weights = v;
        }
        if let Some(v) = &self.input {
            p.input = (!v.is_none()).then(|| v.clone());
        }
    }

    /// The fields that differ between `old` and `new`.
    pub fn diff(old: &ProcessParams, new: &ProcessParams) -> Settings {
        fn ch<T: PartialEq + Copy>(a: T, b: T) -> Option<T> {
            (a != b).then_some(b)
        }
        fn chf(a: f32, b: f32) -> Option<f32> {
            ((a - b).abs() > 1e-6).then_some(b)
        }
        fn ch3(a: [f32; 3], b: [f32; 3]) -> Option<[f32; 3]> {
            // Spin rows show three decimals; anything finer is rounding.
            a.iter().zip(&b).any(|(x, y)| (x - y).abs() > 5e-4).then_some(b)
        }
        // A changed profile is carried whole, not only by id: the id alone
        // would not reproduce an edited user profile, nor a deleted one.
        let profile_changed = old.profile != new.profile;
        Settings {
            look: ch(old.look, new.look),
            image_type: ch(old.image_type, new.image_type),
            profile: profile_changed.then(|| new.profile.id.clone()),
            film: profile_changed.then(|| new.profile.clone()),
            film_base: match (old.conversion.film_base, new.conversion.film_base) {
                (Some(a), Some(b)) => ch3(a, b),
                (None, Some(b)) => Some(b),
                _ => None,
            },
            d_max: match (old.conversion.d_max, new.conversion.d_max) {
                (Some(a), Some(b)) => ch3(a, b),
                (None, Some(b)) => Some(b),
                _ => None,
            },
            cast_fit: (old.conversion.cast_fit != new.conversion.cast_fit).then_some(new.conversion.cast_fit).flatten(),
            // Going back to the built-in shares is recorded as those shares, not
            // as nothing: an absent value means "not set here", so a roll or a
            // frame that had set its own could not be taken back otherwise. The
            // two render the same.
            film_density: (old.conversion.film_density != new.conversion.film_density).then(|| new.conversion.film_density.unwrap_or(crate::conversion::KODACHROME_DENSITY)),
            // No curve is recorded as the sentinel, for the same reason as the shares.
            film_curve: (old.conversion.film_curve != new.conversion.film_curve).then(|| new.conversion.film_curve.unwrap_or(crate::film_colour::FilmCurve::none())),
            exposure: chf(old.conversion.exposure, new.conversion.exposure),
            cast_removal: chf(old.conversion.cast_removal, new.conversion.cast_removal),
            black_point: chf(old.tone.black_point, new.tone.black_point),
            white_point: chf(old.tone.white_point, new.tone.white_point),
            midtone: chf(old.tone.midtone, new.tone.midtone),
            contrast: chf(old.tone.contrast, new.tone.contrast),
            balance: ch3(old.tone.balance, new.tone.balance),
            curves: (old.tone.curves != new.tone.curves).then(|| new.tone.curves.clone()),
            dust_mode: ch(old.dust.mode, new.dust.mode),
            dust_detection: ch(old.dust.detection, new.dust.detection),
            dust_method: ch(old.dust.method, new.dust.method),
            dust_defect: ch(old.dust.defect, new.dust.defect),
            dust_exclude: (old.dust.exclude != new.dust.exclude).then(|| new.dust.exclude.clone()),
            dust_include: (old.dust.include != new.dust.include).then(|| new.dust.include.clone()),
            deconv_strength: chf(old.deconv.strength, new.deconv.strength),
            usm_enabled: ch(old.detail.usm.enabled, new.detail.usm.enabled),
            usm_amount: chf(old.detail.usm.amount, new.detail.usm.amount),
            usm_radius: chf(old.detail.usm.radius, new.detail.usm.radius),
            usm_threshold: ch(old.detail.usm.threshold, new.detail.usm.threshold),
            noise: ch(old.detail.noise, new.detail.noise),
            local_contrast: chf(old.detail.local_contrast, new.detail.local_contrast),
            light_balance: ch(old.detail.light_balance, new.detail.light_balance),
            saturation: chf(old.colour.saturation, new.colour.saturation),
            acr: chf(old.colour.acr, new.colour.acr),
            wheel: ch(old.colour.wheel, new.colour.wheel),
            selective: ch(old.colour.selective, new.colour.selective),
            grey_enabled: ch(old.colour.grey.enabled, new.colour.grey.enabled),
            grey_weights: ch3(old.colour.grey.weights, new.colour.grey.weights),
            // Every field here is "not set" when absent, so taking the profile
            // off needs a value of its own to be told from never touching it.
            input: (old.input != new.input).then(|| new.input.clone().unwrap_or_else(crate::InputProfile::none)),
        }
    }

    /// Split the brush strokes off: a roll's defaults never hold them.
    pub fn take_strokes(&mut self) -> Settings {
        Settings { dust_exclude: self.dust_exclude.take(), dust_include: self.dust_include.take(), ..Default::default() }
    }

    /// Take every field `other` sets.
    pub fn merge(&mut self, other: &Settings) {
        macro_rules! m { ($($f:ident),*) => { $( if other.$f.is_some() { self.$f = other.$f.clone(); } )* }; }
        each_field!(m);
    }

    /// Forget every field `other` sets.
    pub fn clear(&mut self, other: &Settings) {
        macro_rules! m { ($($f:ident),*) => { $( if other.$f.is_some() { self.$f = None; } )* }; }
        each_field!(m);
    }
}

/// The three looks the guided flow offers after the automatic one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    Lighter,
    Neutral,
    Warmer,
}

impl Look {
    pub const ALL: [Look; 3] = [Look::Lighter, Look::Neutral, Look::Warmer];

    pub fn name(self) -> &'static str {
        match self {
            Look::Lighter => "Lighter",
            Look::Neutral => "Neutral",
            Look::Warmer => "Warmer",
        }
    }

    /// What this look changes, on top of the automatic conversion.
    pub fn settings(self) -> Settings {
        match self {
            Look::Lighter => Settings { exposure: Some(0.4), ..Default::default() },
            Look::Neutral => Settings { exposure: Some(0.0), balance: Some([1.0, 1.0, 1.0]), ..Default::default() },
            Look::Warmer => Settings { balance: Some([1.06, 1.0, 0.93]), ..Default::default() },
        }
    }
}

/// Default tone, for resets.
pub fn default_tone() -> ToneParams {
    ToneParams::default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::default_params_for;
    use nv_film::builtin_profiles;

    fn base() -> ProcessParams {
        default_params_for(&builtin_profiles()[0])
    }

    /// Taking a scanner profile off is an edit like any other: it was dropped
    /// on the way to `roll.json`, so the profile was back at the next reload
    /// and in every export.
    #[test]
    fn taking_a_scanner_profile_off_is_kept() {
        let mut with = crate::default_params_for(&nv_film::FilmProfile::generic_positive());
        with.input =
            Some(crate::InputProfile { name: "it8".into(), matrix: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], trc: [vec![0.0, 1.0], vec![0.0, 1.0], vec![0.0, 1.0]] });
        let without = ProcessParams { input: None, ..with.clone() };
        let diff = Settings::diff(&with, &without);
        assert!(!diff.is_empty(), "the edit was lost");
        let saved: Settings = serde_json::from_str(&serde_json::to_string(&diff).unwrap()).unwrap();
        // A frame without a profile, on a roll that has one.
        let mut p = with.clone();
        saved.apply_to(&mut p);
        assert_eq!(p.input, None);
        // And back on again.
        Settings::diff(&without, &with).apply_to(&mut p);
        assert_eq!(p.input, with.input);
    }

    #[test]
    fn diff_then_apply_reproduces_the_edit() {
        let old = base();
        let mut new = old.clone();
        new.conversion.exposure = 0.7;
        new.tone.black_point = 0.1;
        new.tone.balance = [1.1, 1.0, 0.9];
        new.profile = builtin_profiles()[3].clone();
        let d = Settings::diff(&old, &new);
        assert_eq!(d.exposure, Some(0.7));
        assert_eq!(d.black_point, Some(0.1));
        assert!(d.white_point.is_none() && d.midtone.is_none() && d.image_type.is_none());
        let mut back = old.clone();
        d.apply_to(&mut back);
        assert_eq!(back.conversion.exposure, 0.7);
        assert_eq!(back.tone.balance, [1.1, 1.0, 0.9]);
        assert_eq!(back.profile.id, new.profile.id);
    }

    /// Shares measured from a roll's slides are recorded and come back on apply.
    #[test]
    fn film_density_round_trips_through_diff_and_apply() {
        let old = base();
        let mut new = old.clone();
        new.conversion.film_density = Some([0.85, 1.0, 0.72]);
        let d = Settings::diff(&old, &new);
        assert_eq!(d.film_density, Some([0.85, 1.0, 0.72]));
        let mut back = old.clone();
        d.apply_to(&mut back);
        assert_eq!(back.conversion.film_density, Some([0.85, 1.0, 0.72]));
    }

    /// Going from the measured shares back to the built-in ones is an edit, and
    /// it is recorded as the built-in values, which render the same.
    #[test]
    fn going_back_to_the_built_in_shares_is_recorded() {
        let mut old = base();
        old.conversion.film_density = Some([0.85, 1.0, 0.72]);
        let new = base();
        let d = Settings::diff(&old, &new);
        assert!(!d.is_empty(), "the edit was lost");
        assert_eq!(d.film_density, Some(crate::conversion::KODACHROME_DENSITY));
        let mut p = old.clone();
        d.apply_to(&mut p);
        assert_eq!(p.conversion.film_density.unwrap_or(crate::conversion::KODACHROME_DENSITY), crate::conversion::KODACHROME_DENSITY);
    }

    /// A film curve is recorded, saved and applied like the shares.
    #[test]
    fn film_curve_round_trips_through_json_diff_and_apply() {
        let curve = crate::film_colour::FilmCurve { blue: [0.6, 0.15], top: 1.8, black: None };
        let old = base();
        let mut new = old.clone();
        new.conversion.film_curve = Some(curve);
        let d = Settings::diff(&old, &new);
        assert_eq!(d.film_curve, Some(curve));
        let saved: Settings = serde_json::from_str(&serde_json::to_string(&d).unwrap()).unwrap();
        assert_eq!(saved, d);
        let mut back = old.clone();
        saved.apply_to(&mut back);
        assert_eq!(back.conversion.film_curve, Some(curve));
    }

    /// Going from a curve back to none is an edit: it is recorded as the
    /// sentinel, which apply turns into no curve.
    #[test]
    fn going_back_to_no_curve_is_recorded_and_applied() {
        let curve = crate::film_colour::FilmCurve { blue: [0.6, 0.15], top: 1.8, black: None };
        let mut old = base();
        old.conversion.film_curve = Some(curve);
        let d = Settings::diff(&old, &base());
        assert!(!d.is_empty(), "the edit was lost");
        assert_eq!(d.film_curve, Some(crate::film_colour::FilmCurve::none()));
        let mut p = old.clone();
        d.apply_to(&mut p);
        assert_eq!(p.conversion.film_curve, None);
    }

    /// A frame's curve wins over the roll's, and a frame's "none" wins over a roll's curve.
    #[test]
    fn a_frames_film_curve_wins_over_the_roll_including_none() {
        let roll_curve = crate::film_colour::FilmCurve { blue: [0.6, 0.15], top: 1.8, black: None };
        let frame_curve = crate::film_colour::FilmCurve { blue: [0.7, 0.05], top: 1.5, black: None };
        let roll = Settings { film_curve: Some(roll_curve), ..Default::default() };
        let mut p = base();
        roll.apply_to(&mut p);
        Settings { film_curve: Some(frame_curve), ..Default::default() }.apply_to(&mut p);
        assert_eq!(p.conversion.film_curve, Some(frame_curve));
        Settings { film_curve: Some(crate::film_colour::FilmCurve::none()), ..Default::default() }.apply_to(&mut p);
        assert_eq!(p.conversion.film_curve, None);
    }

    /// Settings and conversions written before curves have no field: they read as not set.
    #[test]
    fn json_without_the_curve_reads_as_not_set() {
        let s: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(s.film_curve, None);
        let mut v = serde_json::to_value(&base().conversion).unwrap();
        v.as_object_mut().unwrap().remove("film_curve");
        let c: crate::params::ConversionParams = serde_json::from_value(v).unwrap();
        assert_eq!(c.film_curve, None);
    }

    #[test]
    fn a_frames_film_density_wins_over_the_roll() {
        let roll = Settings { film_density: Some([0.85, 1.0, 0.72]), ..Default::default() };
        let frame = Settings { film_density: Some([0.9, 1.0, 0.7]), ..Default::default() };
        let mut p = base();
        roll.apply_to(&mut p);
        frame.apply_to(&mut p);
        assert_eq!(p.conversion.film_density, Some([0.9, 1.0, 0.7]));
    }

    /// Roll files written before the field existed have no `film_density`: they read as not set.
    #[test]
    fn json_without_the_field_reads_as_not_set() {
        let s: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(s.film_density, None);
        let mut v = serde_json::to_value(&base().conversion).unwrap();
        v.as_object_mut().unwrap().remove("film_density");
        let c: crate::params::ConversionParams = serde_json::from_value(v).unwrap();
        assert_eq!(c.film_density, None);
    }

    #[test]
    fn no_change_is_an_empty_diff() {
        assert!(Settings::diff(&base(), &base()).is_empty());
    }

    #[test]
    fn frame_overrides_win_over_roll_settings() {
        let roll = Settings { exposure: Some(1.0), black_point: Some(0.05), ..Default::default() };
        let frame = Settings { exposure: Some(-0.5), ..Default::default() };
        let mut p = base();
        roll.apply_to(&mut p);
        frame.apply_to(&mut p);
        assert_eq!((p.conversion.exposure, p.tone.black_point), (-0.5, 0.05));
    }

    #[test]
    fn merge_and_clear_are_inverse_on_the_fields_touched() {
        let mut s = Settings { exposure: Some(1.0), midtone: Some(1.2), ..Default::default() };
        let d = Settings { exposure: Some(2.0), contrast: Some(0.3), ..Default::default() };
        s.merge(&d);
        assert_eq!((s.exposure, s.midtone, s.contrast), (Some(2.0), Some(1.2), Some(0.3)));
        s.clear(&d);
        assert_eq!((s.exposure, s.midtone, s.contrast), (None, Some(1.2), None));
    }

    #[test]
    fn json_round_trip_keeps_only_what_is_set() {
        let s = Settings { image_type: Some(ImageType::Positive), film_base: Some([0.6, 0.3, 0.2]), ..Default::default() };
        let json = serde_json::to_string(&s).unwrap();
        let back: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(s, back);
        assert!(serde_json::from_str::<Settings>("{}").unwrap().is_empty());
    }

    #[test]
    fn looks_change_what_they_say_and_neutral_undoes_the_others() {
        let mut p = base();
        let plain = p.clone();
        Look::Lighter.settings().apply_to(&mut p);
        assert!(p.conversion.exposure > plain.conversion.exposure);
        Look::Warmer.settings().apply_to(&mut p);
        assert!(p.tone.balance[0] > p.tone.balance[2]);
        Look::Neutral.settings().apply_to(&mut p);
        assert_eq!((p.conversion.exposure, p.tone.balance), (plain.conversion.exposure, plain.tone.balance));
    }

    #[test]
    fn colour_settings_round_trip_through_a_diff() {
        let base = base();
        let mut edited = base.clone();
        edited.colour.saturation = 0.3;
        edited.colour.acr = 40.0;
        edited.colour.wheel[2] = [0.2, -0.4];
        edited.colour.selective[4] = [0.1, -0.3, 0.5];
        edited.colour.grey.enabled = true;
        edited.colour.grey.weights = crate::GREY_PRESETS[1].1;
        let s = Settings::diff(&base, &edited);
        let mut out = base.clone();
        s.apply_to(&mut out);
        assert_eq!(out.colour, edited.colour);
        assert!(Settings::diff(&base, &base).is_empty());
        let back: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back, s);
    }

    /// A profile the library does not hold: what a roll keeps once the user
    /// profile it was made with has been deleted.
    fn embedded_profile() -> nv_film::FilmProfile {
        let mut p = nv_film::FilmProfile::identity();
        p.id = "embedded-only".into();
        p.name = "Embedded only".into();
        p.gamma = [1.1, 1.0, 0.9];
        p
    }

    #[test]
    fn a_missing_look_reads_as_version_one_and_round_trips() {
        let mut json = serde_json::to_value(base()).unwrap();
        json.as_object_mut().unwrap().remove("look");
        let old: ProcessParams = serde_json::from_value(json).unwrap();
        assert_eq!(old.look, 1);
        let mut newer = base();
        newer.look = 3;
        let back: ProcessParams = serde_json::from_str(&serde_json::to_string(&newer).unwrap()).unwrap();
        assert_eq!(back.look, 3);
    }

    #[test]
    fn look_version_is_diffed_and_applied() {
        let old = base();
        let mut new = old.clone();
        new.look = 2;
        let d = Settings::diff(&old, &new);
        assert_eq!(d.look, Some(2));
        assert!(Settings::diff(&old, &old).look.is_none());
        let mut out = old.clone();
        d.apply_to(&mut out);
        assert_eq!(out.look, 2);
        let back: Settings = serde_json::from_str(&serde_json::to_string(&d).unwrap()).unwrap();
        assert_eq!(back, d);
    }

    #[test]
    fn a_changed_profile_with_the_same_id_is_carried_in_full() {
        let old = base();
        let mut new = old.clone();
        new.profile.gamma = [1.2, 1.0, 0.8];
        let d = Settings::diff(&old, &new);
        assert_eq!(d.profile.as_deref(), Some(old.profile.id.as_str()));
        assert_eq!(d.film.as_ref(), Some(&new.profile));
        let mut out = old.clone();
        d.apply_to(&mut out);
        assert_eq!(out.profile, new.profile);
        let back: Settings = serde_json::from_str(&serde_json::to_string(&d).unwrap()).unwrap();
        assert_eq!(back, d);
    }

    #[test]
    fn an_embedded_film_unknown_to_the_library_is_used() {
        let film = embedded_profile();
        let mut with_id = base();
        Settings { profile: Some(film.id.clone()), film: Some(film.clone()), ..Default::default() }.apply_to(&mut with_id);
        assert_eq!(with_id.profile, film);
        let mut alone = base();
        Settings { film: Some(film.clone()), ..Default::default() }.apply_to(&mut alone);
        assert_eq!(alone.profile, film);
    }

    #[test]
    fn a_file_with_only_an_id_still_resolves_through_the_library() {
        let target = builtin_profiles()[3].clone();
        let mut p = base();
        Settings { profile: Some(target.id.clone()), ..Default::default() }.apply_to(&mut p);
        assert_eq!(p.profile, target);
    }

    #[test]
    fn an_id_that_differs_from_an_embedded_film_uses_the_id() {
        let target = builtin_profiles()[3].clone();
        let mut p = base();
        Settings { profile: Some(target.id.clone()), film: Some(embedded_profile()), ..Default::default() }.apply_to(&mut p);
        assert_eq!(p.profile, target);
    }

    /// A frame's profile over a roll's embedded one resolves to the frame's,
    /// whether the frame carries its own copy or only an id, and whether the
    /// roll's settings are applied under it or merged with it.
    #[test]
    fn a_frame_profile_wins_over_an_embedded_roll_profile() {
        let roll_film = embedded_profile();
        let roll = Settings { profile: Some(roll_film.id.clone()), film: Some(roll_film.clone()), ..Default::default() };
        let target = builtin_profiles()[3].clone();
        let frame_full = Settings { profile: Some(target.id.clone()), film: Some(target.clone()), ..Default::default() };
        let frame_id = Settings { profile: Some(target.id.clone()), ..Default::default() };
        for frame in [&frame_full, &frame_id] {
            let mut applied = base();
            roll.apply_to(&mut applied);
            frame.apply_to(&mut applied);
            assert_eq!(applied.profile, target, "applied in turn");
            let mut merged = roll.clone();
            merged.merge(frame);
            let mut p = base();
            merged.apply_to(&mut p);
            assert_eq!(p.profile, target, "merged");
        }
    }
}
