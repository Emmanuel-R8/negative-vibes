//! The holder's aperture (DESIGN.md §7.9): which part of a scan is picture.
//!
//! The scanner's window is larger than the hole in the film holder, and the
//! frame inside that hole is rarely centred, so a scan carries two kinds of
//! border that are not picture:
//!
//! * the **holder**, an opaque mount that passes no light. On a negative it
//!   inverts to a blown white band.
//! * the **rebate**, the clear film between frames. It passes nearly all of
//!   the light, so it inverts to a solid black band.
//!
//! Both give themselves away without any guess about where the frame ought to
//! be. Measured on a 3600 dpi scan of a colour negative: holder lines pass
//! 0.2-0.5% of what the film base does, while the rebate sits at 97-98% of the
//! base and is flat -- a spread of 0.025 where the picture's lines run 0.070
//! to 0.099.
//!
//! **The holder is judged by its brightest pixels, from the edge in.** The
//! walk starts at the outermost line and stops at the first one that is not
//! border. A line is holder when *almost nothing* on it passes light: no more
//! than a few pixels rise above [`OPAQUE`]. A median or a 90th percentile
//! cannot say that. A night scene with a lit window, or a dark slide with one
//! bright object, has lines where nine pixels in ten are black, and an average
//! calls them mount; the brightest few pixels of the line say otherwise.
//!
//! **Infrared decides where there is some.** It goes through film, however black
//! the picture, and not through the mount. Measured on slides, the mount passes
//! 0.18 to 0.34 of what clear film does and the darkest picture 0.53. Without
//! it a picture that is black along one side reads as mount, and did: one
//! slide lost a quarter of its height.
//!
//! **Flatness alone is not evidence.** A sky or a white wall is a big, even
//! area of the scene, which on a negative is dense and featureless and looks
//! very much like a mount. Testing for it cropped the sky off the tulip
//! fixture. So darkness is judged only against the near-total opacity of the
//! holder, and flatness only ever helps identify the rebate, which has to be
//! clear as well as flat.

use nv_image::{FrameBuf, read_sample};

use crate::Proxy;

/// A pixel passing less than this share of the film base is opaque, as the
/// holder is. The measured margin is a factor of ten either side of it.
const OPAQUE: f32 = 0.03;

/// What the mount can read all the same: stray light in the scanner puts it at
/// 0.006 to 0.008 of full scale. Next to a picture with nothing bright in it
/// that is more than [`OPAQUE`] of the brightest, and the mount was kept. Only
/// used when nothing was found to cut, so that no other cut moves.
const STRAY_LIGHT: f32 = 0.008;

/// A line whose infrared is below this share of clear film's is mount, if it is
/// dark to the eye too: the silver of a black and white negative also stops infrared.
const IR_MOUNT: f32 = 0.42;

/// A line whose infrared is above this is film, however dark it looks.
const IR_FILM: f32 = 0.5;

/// A pixel brighter than this share of the film base is bare film.
const CLEAR: f32 = 0.85;

/// How many pixels of a holder line may rise above [`OPAQUE`]: a hot pixel, a
/// speck of dust on the mount, a few pixels of light leaking round its edge.
/// A share of the line, with [`STRAY_MIN`] as the floor so that a short line
/// still tolerates a few. More than this and the line holds picture.
const STRAY_HOLDER: f32 = 0.001;

/// The fewest stray pixels ever tolerated on a line.
const STRAY_MIN: u32 = 3;

/// A run of picture-like lines narrower than this share of the axis, with
/// border on both sides, is the soft edge of the mount (the dim gradient
/// between the holder and the rebate, which is lit enough to pass for
/// picture), not picture. Measured, it took eleven columns of 864 (1.3%) on the
/// tulip scan at 600 dpi.
const SLIVER: f32 = 0.03;

/// A line whose spread is below this share of the median line's is flat.
/// Only ever applied together with [`CLEAR`].
const FLAT: f32 = 0.5;

/// How far past the edge of the mount the walk for the start of the picture
/// may go, as a share of the axis: the mount's edge is not sharp, and at 3600
/// dpi it took eleven rows to climb from the holder to full brightness.
///
/// A walk that runs to this limit has found no step and is discarded, because
/// the edge it would report is the limit rather than anything measured.
const PENUMBRA: f32 = 0.005;

