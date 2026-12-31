//! What look version 1 renders (`nv_process::LOOK_VERSION`).
//!
//! Rolls record the version they were made with, so these numbers are what
//! saved rolls look like. They are generated from a synthetic scan built here,
//! not from the photographs. If one of them changes, a change to the pipeline
//! has altered the picture for the same settings: raise `LOOK_VERSION` and
//! keep the old behaviour for version 1 instead.

use nv_film::FilmProfile;
use nv_image::FrameBuf;
use nv_process::{ImageType, InputProfile, ProcessParams, Proxy, ToneParams, auto_tone, default_params_for, render};

const W: usize = 48;
const H: usize = 32;
/// Film base for the negatives, set explicitly so the estimate plays no part.
const BASE: [f32; 3] = [0.6, 0.32, 0.18];
/// Evenly spread output pixels compared per render.
const SAMPLES: usize = 24;
const TOLERANCE: i32 = 1;
const TONE_TOLERANCE: f32 = 1e-3;

const WHY: &str = "version 1 is what saved rolls were made with; raise LOOK_VERSION and keep this result instead of changing these numbers.";

/// Density of the scene per channel: a neutral ramp, three coloured patches
/// and a smooth gradient. No randomness, so every run sees the same scan.
fn density(x: usize, y: usize) -> [f32; 3] {
    let fx = x as f32 / (W - 1) as f32;
    if y < 8 {
        let d = 0.1 + 1.6 * fx;
        [d, d, d]
    } else if y < 20 {
        match x / 16 {
            0 => [1.2, 0.8, 0.3],
            1 => [0.4, 1.2, 1.1],
            _ => [1.0, 0.4, 1.1],
        }
    } else {
        let fy = (y - 20) as f32 / 11.0;
        [0.3 + 0.9 * fx + 0.3 * fy, 0.3 + 0.6 * fx + 0.3 * fy, 0.3 + 0.35 * fx + 0.3 * fy]
    }
}

/// A 16-bit RGB scan of the scene. A negative transmits `BASE * 10^-d`, a slide
/// `0.9 * 10^-d`. Samples are in host byte order, as SANE delivers them.
fn scan(negative: bool) -> FrameBuf {
    let mut raw = FrameBuf::new(W as u32, Some(H as u32), 16, 3);
    let mut bytes = Vec::with_capacity(W * H * 6);
    for y in 0..H {
        for x in 0..W {
            let d = density(x, y);
            for c in 0..3 {
                let t = if negative { BASE[c] } else { 0.9 } * 10f32.powf(-d[c]);
                let v = (t.clamp(0.0, 1.0) * 65535.0 + 0.5) as u16;
                bytes.extend_from_slice(&v.to_ne_bytes());
            }
        }
    }
    raw.append(&bytes);
    raw
}

struct Case {
    name: &'static str,
    negative: bool,
    params: ProcessParams,
}

fn with_base(mut p: ProcessParams) -> ProcessParams {
    p.conversion.film_base = Some(BASE);
    p
}

fn cases() -> Vec<Case> {
    let slide = || default_params_for(&FilmProfile::generic_positive());
    let kodachrome = |cast_removal: f32| {
        let mut p = slide();
        p.image_type = ImageType::Kodachrome;
        p.conversion.cast_removal = cast_removal;
        p
    };
    let scanner = InputProfile {
        name: "pinned".into(),
        matrix: [[1.0, 0.02, 0.0], [0.0, 0.98, 0.02], [0.0, 0.0, 1.0]],
        trc: [vec![0.0, 0.5, 1.0], vec![0.0, 0.5, 1.0], vec![0.0, 0.5, 1.0]],
    };
    let mut profiled = kodachrome(1.0);
    profiled.input = Some(scanner);
    vec![
        Case { name: "colour negative", negative: true, params: with_base(default_params_for(&FilmProfile::generic_colour_negative())) },
        Case { name: "b&w negative", negative: true, params: with_base(default_params_for(&FilmProfile::generic_bw())) },
        Case { name: "positive", negative: false, params: with_base(slide()) },
        Case { name: "kodachrome, cast removal 1.0", negative: false, params: with_base(kodachrome(1.0)) },
        Case { name: "kodachrome, cast removal 0.5", negative: false, params: with_base(kodachrome(0.5)) },
        Case { name: "kodachrome, scanner profile", negative: false, params: with_base(profiled) },
    ]
}

/// The `SAMPLES` pixels spread evenly over the picture, in order.
fn sampled(rgb: &[u8]) -> [[u8; 3]; SAMPLES] {
    std::array::from_fn(|k| {
        let p = k * (W * H - 1) / (SAMPLES - 1);
        [rgb[p * 3], rgb[p * 3 + 1], rgb[p * 3 + 2]]
    })
}

/// The auto tone's points, midtone and balance, which are what auto levels decides.
fn tone_values(t: &ToneParams) -> [f32; 6] {
    [t.black_point, t.white_point, t.midtone, t.balance[0], t.balance[1], t.balance[2]]
}

/// Pinned output of one case: default tone, then auto tone, then auto tone's values.
struct Pin {
    name: &'static str,
    default: [[u8; 3]; SAMPLES],
    auto: [[u8; 3]; SAMPLES],
    auto_tone: [f32; 6],
}

#[rustfmt::skip]
const PINS: [Pin; 6] = [
    Pin {
        name: "colour negative",
        default: [[0, 52, 52], [65, 181, 181], [243, 248, 248], [0, 99, 99], [153, 227, 227], [255, 255, 255], [0, 245, 236], [174, 87, 241], [226, 197, 75], [0, 245, 236], [174, 87, 241], [226, 197, 75], [174, 87, 241], [226, 197, 75], [0, 245, 236], [197, 201, 144], [0, 130, 114], [145, 193, 148], [0, 118, 117], [100, 183, 156], [230, 224, 182], [66, 170, 158], [199, 219, 185], [254, 243, 211]],
        auto: [[0, 4, 4], [23, 93, 93], [234, 239, 239], [0, 17, 17], [115, 176, 176], [255, 255, 255], [0, 197, 190], [62, 24, 92], [157, 136, 48], [0, 197, 190], [62, 24, 92], [157, 136, 48], [62, 24, 92], [157, 136, 48], [0, 197, 190], [134, 137, 95], [0, 36, 29], [83, 114, 85], [0, 27, 26], [45, 96, 80], [190, 184, 148], [20, 78, 72], [153, 169, 141], [240, 229, 199]],
        auto_tone: [0.002442599, 0.98876405, 0.4, 1.0, 1.0, 1.0],
    },
    Pin {
        name: "b&w negative",
        default: [[44, 44, 44], [165, 165, 165], [247, 247, 247], [88, 88, 88], [216, 216, 216], [255, 255, 255], [218, 218, 218], [139, 139, 139], [199, 199, 199], [218, 218, 218], [139, 139, 139], [199, 199, 199], [139, 139, 139], [199, 199, 199], [218, 218, 218], [199, 199, 199], [116, 116, 116], [183, 183, 183], [106, 106, 106], [170, 170, 170], [224, 224, 224], [155, 155, 155], [215, 215, 215], [243, 243, 243]],
        auto: [[3, 3, 3], [84, 84, 84], [238, 238, 238], [13, 13, 13], [169, 169, 169], [255, 255, 255], [174, 174, 174], [52, 52, 52], [138, 138, 138], [174, 174, 174], [52, 52, 52], [138, 138, 138], [52, 52, 52], [138, 138, 138], [174, 174, 174], [138, 138, 138], [30, 30, 30], [111, 111, 111], [21, 21, 21], [91, 91, 91], [186, 186, 186], [70, 70, 70], [167, 167, 167], [230, 230, 230]],
        auto_tone: [0.0019540791, 0.98876405, 0.4, 1.0, 1.0, 1.0],
    },
    Pin {
        name: "positive",
        default: [[255, 255, 255], [130, 130, 130], [49, 49, 49], [191, 191, 191], [92, 92, 92], [14, 14, 14], [186, 67, 78], [90, 186, 78], [67, 117, 207], [186, 67, 78], [90, 186, 78], [67, 117, 207], [90, 186, 78], [67, 117, 207], [186, 67, 78], [80, 114, 148], [155, 167, 178], [96, 122, 148], [175, 176, 177], [111, 129, 146], [65, 94, 121], [130, 139, 146], [77, 99, 120], [33, 67, 97]],
        auto: [[255, 255, 255], [114, 114, 114], [11, 11, 11], [214, 214, 214], [61, 61, 61], [0, 0, 0], [143, 49, 59], [93, 189, 80], [54, 96, 171], [143, 49, 59], [93, 189, 80], [54, 96, 171], [93, 189, 80], [54, 96, 171], [143, 49, 59], [61, 88, 115], [158, 171, 182], [78, 101, 122], [185, 187, 188], [95, 111, 126], [41, 61, 81], [117, 125, 133], [53, 69, 84], [11, 29, 46]],
        auto_tone: [0.0122129945, 0.66731805, 0.6308365, 1.0, 1.0, 1.0],
    },
    Pin {
        name: "kodachrome, cast removal 1.0",
        default: [[250, 255, 238], [122, 135, 93], [54, 66, 29], [183, 193, 159], [88, 101, 59], [36, 48, 16], [177, 80, 48], [86, 188, 48], [67, 123, 177], [177, 80, 48], [86, 188, 48], [67, 123, 177], [86, 188, 48], [67, 123, 177], [177, 80, 48], [77, 120, 111], [146, 170, 144], [91, 128, 111], [166, 178, 142], [104, 135, 109], [65, 102, 84], [122, 143, 109], [75, 107, 83], [44, 80, 63]],
        auto: [[252, 255, 240], [106, 117, 80], [23, 30, 10], [201, 212, 174], [60, 70, 39], [7, 12, 2], [136, 60, 35], [87, 190, 49], [53, 100, 145], [136, 60, 35], [87, 190, 49], [53, 100, 145], [87, 190, 49], [53, 100, 145], [136, 60, 35], [59, 94, 86], [146, 171, 144], [74, 105, 90], [173, 186, 148], [88, 114, 93], [43, 70, 57], [108, 128, 97], [52, 77, 59], [21, 43, 33]],
        auto_tone: [0.006839277, 0.6756229, 0.6209011, 1.0, 1.0, 1.0],
    },
    Pin {
        name: "kodachrome, cast removal 0.5",
        default: [[253, 255, 247], [126, 133, 114], [51, 58, 40], [187, 192, 176], [90, 97, 78], [27, 35, 15], [181, 74, 65], [88, 187, 65], [67, 120, 193], [181, 74, 65], [88, 187, 65], [67, 120, 193], [88, 187, 65], [67, 120, 193], [181, 74, 65], [79, 117, 131], [150, 169, 162], [93, 125, 131], [170, 177, 161], [107, 132, 130], [65, 98, 105], [126, 141, 130], [76, 103, 104], [39, 74, 82]],
        auto: [[254, 255, 248], [110, 115, 98], [18, 21, 13], [208, 213, 195], [61, 66, 52], [1, 2, 0], [140, 55, 48], [90, 190, 67], [53, 98, 158], [140, 55, 48], [90, 190, 67], [53, 98, 158], [90, 190, 67], [53, 98, 158], [140, 55, 48], [60, 91, 102], [152, 171, 164], [76, 103, 107], [179, 186, 169], [91, 113, 111], [42, 66, 71], [113, 127, 116], [53, 73, 73], [17, 37, 41]],
        auto_tone: [0.009281876, 0.6712262, 0.62513584, 1.0, 1.0, 1.0],
    },
    Pin {
        name: "kodachrome, scanner profile",
        default: [[222, 220, 220], [117, 116, 116], [56, 56, 56], [168, 166, 166], [87, 86, 86], [40, 40, 40], [162, 68, 76], [88, 160, 76], [69, 108, 179], [162, 68, 76], [88, 160, 76], [69, 108, 179], [88, 160, 76], [69, 108, 179], [162, 68, 76], [78, 103, 130], [137, 146, 155], [90, 110, 130], [154, 153, 154], [102, 115, 129], [67, 87, 109], [117, 123, 129], [76, 92, 108], [48, 68, 89]],
        auto: [[255, 255, 255], [112, 111, 111], [11, 10, 10], [212, 211, 211], [60, 59, 59], [0, 0, 0], [132, 54, 60], [101, 182, 87], [61, 96, 161], [132, 54, 60], [101, 182, 87], [61, 96, 161], [101, 182, 87], [61, 96, 161], [132, 54, 60], [65, 86, 109], [157, 168, 178], [80, 98, 116], [184, 183, 184], [95, 108, 121], [45, 59, 75], [116, 122, 129], [55, 67, 79], [18, 28, 39]],
        auto_tone: [0.026380068, 0.49242795, 0.6204353, 1.0, 1.0, 1.0],
    },
];