/// Bins per line histogram.
const BINS: usize = 256;

/// Which way the lines run.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Axis {
    Rows,
    Cols,
}

/// The value at `frac` of a line, from its histogram, in bins.
fn quantile(hist: &[u32], frac: f32) -> f32 {
    let total: u32 = hist.iter().sum();
    if total == 0 {
        return 0.0;
    }
    let target = ((total as f32 * frac) as u32).max(1);
    let mut seen = 0;
    for (b, n) in hist.iter().enumerate() {
        seen += n;
        if seen >= target {
            return b as f32;
        }
    }
    (BINS - 1) as f32
}

/// Somewhere to read the brightest colour of a scan pixel, in `[0, 1]`.
///
/// The same measurement runs on a raw buffer and on the reduced proxy the
/// canvas already holds, so that the editor, the loupe and the export all cut
/// at exactly the same place rather than each measuring for itself.
trait Field {
    fn size(&self) -> (usize, usize);
    fn at(&self, x: usize, y: usize) -> f32;
    /// The infrared there, if the scan has it.
    fn ir(&self, x: usize, y: usize) -> Option<f32>;
}

struct Raw<'a> {
    buf: &'a FrameBuf,
    bps: usize,
    ch: usize,
    colours: usize,
    h: usize,
    scale: f32,
}

impl Field for Raw<'_> {
    fn size(&self) -> (usize, usize) {
        (self.buf.width as usize, self.h)
    }
    fn at(&self, x: usize, y: usize) -> f32 {
        let o = y * self.buf.bytes_per_row + x * self.ch * self.bps;
        let data = self.buf.as_bytes();
        (0..self.colours).map(|c| read_sample(data, o + c * self.bps, self.bps)).max().unwrap_or(0) as f32 / self.scale
    }
    fn ir(&self, x: usize, y: usize) -> Option<f32> {
        let o = y * self.buf.bytes_per_row + (x * self.ch + 3) * self.bps;
        (self.ch == 4).then(|| read_sample(self.buf.as_bytes(), o, self.bps) as f32 / self.scale)
    }
}

impl Field for Proxy {
    fn size(&self) -> (usize, usize) {
        (self.width, self.height)
    }
    fn at(&self, x: usize, y: usize) -> f32 {
        let p = &self.pixels[(y * self.width + x) * 3..][..3];
        p[0].max(p[1]).max(p[2])
    }
    fn ir(&self, x: usize, y: usize) -> Option<f32> {
        self.ir.as_ref().map(|ir| ir[y * self.width + x])
    }
}

/// A histogram of every line along `axis`, over the rectangle `x0..x1`,
/// `y0..y1` of `f`.
fn line_hists(f: &impl Field, (x0, x1): (usize, usize), (y0, y1): (usize, usize), axis: Axis) -> Vec<u32> {
    let n = if axis == Axis::Rows { y1 - y0 } else { x1 - x0 };
    let mut hists = vec![0u32; n * BINS];
    for y in y0..y1 {
        for x in x0..x1 {
            let b = ((f.at(x, y).clamp(0.0, 1.0) * (BINS - 1) as f32) as usize).min(BINS - 1);
            let line = if axis == Axis::Rows { y - y0 } else { x - x0 };
            hists[line * BINS + b] += 1;
        }
    }
    hists
}

/// How many pixels of a line sit above `level`, in bins.
fn count_above(line: &[u32], level: f32) -> u32 {
    line.iter().enumerate().filter(|(b, _)| *b as f32 > level).map(|(_, n)| n).sum()
}

/// Marks as border every run of picture-like lines no longer than `max`
/// that has border on both sides.
fn without_slivers(pic: &mut [bool], max: usize) {
    let n = pic.len();
    let mut i = 0;
    while i < n {
        if !pic[i] {
            i += 1;
            continue;
        }
        let mut j = i;
        while j < n && pic[j] {
            j += 1;
        }
        if i > 0 && j < n && j - i <= max {
            pic[i..j].fill(false);
        }
        i = j;
    }
}

/// What infrared says of every line along `axis`: `Some(true)` for mount,
/// `Some(false)` for film, `None` when it cannot tell. The middle three fifths
/// of a line are read, clear of the mount on the other two sides.
fn mount_by_ir(f: &impl Field, axis: Axis, base: f32) -> Option<Vec<Option<bool>>> {
    f.ir(0, 0)?;
    let (w, h) = f.size();
    let (n, across) = if axis == Axis::Rows { (h, w) } else { (w, h) };
    // A few hundred pixels of a line tell its median.
    let step = (across / 600).max(1);
    let median = |v: &mut Vec<f32>| {
        let mid = v.len() / 2;
        *v.select_nth_unstable_by(mid, f32::total_cmp).1
    };
    let lines: Vec<(f32, f32)> = (0..n)
        .map(|i| {
            let (mut ir, mut seen) = (Vec::new(), Vec::new());
            for k in (across / 5..across * 4 / 5).step_by(step) {
                let (x, y) = if axis == Axis::Rows { (k, i) } else { (i, k) };
                ir.push(f.ir(x, y).unwrap_or(0.0));
                seen.push(f.at(x, y));
            }
            (median(&mut ir), median(&mut seen))
        })
        .collect();
    let mut levels: Vec<f32> = lines.iter().map(|l| l.0).collect();
    levels.sort_by(f32::total_cmp);
    let clear = levels[(levels.len() - 1) * 9 / 10];
    if clear <= 0.0 {
        return None;
    }
    let dark = (OPAQUE * base).max(STRAY_LIGHT) * 1.5;
    Some(
        lines
            .iter()
            .map(|&(ir, seen)| match ir / clear {
                r if r > IR_FILM => Some(false),
                r if r < IR_MOUNT && seen < dark => Some(true),
                _ => None,
            })
            .collect(),
    )
}

/// Where the picture starts and ends along one axis, as offsets into it.
/// A pixel under `floor` (in bins) is opaque whatever the base. `ir` is what
/// infrared says of each line, and overrules how dark it looks.
///
/// Walks in from each end past the holder and the rebate and stops at the
/// first line that is neither. Lines further in are never looked at, so a dark
/// stretch inside the picture cannot be mistaken for a border.
fn span(hists: &[u32], n: usize, base: f32, floor: f32, ir: Option<&[Option<bool>]>) -> (usize, usize) {
    let line = |i: usize| &hists[i * BINS..][..BINS];
    let mid: Vec<f32> = (0..n).map(|i| quantile(line(i), 0.50)).collect();
    let spread: Vec<f32> = (0..n).map(|i| quantile(line(i), 0.90) - quantile(line(i), 0.10)).collect();
    let mut sorted = spread.clone();
    sorted.sort_by(f32::total_cmp);
    let reference = sorted[n / 2];

    // Opaque: all but a few of its pixels are dark. The brightest few pixels
    // decide, not the median or a percentile: those call a dark band of the
    // picture mount as soon as nine pixels in ten of it are black.
    let level = (OPAQUE * base).max(floor);
    let holder = |i: usize| {
        if let Some(mount) = ir.and_then(|v| v[i]) {
            return mount;
        }
        let len: u32 = line(i).iter().sum();
        let stray = ((len as f32 * STRAY_HOLDER) as u32).max(STRAY_MIN);
        count_above(line(i), level) <= stray
    };
    // Bare film: clear, and flat, which a bright scene is not.
    let rebate = |i: usize| mid[i] > CLEAR * base && spread[i] < FLAT * reference;
    let mut pic: Vec<bool> = (0..n).map(|i| !(holder(i) || rebate(i))).collect();
    without_slivers(&mut pic, ((SLIVER * n as f32) as usize).max(1));

    let (Some(i), Some(j)) = (pic.iter().position(|&p| p), pic.iter().rposition(|&p| p)) else {
        // Nothing but border: there is no picture to find, so cut nothing.
        return (0, n.saturating_sub(1));
    };

    // In past the edge of the mount, as far as the picture. A walk that runs
    // to its limit found no step and is thrown away.
    let lim = ((PENUMBRA * n as f32) as usize).max(1);
    let (mut a, mut b) = (i, j);
    while a < i + lim && a < j && spread[a] < FLAT * reference {
        a += 1;
    }
    while b > j.saturating_sub(lim) && b > i && spread[b] < FLAT * reference {
        b -= 1;
    }
    (if a >= i + lim { i } else { a }, if b <= j.saturating_sub(lim) { j } else { b })
}