fn check_pixels(name: &str, what: &str, got: &[[u8; 3]; SAMPLES], want: &[[u8; 3]; SAMPLES]) {
    for k in 0..SAMPLES {
        for c in 0..3 {
            let diff = got[k][c] as i32 - want[k][c] as i32;
            assert!(diff.abs() <= TOLERANCE, "{name}, {what}: sample {k} channel {c} is {}, pinned {}. {WHY}", got[k][c], want[k][c]);
        }
    }
}

fn check_tone(name: &str, got: &[f32; 6], want: &[f32; 6]) {
    for i in 0..6 {
        assert!((got[i] - want[i]).abs() <= TONE_TOLERANCE, "{name}, auto tone value {i} is {}, pinned {}. {WHY}", got[i], want[i]);
    }
}

#[test]
fn version_one_renders_as_it_did() {
    let cases = cases();
    assert_eq!(cases.len(), PINS.len());
    for (case, pin) in cases.iter().zip(&PINS) {
        assert_eq!(case.name, pin.name);
        let raw = scan(case.negative);
        let proxy = Proxy::from_raw(&raw, usize::MAX);

        let got = sampled(&render(&proxy, &case.params));
        check_pixels(case.name, "default tone", &got, &pin.default);

        let tone = auto_tone(&proxy, &case.params);
        check_tone(case.name, &tone_values(&tone), &pin.auto_tone);
        let mut auto = case.params.clone();
        auto.tone = tone;
        let got = sampled(&render(&proxy, &auto));
        check_pixels(case.name, "auto tone", &got, &pin.auto);
    }
}