/// The picture in `f`, as pixels `[x0, y0, x1, y1]`, both ends inclusive.
///
/// Each axis is measured over what the other one kept, because a column that
/// runs through the holder bands above and below the film carries their
/// darkness into its own statistics and stops looking like the bare film it
/// is.
fn window(f: &impl Field) -> Option<[u32; 4]> {
    let (w, h) = f.size();
    let found = window_above(f, 0.0)?;
    if found == [0, 0, w as u32 - 1, h as u32 - 1] { window_above(f, STRAY_LIGHT * (BINS - 1) as f32) } else { Some(found) }
}

fn window_above(f: &impl Field, floor: f32) -> Option<[u32; 4]> {
    let (w, h) = f.size();
    if w < 64 || h < 64 {
        return None;
    }

    // The film base is the clearest film in the scan: the rebate is made of it.
    let whole = line_hists(f, (0, w), (0, h), Axis::Rows);
    let mut all = [0u32; BINS];
    for y in 0..h {
        for (b, n) in all.iter_mut().zip(&whole[y * BINS..][..BINS]) {
            *b += n;
        }
    }
    let base = quantile(&all, 0.995);
    if base <= 0.0 {
        return None;
    }

    let level = base / (BINS - 1) as f32;
    let (rows, cols) = (mount_by_ir(f, Axis::Rows, level), mount_by_ir(f, Axis::Cols, level));
    let (y0, y1) = span(&whole, h, base, floor, rows.as_deref());
    let (cx0, cx1) = span(&line_hists(f, (0, w), (y0, y1 + 1), Axis::Cols), w, base, floor, cols.as_deref());
    let (ry0, ry1) = span(&line_hists(f, (cx0, cx1 + 1), (0, h), Axis::Rows), h, base, floor, rows.as_deref());
    (cx1 > cx0 && ry1 > ry0).then_some([cx0 as u32, ry0 as u32, cx1 as u32, ry1 as u32])
}

/// The picture in a raw scan, as pixels `[x0, y0, x1, y1]`, ends inclusive.
pub fn picture_window(raw: &FrameBuf) -> Option<[u32; 4]> {
    let (bps, ch) = (raw.depth as usize / 8, raw.channels as usize);
    let h = raw.rows_available().min(raw.effective_height()) as usize;
    let scale = if bps == 1 { 255.0 } else { 65535.0 };
    window(&Raw { buf: raw, bps, ch, colours: ch.min(3), h, scale })
}

/// The picture in the scan `p` was reduced from, in that scan's own pixels.
///
/// The canvas already holds this proxy, so the editor pays nothing to ask, and
/// an export that asks the same proxy gets the same answer to the pixel.
pub fn picture_window_of(p: &Proxy) -> Option<[u32; 4]> {
    let [x0, y0, x1, y1] = window(p)?;
    let (fw, fh) = p.full;
    let (ox, oy) = (p.origin.0 as u32, p.origin.1 as u32);
    let f = p.factor as u32;
    let scale = |v: u32, o: u32, end: bool, lim: usize| -> u32 { (o + if end { (v + 1) * f - 1 } else { v * f }).min(lim as u32 - 1) };
    Some([scale(x0, ox, false, fw), scale(y0, oy, false, fh), scale(x1, ox, true, fw), scale(y1, oy, true, fh)])
}

/// The picture in `p` as fractions `[x0, y0, x1, y1]`, for the measurements that
/// take a region; all of it when no border is found.
pub fn picture_region(p: &Proxy) -> [f32; 4] {
    let (w, h) = (p.width as f32, p.height as f32);
    window(p).map_or([0.0, 0.0, 1.0, 1.0], |[x0, y0, x1, y1]| [x0 as f32 / w, y0 as f32 / h, (x1 + 1) as f32 / w, (y1 + 1) as f32 / h])
}

/// `p` without the holder and the rebate.
pub fn cut(p: Proxy) -> Proxy {
    match window(&p) {
        Some([x0, y0, x1, y1]) if (x1 - x0 + 1, y1 - y0 + 1) != (p.width as u32, p.height as u32) => {
            p.cropped(x0 as usize, y0 as usize, (x1 - x0 + 1) as usize, (y1 - y0 + 1) as usize)
        }
        _ => p,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: usize = 200;
    const H: usize = 160;

    /// A 16-bit RGB scan whose transmission at each pixel is `f(x, y)` in
    /// [0, 1].
    fn scan(f: impl Fn(usize, usize) -> f32) -> FrameBuf {
        let mut buf = FrameBuf::new(W as u32, Some(H as u32), 16, 3);
        let mut row = Vec::with_capacity(W * 6);
        for y in 0..H {
            row.clear();
            for x in 0..W {
                let v = ((f(x, y).clamp(0.0, 1.0)) * 65535.0) as u16;
                row.extend_from_slice(&v.to_ne_bytes());
                row.extend_from_slice(&v.to_ne_bytes());
                row.extend_from_slice(&v.to_ne_bytes());
            }
            buf.append(&row);
        }
        buf
    }

    /// Deterministic texture, so a picture line has a spread and a flat one
    /// does not.
    fn grain(x: usize, y: usize) -> f32 {
        let n = (x * 7919 + y * 104_729) % 1000;
        n as f32 / 1000.0
    }

    /// The film base, and so the brightest thing a scan of film holds.
    const BASE: f32 = 0.55;

    #[test]
    fn the_holder_is_cut_off_the_top_and_bottom() {
        let holder = 20;
        let b = scan(|x, y| if y < holder || y >= H - holder { 0.001 } else { 0.10 + 0.30 * grain(x, y) });
        let [x0, y0, x1, y1] = picture_window(&b).expect("a window");
        assert!((y0 as i64 - holder as i64).abs() <= 2, "top edge at {y0}, holder ends at {holder}");
        assert!((y1 as i64 - (H - holder - 1) as i64).abs() <= 2, "bottom edge at {y1}");
        assert_eq!((x0, x1), (0, W as u32 - 1), "nothing to cut across");
    }

    #[test]
    fn the_rebate_is_cut_off_the_side() {
        let edge = 150;
        // Bare film: at the base and flat, where the picture varies.
        let b = scan(|x, y| if x >= edge { BASE } else { 0.10 + 0.30 * grain(x, y) });
        let [_, _, x1, _] = picture_window(&b).expect("a window");
        assert!(((x1 + 1) as i64 - edge as i64).abs() <= 2, "the picture ends at {x1}, the rebate starts at {edge}");
    }

    /// The failure this cost: a sky or a white wall is a big even area of the
    /// scene, which on a negative is dense and featureless and reads very much
    /// like an opaque mount. Judging a line by flatness alone cropped the top
    /// off the tulip fixture -- the building and the sky went with it.
    #[test]
    fn an_even_bright_sky_is_picture_and_is_kept() {
        let sky = 40;
        // Dense (dark) and almost perfectly flat, but nothing like opaque.
        let b = scan(|x, y| if y < sky { 0.080 + 0.0005 * grain(x, y) } else { 0.10 + 0.30 * grain(x, y) });
        let [_, y0, _, y1] = picture_window(&b).expect("a window");
        assert!(y0 <= 2, "the sky was cropped away: the picture starts at {y0}, not 0");
        assert!(y1 >= H as u32 - 3, "the bottom was cropped: ends at {y1}");
    }

    /// The failure of judging a line by its median or its 90th percentile: a
    /// dark band of the picture (a night scene, a slide's black shadow) with a
    /// lit window in it has lines where nine pixels in ten are black, and an
    /// average calls them mount. The window's pixels say it is picture.
    #[test]
    fn a_dark_band_with_a_few_bright_pixels_is_picture_and_is_kept() {
        let dark = 40;
        // One pixel in twelve is lit, 8% of the line; the rest is black.
        let b = scan(|x, y| if y < dark { if x % 12 == 0 { 0.30 } else { 0.004 } } else { 0.10 + 0.30 * grain(x, y) });
        let [_, y0, _, y1] = picture_window(&b).expect("a window");
        assert!(y0 <= 2, "the dark band was cropped away: the picture starts at {y0}, not 0");
        assert!(y1 >= H as u32 - 3, "the bottom was cropped: ends at {y1}");
    }

    /// A hot pixel or a speck of dust on the mount must not hold the holder in.
    #[test]
    fn a_stray_pixel_on_the_holder_does_not_keep_it() {
        let holder = 20;
        let b = scan(|x, y| if y < holder || y >= H - holder { if x == 37 { 1.0 } else { 0.001 } } else { 0.10 + 0.30 * grain(x, y) });
        let [_, y0, _, y1] = picture_window(&b).expect("a window");
        assert!((y0 as i64 - holder as i64).abs() <= 2, "top edge at {y0}, holder ends at {holder}");
        assert!((y1 as i64 - (H - holder - 1) as i64).abs() <= 2, "bottom edge at {y1}");
    }

    /// The mount's soft edge, a short gradient between the holder and the
    /// rebate, is lit and not flat, so on its own it reads as picture. Walking
    /// in from the edge must not stop there and keep the rebate behind it.
    #[test]
    fn the_soft_edge_of_the_mount_does_not_keep_the_rebate() {
        let (edge, soft, holder) = (150, 194, 196);
        let b = scan(|x, y| match x {
            x if x < edge => 0.10 + 0.30 * grain(x, y),
            x if x < soft => BASE,
            x if x < holder => 0.12,
            _ => 0.001,
        });
        let [_, _, x1, _] = picture_window(&b).expect("a window");
        assert!(((x1 + 1) as i64 - edge as i64).abs() <= 2, "the picture ends at {x1}, the rebate starts at {edge}");
    }

    #[test]
    fn a_scan_that_is_all_picture_is_left_alone() {
        let b = scan(|x, y| 0.10 + 0.30 * grain(x, y));
        let [x0, y0, x1, y1] = picture_window(&b).expect("a window");
        assert_eq!((x0, y0, x1, y1), (0, 0, W as u32 - 1, H as u32 - 1));
    }

    #[test]
    fn a_scan_too_small_to_judge_is_refused() {
        assert!(picture_window(&FrameBuf::new(16, Some(16), 16, 3)).is_none());
    }

    /// A slide in its mount: `picture` inside, stray light on the mount, and infrared.
    fn slide(ir: bool, picture: impl Fn(usize, usize) -> f32) -> Proxy {
        let (w, h) = (300, 200);
        let film = |x: usize, y: usize| (9..291).contains(&x) && y >= 18;
        let mut px = Vec::new();
        let mut infra = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let v = if film(x, y) { picture(x, y) } else { 0.0062 + 0.001 * grain(x, y) };
                px.extend([v * 0.8, v * 0.7, v]);
                infra.push(if film(x, y) { 0.45 + 0.35 * grain(x, y) } else { 0.16 });
            }
        }
        let p = Proxy::new(w, h, 1, px);
        if ir { p.with_ir(infra) } else { p }
    }

    fn near(got: [u32; 4], want: [u32; 4]) {
        assert!(got.iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 2), "{got:?}, not {want:?}");
    }

    /// Nothing in it is bright, so the mount's stray light is a good share of the brightest.
    #[test]
    fn the_mount_of_a_dark_slide_is_cut() {
        for ir in [true, false] {
            near(picture_window_of(&slide(ir, |x, y| 0.03 + 0.11 * grain(x, y))).unwrap(), [9, 18, 290, 199]);
        }
    }

    /// A roof in shadow along the top is as black as the mount; only infrared tells.
    #[test]
    fn a_black_side_of_the_picture_is_kept_when_there_is_infrared() {
        let roof = slide(true, |x, y| if y < 70 { 0.0067 } else { 0.05 + 0.6 * grain(x, y) });
        near(picture_window_of(&roof).unwrap(), [9, 18, 290, 199]);
        let r = picture_region(&roof);
        assert!((r[1] - 0.09).abs() < 0.011 && r[3] == 1.0, "{r:?}");
        let c = cut(roof);
        assert!(c.width.abs_diff(282) <= 2 && c.height.abs_diff(182) <= 2);
    }

    /// Silver stops infrared as a mount does: the bright film around it keeps it in.
    #[test]
    fn silver_that_light_still_passes_is_not_mount() {
        let mut p = slide(true, |x, y| 0.05 + 0.3 * grain(x, y));
        p.ir.as_mut().unwrap()[..300 * 60].fill(0.16);
        near(picture_window_of(&p).unwrap(), [9, 18, 290, 199]);
    }
}
