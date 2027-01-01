//! Fit Colour Curve…: the film's blue curve, fitted from points the person
//! clicks on greys (and on the same coloured object in several slides) of
//! the roll's Kodachrome scans, shown before anything is stored.
//!
//! The points are kept with the roll's view (`film_points` in session.json),
//! as fractions of the raw scan, so they are back after a restart and a turn
//! of the frame does not move them. Each point is measured again from the scan
//! whenever the window opens, so a scan that was replaced is measured anew.
//! Measuring and fitting run off the UI thread; Apply is the only write.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use adw::prelude::*;
use adw::subclass::prelude::ObjectSubclassIsExt;
use gtk::{cairo, gdk};
use nv_process::film_colour::{self, Advice, FilmCurve, FilmFit, Spot};
use nv_process::film_modes::{self, ModeFit, ModeVerdict, SlideModes};
use nv_process::params::ImageType;
use nv_process::{DEFAULT_PROXY_PIXELS, Orientation, ProcessParams, Proxy};
use nv_store::RawReader;

use super::Window;
use super::frames::{self, Picture, Source};
use crate::i18n::tr;
use crate::session::FilmPoint;

/// A median at or below this, or at or above [`REFUSE_HIGH`], is not measured:
/// a clipped black or white says nothing about the film.
const REFUSE_LOW: f32 = 0.0005;
const REFUSE_HIGH: f32 = 0.97;
/// A point's patch is about this share of the picture's longer side across.
const PATCH_SHARE: f64 = 0.015;
/// How near, in screen pixels, a click must be to a ring to remove it.
const RING_REACH: f64 = 12.0;
/// Radius of a ring on the screen, in pixels.
const RING_RADIUS: f64 = 7.0;

/// Half the width of a point's patch, in pixels of a `w` by `h` proxy: the
/// square is odd-sided, so it has a centre pixel, and at least one pixel each way.
pub(super) fn patch_radius(w: usize, h: usize) -> usize {
    let side = (PATCH_SHARE * w.max(h) as f64).round() as usize;
    (side.saturating_sub(1) / 2).max(1)
}

fn median(v: &mut [f32]) -> f32 {
    v.sort_by(f32::total_cmp);
    let n = v.len();
    if n % 2 == 1 { v[n / 2] } else { (v[n / 2 - 1] + v[n / 2]) / 2.0 }
}

/// A point's density per channel: `-log10` of the median of the proxy's
/// pixels in a square around `(fx, fy)`, fractions of the proxy. `None` when a
/// channel's median is too dark or too bright to be a density.
pub(super) fn patch_density(proxy: &Proxy, fx: f64, fy: f64) -> Option<[f32; 3]> {
    let (w, h) = (proxy.width, proxy.height);
    if w == 0 || h == 0 || proxy.pixels.len() != w * h * 3 || !(fx.is_finite() && fy.is_finite()) {
        return None;
    }
    let cx = ((fx.clamp(0.0, 1.0) * w as f64) as usize).min(w - 1);
    let cy = ((fy.clamp(0.0, 1.0) * h as f64) as usize).min(h - 1);
    let r = patch_radius(w, h);
    let (x0, x1) = (cx.saturating_sub(r), (cx + r + 1).min(w));
    let (y0, y1) = (cy.saturating_sub(r), (cy + r + 1).min(h));
    let mut out = [0.0f32; 3];
    for (c, slot) in out.iter_mut().enumerate() {
        let mut v: Vec<f32> = Vec::with_capacity((x1 - x0) * (y1 - y0));
        for y in y0..y1 {
            for x in x0..x1 {
                v.push(proxy.pixels[(y * w + x) * 3 + c]);
            }
        }
        let m = median(&mut v);
        if !(m > REFUSE_LOW && m < REFUSE_HIGH) {
            return None;
        }
        *slot = -m.log10();
    }
    Some(out)
}

/// A point clicked on the picture as shown (turned and flipped by `o`), as a
/// fraction of the raw scan before orientation.
pub(super) fn raw_point(o: &Orientation, fx: f64, fy: f64) -> [f64; 2] {
    let r = o.rect_to_source([fx, fy, fx, fy]);
    [r[0], r[1]]
}

/// The inverse of [`raw_point`]: a raw-scan fraction as a fraction of the picture shown.
pub(super) fn shown_point(o: &Orientation, x: f64, y: f64) -> [f64; 2] {
    let r = o.rect_from_source([x, y, x, y]);
    [r[0], r[1]]
}

/// Where a picture of `pw` by `ph` pixels sits in a widget: scale and offset,
/// fitted and centred, as the widget's content-fit does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct View {
    s: f64,
    ox: f64,
    oy: f64,
    pw: f64,
    ph: f64,
}

impl View {
    pub(super) fn fit(ww: f64, wh: f64, pw: f64, ph: f64) -> Option<View> {
        if ww <= 0.0 || wh <= 0.0 || pw <= 0.0 || ph <= 0.0 {
            return None;
        }
        let s = (ww / pw).min(wh / ph);
        Some(View { s, ox: (ww - pw * s) / 2.0, oy: (wh - ph * s) / 2.0, pw, ph })
    }

    /// Where a raw-scan fraction is on the widget.
    pub(super) fn screen(&self, o: &Orientation, x: f64, y: f64) -> (f64, f64) {
        let [fx, fy] = shown_point(o, x, y);
        (self.ox + fx * self.pw * self.s, self.oy + fy * self.ph * self.s)
    }

    /// The fraction of the picture shown under a point of the widget, if it is on the picture.
    pub(super) fn fraction(&self, sx: f64, sy: f64) -> Option<(f64, f64)> {
        let fx = (sx - self.ox) / (self.pw * self.s);
        let fy = (sy - self.oy) / (self.ph * self.s);
        ((0.0..=1.0).contains(&fx) && (0.0..=1.0).contains(&fy)).then_some((fx, fy))
    }
}

/// The points whose frame is still on the roll. Points of deleted frames are dropped.
pub(super) fn keep_points(points: Vec<FilmPoint>, frames: &[String]) -> Vec<FilmPoint> {
    points.into_iter().filter(|p| frames.contains(&p.frame)).collect()
}

/// The parameters a picture is rendered with. A curve measured on scans is not
/// put on a preview, whose dark blues it does not match. Only this render copy
/// changes, so no edit can lose the curve by accident.
pub(super) fn for_render(mut params: ProcessParams, preview: bool) -> ProcessParams {
    if preview {
        params.conversion.film_curve = None;
    }
    params
}

/// A value to two decimals, or a dash for a fit that was not determined.
pub(super) fn share_text(v: f32) -> String {
    if v.is_finite() { format!("{v:.2}") } else { "—".to_owned() }
}

/// The ring colour of a kind: white for a grey, then three colours for the objects.
pub(super) fn kind_colour(kind: u8) -> [f64; 3] {
    match kind {
        0 => [1.0, 1.0, 1.0],
        1 => [1.0, 0.58, 0.0],
        2 => [0.2, 0.78, 0.35],
        _ => [0.75, 0.35, 0.95],
    }
}

/// The slide whose held-out error is largest in the model the fit advises.
pub(super) fn worst_slide(fit: &FilmFit) -> Option<usize> {
    let error = |s: &film_colour::SlideError| if fit.advice == Advice::Curve { s.curve.unwrap_or(s.one_value) } else { s.one_value };
    fit.slides.iter().enumerate().filter(|(_, s)| error(s).is_finite()).max_by(|a, b| error(a.1).total_cmp(&error(b.1))).map(|(i, _)| i)
}

/// A slide that takes part: a Kodachrome scan without a scanner profile.
struct Slide {
    frame: u32,
    id: String,
    name: String,
    source: Source,
    params: ProcessParams,
    orientation: Orientation,
    thumb: Option<gdk::Texture>,
}

/// A point on the roll: the slide it is on (if that slide takes part) and its
/// density, once measured.
#[derive(Clone)]
struct Placed {
    point: FilmPoint,
    slide: Option<usize>,
    density: Option<[f32; 3]>,
}

/// One slide's measurements from the raw scan: its black, and each of the
/// given points' densities.
struct Measured {
    black: Option<[f32; 3]>,
    densities: Vec<Option<[f32; 3]>>,
    /// The slide's votes for the automatic fit.
    modes: Option<SlideModes>,
}

/// The window's state. Only the UI thread touches it, and no borrow is held
/// across a widget call or a call into the window.
pub(super) struct Ui {
    win: glib::WeakRef<Window>,
    root: PathBuf,
    slides: Vec<Slide>,
    blacks: RefCell<Vec<Option<[f32; 3]>>>,
    points: RefCell<Vec<Placed>>,
    /// The slide shown, and its proxy (the raw scan's working copy) for clicks.
    current: Cell<Option<usize>>,
    shown: RefCell<Option<Arc<Proxy>>>,
    shown_size: Cell<(f64, f64)>,
    kind: Cell<u8>,
    fit: RefCell<Option<FilmFit>>,
    showing_fit: Cell<bool>,
    generation: Cell<u64>,
    /// The generation of the fit on screen.
    shown_generation: Cell<u64>,
    render_generation: Cell<u64>,
    /// The render generation of the picture shown.
    #[cfg(test)]
    rendered: Cell<u64>,
    closed: Cell<bool>,
    counts: RefCell<Vec<gtk::Label>>,
    list: gtk::ListBox,
    picture: gtk::Picture,
    rings: gtk::DrawingArea,
    message: gtk::Label,
    advice: gtk::Label,
    errors: gtk::Label,
    per_slide: gtk::Box,
    apply: gtk::Button,
    progress: gtk::ProgressBar,
    /// Each slide's votes, from the measuring pass.
    modes: RefCell<Vec<Option<SlideModes>>>,
    /// The automatic fit; on screen while `automatic` is set, else the point fit is.
    auto: RefCell<Option<ModeFit>>,
    automatic: Cell<bool>,
    auto_button: gtk::Button,
    toggle: gtk::ToggleButton,
    errors_caption: gtk::Label,
}

/// The state of the Fit Colour Curve… window, while it is open.
#[cfg(test)]
pub(super) fn open_state(win: &Window) -> Option<Rc<Ui>> {
    win.imp().film_curve_ui.borrow().upgrade()
}

/// What the window test reads: where a click lands, and what is shown.
#[cfg(test)]
impl Ui {
    /// Where a raw-scan point is on the widget, where a click on it would land.
    pub(super) fn widget_of(&self, x: f64, y: f64) -> Option<(f64, f64)> {
        let cur = self.current.get()?;
        Some(self.view()?.screen(&self.slides[cur].orientation, x, y))
    }

    pub(super) fn current_slide(&self) -> Option<usize> {
        self.current.get()
    }

    /// An id of the proxy shown: it changes when another picture is shown.
    pub(super) fn shown_id(&self) -> Option<u64> {
        self.shown.borrow().as_ref().map(|p| p.id)
    }

    pub(super) fn points_count(&self) -> usize {
        self.points.borrow().len()
    }

    pub(super) fn fit_advice(&self) -> Option<Advice> {
        self.fit.borrow().as_ref().map(|f| f.advice)
    }

    /// Whether the picture shown is the latest one asked for.
    pub(super) fn rendered(&self) -> bool {
        self.rendered.get() == self.render_generation.get()
    }

    /// The automatic verdict on screen, when the automatic fit is.
    pub(super) fn auto_verdict(&self) -> Option<ModeVerdict> {
        if self.automatic.get() { self.auto.borrow().as_ref().map(|m| m.verdict) } else { None }
    }

    /// Whether the fit on screen is the latest one asked for.
    pub(super) fn settled(&self) -> bool {
        self.shown_generation.get() == self.generation.get()
    }
}

impl Ui {
    /// Still open, and still the roll it was opened on.
    fn alive(&self) -> bool {
        !self.closed.get() && self.win.upgrade().is_some_and(|w| w.is_open_roll(Some(&self.root)))
    }

    /// The view of the picture shown, on the rings' area.
    fn view(&self) -> Option<View> {
        let (pw, ph) = self.shown_size.get();
        View::fit(self.rings.width() as f64, self.rings.height() as f64, pw, ph)
    }

    /// The index in `points` of the ring under a click, on the slide shown.
    fn ring_at(&self, x: f64, y: f64) -> Option<usize> {
        let cur = self.current.get()?;
        let view = self.view()?;
        let o = self.slides[cur].orientation;
        let points = self.points.borrow();
        let mut best: Option<(f64, usize)> = None;
        for (k, p) in points.iter().enumerate().filter(|(_, p)| p.slide == Some(cur)) {
            let (sx, sy) = view.screen(&o, p.point.x, p.point.y);
            let d = ((sx - x).powi(2) + (sy - y).powi(2)).sqrt();
            if d <= RING_REACH && best.is_none_or(|(b, _)| d < b) {
                best = Some((d, k));
            }
        }
        best.map(|(_, k)| k)
    }
}

/// The frame as a positive for the middle picture: the picture rendered with
/// the given parameters, turned and flipped as the main window shows it.
fn picture_of(proxy: &Proxy, params: &ProcessParams, o: &Orientation) -> Picture {
    let rgb = nv_process::render(proxy, params);
    let rgba: Vec<u8> = rgb.as_chunks::<3>().0.iter().flat_map(|p| [p[0], p[1], p[2], 255]).collect();
    let (w, h, px) = o.apply(&rgba, proxy.width, proxy.height, 4);
    (w as u32, h as u32, px)
}

/// Measure one slide's raw scan: its black and the densities of its points.
/// Runs off the UI thread; the proxy is dropped when it returns.
fn measure_slide(source: Source, points: Vec<[f64; 2]>) -> Option<Measured> {
    let (proxy, _) = RawReader::proxy(&source.path, DEFAULT_PROXY_PIXELS).ok()?;
    // The mount is not film: it must not be read as the film's black.
    let picture = Some(nv_process::aperture::picture_region(&proxy));
    let black = film_colour::measure_black(&proxy, picture);
    let densities = points.iter().map(|[x, y]| patch_density(&proxy, *x, *y)).collect();
    let modes = film_modes::slide_modes(&proxy, picture);
    Some(Measured { black, densities, modes })
}

/// One slide's picture, rendered off the UI thread with its own settings, or
/// with the fit's density and curve when `fit` is given. Returns the raw
/// scan's working copy too, for the clicks on the picture; `loaded` is that
/// copy when the slide is already shown, so comparing does not read it again.
fn show_job(source: Source, loaded: Option<Arc<Proxy>>, mut params: ProcessParams, o: Orientation, film: Option<([f32; 3], Option<FilmCurve>)>) -> Option<(Arc<Proxy>, Picture)> {
    let proxy = match loaded {
        Some(p) => p,
        None => Arc::new(RawReader::proxy(&source.path, DEFAULT_PROXY_PIXELS).ok()?.0),
    };
    // As the measuring dialog renders: no dust repair, and the film base read off the picture.
    params.dust.mode = nv_process::DustMode::Off;
    if params.conversion.film_base.is_none() {
        params.conversion.film_base = Some(nv_process::estimate_film_base_proxy(&proxy));
    }
    if let Some((density, curve)) = film {
        params.conversion.film_density = Some(density);
        params.conversion.film_curve = curve;
    }
    let picture = picture_of(&proxy, &params, &o);
    Some((proxy, picture))
}

/// Show slide `i` in the middle, rendered with the present settings, or with
/// the fit's when the toggle is on.
fn show_slide(ui: &Rc<Ui>, i: usize) {
    if ui.current.replace(Some(i)) != Some(i) {
        // The old slide's picture must not take the new one's clicks.
        ui.shown.take();
        ui.shown_size.set((0.0, 0.0));
        ui.picture.set_paintable(None::<&gdk::Texture>);
        ui.message.set_visible(false);
        ui.rings.queue_draw();
    }
    let loaded = ui.shown.borrow().clone();
    let generation = ui.render_generation.get() + 1;
    ui.render_generation.set(generation);
    let slide = &ui.slides[i];
    let (source, params, o) = (slide.source.clone(), slide.params.clone(), slide.orientation);
    let film = shown_film(ui);
    let ui = ui.clone();
    glib::MainContext::default().spawn_local(async move {
        let Ok(Some((proxy, picture))) = gio::spawn_blocking(move || show_job(source, loaded, params, o, film)).await else { return };
        if ui.closed.get() || ui.render_generation.get() != generation {
            return;
        }
        #[cfg(test)]
        ui.rendered.set(generation);
        ui.shown_size.set((picture.0 as f64, picture.1 as f64));
        ui.picture.set_paintable(frames::texture(picture).as_ref());
        *ui.shown.borrow_mut() = Some(proxy);
        ui.rings.queue_draw();
    });
}

/// Store the points on the roll, as the roll's view, so they are back after a
/// restart; then fit again.
fn changed(ui: &Rc<Ui>) {
    leave_auto(ui);
    // The fit at hand is for the old points: nothing to apply until the new one lands.
    ui.apply.set_sensitive(false);
    let Some(win) = ui.win.upgrade() else { return };
    let points: Vec<FilmPoint> = ui.points.borrow().iter().map(|p| p.point.clone()).collect();
    win.imp().film_points.replace(points);
    win.save_view_now();
    let counts = ui.counts.borrow();
    for (i, label) in counts.iter().enumerate() {
        let n = ui.points.borrow().iter().filter(|p| p.slide == Some(i)).count();
        label.set_label(&tr_format!("{n} points", n = n));
    }
    drop(counts);
    ui.rings.queue_draw();
    refresh_fit(ui);
}

/// Fit the film's colour to the measured points, off the UI thread. A result
/// that is no longer the latest is dropped.
fn refresh_fit(ui: &Rc<Ui>) {
    let generation = ui.generation.get() + 1;
    ui.generation.set(generation);
    let spots: Vec<Spot> = ui.points.borrow().iter().filter_map(|p| Some(Spot { slide: p.slide?, object: p.point.kind as usize, density: p.density? })).collect();
    let blacks: Vec<[f32; 3]> = ui.blacks.borrow().iter().flatten().copied().collect();
    let black = film_colour::combine_black(&blacks);
    let ui = ui.clone();
    glib::MainContext::default().spawn_local(async move {
        let Ok(fit) = gio::spawn_blocking(move || film_colour::fit_film(&spots, black)).await else { return };
        if ui.closed.get() || ui.generation.get() != generation {
            return;
        }
        show(&ui, fit, generation);
    });
}

/// The fit on screen: the advice, the held-out errors and each slide's.
fn show(ui: &Rc<Ui>, fit: FilmFit, generation: u64) {
    ui.shown_generation.set(generation);
    // The automatic result is on screen; a point fit that lands now is stale.
    if ui.automatic.get() {
        return;
    }
    ui.advice.set_label(&point_advice_text(fit.advice, &ui.points.borrow()));
    let e = &fit.error;
    ui.errors.set_label(&tr_format!(
        "Built-in {builtin} · One value {one} · Curve {curve}",
        builtin = share_text(e.built_in),
        one = share_text(e.one_value),
        curve = e.curve.map_or_else(|| "—".to_owned(), share_text)
    ));
    ui.apply.set_sensitive(fit.advice != Advice::NotEnough);
    while let Some(child) = ui.per_slide.first_child() {
        ui.per_slide.remove(&child);
    }
    let worst = worst_slide(&fit);
    for (k, s) in fit.slides.iter().enumerate() {
        let name = ui.slides.get(s.slide).map(|x| x.name.as_str()).unwrap_or_default();
        let text = tr_format!("{name}: one value {one}, curve {curve}", name = name, one = share_text(s.one_value), curve = s.curve.map_or_else(|| "—".to_owned(), share_text));
        let is_worst = Some(k) == worst;
        let label = gtk::Label::builder().label(if is_worst { format!("{text} · {}", tr("the worst")) } else { text }).xalign(0.0).wrap(true).build();
        if is_worst {
            label.add_css_class("warning");
        }
        ui.per_slide.append(&label);
    }
    *ui.fit.borrow_mut() = Some(fit);
    if ui.showing_fit.get()
        && let Some(i) = ui.current.get()
    {
        show_slide(ui, i);
    }
}

/// What the toggle shows and Apply applies: the automatic fit when it is on
/// screen, else the point fit; `None` when the toggle is off.
fn shown_film(ui: &Ui) -> Option<([f32; 3], Option<FilmCurve>)> {
    if !ui.showing_fit.get() {
        return None;
    }
    if ui.automatic.get() {
        return ui.auto.borrow().as_ref().map(|m| (m.density, m.curve));
    }
    ui.fit.borrow().as_ref().map(|f| (f.density, f.curve))
}

/// The Automatic button: fit the commonest colour off the UI thread. A result
/// that is no longer the latest (a point changed meanwhile) is dropped.
fn run_automatic(ui: &Rc<Ui>) {
    let generation = ui.generation.get() + 1;
    ui.generation.set(generation);
    let slides: Vec<SlideModes> = ui.modes.borrow().iter().flatten().cloned().collect();
    let ui = ui.clone();
    glib::MainContext::default().spawn_local(async move {
        let Ok(fit) = gio::spawn_blocking(move || film_modes::fit_modes(&slides)).await else { return };
        if ui.closed.get() || ui.generation.get() != generation {
            return;
        }
        show_auto(&ui, fit);
    });
}

/// The automatic result on screen, in place of the point fit.
fn show_auto(ui: &Rc<Ui>, fit: ModeFit) {
    ui.automatic.set(true);
    ui.advice.set_label(&auto_text(fit.verdict));
    ui.errors_caption.set_visible(false);
    ui.errors.set_label(&tr_format!("Whites: built-in {builtin} · curve {curve}", builtin = share_text(fit.whites_built_in), curve = share_text(fit.whites_curve)));
    while let Some(child) = ui.per_slide.first_child() {
        ui.per_slide.remove(&child);
    }
    ui.per_slide.append(&gtk::Label::builder().label(tr_format!("{n} slides", n = fit.slides)).xalign(0.0).build());
    *ui.auto.borrow_mut() = Some(fit);
    sync_apply(ui);
}

/// Back to the point fit. The points stay; only the automatic result goes.
fn leave_auto(ui: &Ui) {
    if ui.automatic.replace(false) {
        *ui.auto.borrow_mut() = None;
        ui.errors_caption.set_visible(true);
    }
}

/// What Apply would do, and the toggle with it. A curve turns the toggle on so
/// the difference shows at once; without one, Apply is off and the toggle goes off.
fn sync_apply(ui: &Rc<Ui>) {
    if !ui.automatic.get() {
        return;
    }
    let curve = ui.auto.borrow().as_ref().is_some_and(|m| m.curve.is_some());
    ui.apply.set_sensitive(curve);
    ui.showing_fit.set(curve);
    ui.toggle.set_active(curve);
    if let Some(i) = ui.current.get() {
        show_slide(ui, i);
    }
}

/// The automatic result's heading, by verdict.
pub(super) fn auto_text(verdict: ModeVerdict) -> String {
    match verdict {
        ModeVerdict::Good => tr("A curve fits this roll. Compare before applying.").to_owned(),
        ModeVerdict::Unsure => tr("A curve fits, but it is not certain. More slides would help. Compare before applying.").to_owned(),
        ModeVerdict::WhitesDisagree => tr("The roll's commonest colours are not grey, so the built-in correction is kept.").to_owned(),
        ModeVerdict::BuiltInFits => tr("The built-in correction already fits this roll.").to_owned(),
        ModeVerdict::TooFew => tr("Automatic needs at least five scanned slides.").to_owned(),
    }
}

/// The point fit's heading. With points but none marked Grey, say so: the fit
/// needs a grey, and points all marked as one object are the likely mistake.
fn point_advice_text(advice: Advice, points: &[Placed]) -> String {
    if advice == Advice::NotEnough && !points.is_empty() && points.iter().all(|p| p.point.kind != 0) {
        tr("None of your points is marked Grey. Choose Grey, then click pavement or something white.").to_owned()
    } else {
        advice_text(advice)
    }
}

/// The advice in words.
pub(super) fn advice_text(advice: Advice) -> String {
    match advice {
        Advice::NotEnough => tr("Click something grey in at least three slides, light and dark.").to_owned(),
        Advice::OneValue => tr("One value fits as well as a curve. Points in darker and lighter slides may change that.").to_owned(),
        Advice::Curve => tr("The curve fits better.").to_owned(),
    }
}

/// A click on the picture shown: on a ring, it removes that point; elsewhere
/// on the picture, it adds a point of the kind chosen, if it can be measured.
pub(super) fn press(ui: &Rc<Ui>, x: f64, y: f64) {
    let Some(cur) = ui.current.get() else { return };
    if let Some(k) = ui.ring_at(x, y) {
        ui.points.borrow_mut().remove(k);
        ui.message.set_visible(false);
        changed(ui);
        return;
    }
    let Some(view) = ui.view() else { return };
    let Some((fx, fy)) = view.fraction(x, y) else { return };
    let o = ui.slides[cur].orientation;
    let [rx, ry] = raw_point(&o, fx, fy);
    let Some(proxy) = ui.shown.borrow().clone() else { return };
    let Some(density) = patch_density(&proxy, rx, ry) else {
        ui.message.set_label(tr("Too dark or too bright to measure"));
        ui.message.set_visible(true);
        return;
    };
    ui.message.set_visible(false);
    let point = FilmPoint { frame: ui.slides[cur].id.clone(), kind: ui.kind.get(), x: rx, y: ry };
    ui.points.borrow_mut().push(Placed { point, slide: Some(cur), density: Some(density) });
    changed(ui);
}

fn kind_label(kind: u8) -> String {
    match kind {
        0 => tr("Grey").to_owned(),
        n => tr_format!("Same object {n}", n = n),
    }
}

/// A slide's row in the list: its corrected thumbnail, its name and its point count.
fn slide_row(slide: &Slide) -> (gtk::ListBoxRow, gtk::Label) {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.set_margin_top(4);
    row.set_margin_bottom(4);
    let thumb = gtk::Picture::new();
    thumb.set_content_fit(gtk::ContentFit::Contain);
    thumb.set_size_request(72, 54);
    thumb.set_paintable(slide.thumb.as_ref());
    row.append(&thumb);
    let text = gtk::Box::new(gtk::Orientation::Vertical, 2);
    text.append(&gtk::Label::builder().label(&slide.name).xalign(0.0).css_classes(["heading"]).ellipsize(gtk::pango::EllipsizeMode::End).build());
    let count = gtk::Label::builder().label(tr_format!("{n} points", n = 0)).xalign(0.0).css_classes(["dim-label"]).build();
    text.append(&count);
    row.append(&text);
    let list_row = gtk::ListBoxRow::new();
    list_row.set_child(Some(&row));
    (list_row, count)
}

impl Window {
    /// The roll's slides that take part: Kodachrome scans without a scanner profile.
    fn film_curve_slides(&self) -> Vec<Slide> {
        let roll = self.imp().roll.borrow();
        let Some(roll) = roll.as_ref() else { return Vec::new() };
        let thumbs = self.imp().thumbs.borrow();
        let mut slides = Vec::new();
        for f in &roll.frames {
            let params = self.effective_params(f.index);
            if params.image_type != ImageType::Kodachrome || params.input.is_some() {
                continue;
            }
            let Some((_, Some(source))) = self.frame_files(f.index) else { continue };
            slides.push(Slide {
                frame: f.index,
                id: f.id.clone(),
                name: super::film_colour_ui::frame_name(roll, f.index),
                source,
                params,
                orientation: self.orientation_of(f.index),
                thumb: thumbs.get(&f.index).and_then(|t| t.corrected.clone()),
            });
        }
        slides
    }

    /// The menu action: fit the film's curve from points on the slides that take part.
    pub(super) fn open_film_curve(&self) {
        let Some(root) = self.imp().roll_root.borrow().clone() else { return };
        let slides = self.film_curve_slides();
        let ids: Vec<String> = slides.iter().map(|s| s.id.clone()).collect();
        let roll_frames: Vec<String> = self.imp().roll.borrow().as_ref().map(|r| r.frames.iter().map(|f| f.id.clone()).collect()).unwrap_or_default();
        // Points of frames that were deleted are dropped here, once.
        let kept = keep_points(self.imp().film_points.borrow().clone(), &roll_frames);
        let placed: Vec<Placed> = kept.into_iter().map(|point| Placed { slide: ids.iter().position(|id| *id == point.frame), point, density: None }).collect();
        self.imp().film_points.replace(placed.iter().map(|p| p.point.clone()).collect());

        let window = adw::Window::builder().transient_for(self).modal(true).title(tr("Fit Colour Curve")).default_width(1100).default_height(720).build();
        let cancel = gtk::Button::builder().label(tr("Cancel")).build();
        let apply = gtk::Button::builder().label(tr("Apply")).css_classes(["suggested-action"]).sensitive(false).build();
        let header = adw::HeaderBar::builder().show_end_title_buttons(false).show_start_title_buttons(false).build();
        header.pack_start(&cancel);
        header.pack_end(&apply);

        // Left: the slides that take part, each with its corrected picture and its points.
        let slide_list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::Single).css_classes(["navigation-sidebar"]).build();
        let mut counts = Vec::new();
        for s in &slides {
            let (row, count) = slide_row(s);
            slide_list.append(&row);
            counts.push(count);
        }
        let left = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).width_request(240).child(&slide_list).build();

        // Middle: the chosen slide, with the rings of its points over it.
        let picture = gtk::Picture::builder().content_fit(gtk::ContentFit::Contain).can_shrink(true).hexpand(true).vexpand(true).build();
        let rings = gtk::DrawingArea::builder().hexpand(true).vexpand(true).build();
        let overlay = gtk::Overlay::new();
        overlay.set_child(Some(&picture));
        overlay.add_overlay(&rings);
        let toggle = gtk::ToggleButton::builder().label(tr("Show Corrected With the Fit")).halign(gtk::Align::Center).build();
        let middle = gtk::Box::new(gtk::Orientation::Vertical, 8);
        middle.set_margin_top(8);
        middle.set_margin_bottom(8);
        middle.set_margin_start(8);
        middle.set_margin_end(8);
        middle.append(&overlay);
        middle.append(&toggle);

        // Right: the kind of point, the points, the result.
        let kinds = [kind_label(0), kind_label(1), kind_label(2), kind_label(3)];
        let kind_refs: Vec<&str> = kinds.iter().map(String::as_str).collect();
        let dropdown = gtk::DropDown::from_strings(&kind_refs);
        let message = gtk::Label::builder().xalign(0.0).wrap(true).css_classes(["warning"]).visible(false).build();
        let advice = gtk::Label::builder().xalign(0.0).wrap(true).css_classes(["heading"]).build();
        let errors = gtk::Label::builder().xalign(0.0).wrap(true).build();
        let per_slide = gtk::Box::new(gtk::Orientation::Vertical, 4);
        let progress = super::film_colour_ui::measuring_bar();
        let builtin = gtk::Button::builder().label(tr("Use Built-In")).halign(gtk::Align::Start).build();
        let remove_all = gtk::Button::builder().label(tr("Remove All Points")).halign(gtk::Align::Start).build();
        let right = gtk::Box::new(gtk::Orientation::Vertical, 10);
        right.set_size_request(300, -1);
        right.set_margin_top(12);
        right.set_margin_bottom(12);
        right.set_margin_start(12);
        right.set_margin_end(12);
        let automatic = gtk::Button::builder().label(tr("Automatic")).halign(gtk::Align::Start).sensitive(false).build();
        right.append(&automatic);
        right.append(
            &gtk::Label::builder().label(tr("Finds the roll's commonest colour at each darkness. No points needed.")).xalign(0.0).wrap(true).css_classes(["dim-label"]).build(),
        );
        right.append(&gtk::Label::builder().label(tr("The point is")).xalign(0.0).css_classes(["heading"]).build());
        right.append(&dropdown);
        right.append(
            &gtk::Label::builder()
                .label(tr("Click pavement, concrete or something white. Use Same object only for a coloured thing that is in several slides."))
                .xalign(0.0)
                .wrap(true)
                .css_classes(["dim-label"])
                .build(),
        );
        right.append(&message);
        right.append(&remove_all);
        right.append(&advice);
        let caption = gtk::Label::builder().label(tr("Error on slides left out of the fit")).xalign(0.0).css_classes(["caption"]).wrap(true).build();
        right.append(&caption);
        right.append(&errors);
        right.append(&per_slide);
        right.append(&builtin);
        let right_scroll = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).width_request(320).child(&right).build();

        let columns = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        columns.append(&left);
        columns.append(&middle);
        columns.append(&right_scroll);
        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        content.append(&header);
        columns.set_vexpand(true);
        content.append(&columns);
        content.append(&progress);
        window.set_content(Some(&content));

        let blacks = vec![None; slides.len()];
        let modes = vec![None; slides.len()];
        let ui = Rc::new(Ui {
            win: self.downgrade(),
            root: root.clone(),
            slides,
            blacks: RefCell::new(blacks),
            points: RefCell::new(placed),
            current: Cell::new(None),
            shown: RefCell::new(None),
            shown_size: Cell::new((0.0, 0.0)),
            kind: Cell::new(0),
            fit: RefCell::new(None),
            showing_fit: Cell::new(false),
            generation: Cell::new(0),
            shown_generation: Cell::new(0),
            render_generation: Cell::new(0),
            #[cfg(test)]
            rendered: Cell::new(0),
            closed: Cell::new(false),
            counts: RefCell::new(counts),
            list: slide_list.clone(),
            picture,
            rings: rings.clone(),
            message,
            advice,
            errors,
            per_slide,
            apply: apply.clone(),
            progress: progress.clone(),
            modes: RefCell::new(modes),
            auto: RefCell::new(None),
            automatic: Cell::new(false),
            auto_button: automatic.clone(),
            toggle: toggle.clone(),
            errors_caption: caption.clone(),
        });

        {
            let ui = ui.clone();
            window.connect_close_request(move |_| {
                ui.closed.set(true);
                // Let go of the pictures the window held.
                ui.shown.take();
                ui.fit.take();
                glib::Propagation::Proceed
            });
        }
        {
            let w = window.clone();
            cancel.connect_clicked(move |_| w.close());
        }
        {
            let weak = Rc::downgrade(&ui);
            let click = gtk::GestureClick::builder().button(1).build();
            click.connect_pressed(move |_, _, x, y| {
                if let Some(ui) = weak.upgrade() {
                    press(&ui, x, y);
                }
            });
            rings.add_controller(click);
        }
        {
            let weak = Rc::downgrade(&ui);
            rings.set_draw_func(move |_, cr, w, h| {
                let Some(ui) = weak.upgrade() else { return };
                draw_rings(&ui, cr, w as f64, h as f64);
            });
        }
        {
            let weak = Rc::downgrade(&ui);
            dropdown.connect_selected_notify(move |d| {
                if let Some(ui) = weak.upgrade() {
                    ui.kind.set(d.selected() as u8);
                }
            });
        }
        {
            let weak = Rc::downgrade(&ui);
            remove_all.connect_clicked(move |_| {
                // No slide is chosen until the saved points are measured, by their place in the list.
                if let Some(ui) = weak.upgrade().filter(|ui| ui.current.get().is_some()) {
                    ui.points.borrow_mut().retain(|p| p.slide.is_none());
                    ui.message.set_visible(false);
                    changed(&ui);
                }
            });
        }
        {
            let weak = Rc::downgrade(&ui);
            toggle.connect_toggled(move |t| {
                if let Some(ui) = weak.upgrade() {
                    ui.showing_fit.set(t.is_active());
                    if let Some(i) = ui.current.get() {
                        show_slide(&ui, i);
                    }
                }
            });
        }
        {
            let weak = Rc::downgrade(&ui);
            slide_list.connect_row_selected(move |_, row| {
                let (Some(ui), Some(row)) = (weak.upgrade(), row) else { return };
                let i = row.index() as usize;
                if ui.current.get() != Some(i) && i < ui.slides.len() {
                    show_slide(&ui, i);
                }
            });
        }
        {
            let (ui, w) = (ui.clone(), window.clone());
            apply.connect_clicked(move |_| {
                let Some(win) = ui.win.upgrade() else { return };
                if ui.automatic.get() {
                    // The automatic curve, applied as the point fit is: same write, same undo.
                    let Some(m) = ui.auto.borrow().clone() else { return };
                    let Some(curve) = m.curve else { return };
                    let frames: Vec<u32> = ui.slides.iter().map(|s| s.frame).collect();
                    win.apply_film(&ui.root, Some(m.density), Some(curve), &frames, &tr_format!("Film colour curve fitted on {n} slides and applied to the roll", n = m.slides));
                    w.close();
                    return;
                }
                let Some(fit) = ui.fit.borrow().clone() else { return };
                if fit.advice == Advice::NotEnough {
                    return;
                }
                let frames: Vec<u32> = ui.slides.iter().map(|s| s.frame).collect();
                let n = fit.slides.len();
                let (shares, message) = match fit.advice {
                    Advice::Curve => (Some(fit.density), tr_format!("Film colour curve fitted on {n} slides and applied to the roll", n = n)),
                    _ => (Some(fit.density), tr_format!("Film colour measured on {n} slides and applied to the roll", n = n)),
                };
                win.apply_film(&ui.root, shares, fit.curve, &frames, &message);
                w.close();
            });
        }
        {
            let (ui, w) = (ui.clone(), window.clone());
            builtin.connect_clicked(move |_| {
                if let Some(win) = ui.win.upgrade() {
                    let frames: Vec<u32> = ui.slides.iter().map(|s| s.frame).collect();
                    win.apply_film(&ui.root, None, None, &frames, tr("Built-in film colour restored for this roll"));
                }
                w.close();
            });
        }

        {
            let weak = Rc::downgrade(&ui);
            automatic.connect_clicked(move |_| {
                if let Some(ui) = weak.upgrade() {
                    run_automatic(&ui);
                }
            });
        }

        *self.imp().film_curve_ui.borrow_mut() = Rc::downgrade(&ui);
        window.present();
        load(&ui, placed_coords(&ui));
    }
}

/// Each slide's points, as coordinates, for the measuring pass.
fn placed_coords(ui: &Rc<Ui>) -> Vec<Vec<(usize, [f64; 2])>> {
    let points = ui.points.borrow();
    (0..ui.slides.len()).map(|i| points.iter().enumerate().filter(|(_, p)| p.slide == Some(i)).map(|(k, p)| (k, [p.point.x, p.point.y])).collect()).collect()
}

/// Measure every slide's raw scan in turn, then show the first slide and fit.
fn load(ui: &Rc<Ui>, per_slide: Vec<Vec<(usize, [f64; 2])>>) {
    let ui = ui.clone();
    ui.list.set_sensitive(false);
    glib::MainContext::default().spawn_local(async move {
        let total = ui.slides.len();
        for (i, pts) in per_slide.into_iter().enumerate() {
            if !ui.alive() {
                return;
            }
            super::film_colour_ui::show_measuring(&ui.progress, i, total);
            ui.progress.set_visible(true);
            let source = ui.slides[i].source.clone();
            let coords: Vec<[f64; 2]> = pts.iter().map(|(_, c)| *c).collect();
            let Ok(Some(m)) = gio::spawn_blocking(move || measure_slide(source, coords)).await else {
                continue;
            };
            ui.blacks.borrow_mut()[i] = m.black;
            ui.modes.borrow_mut()[i] = m.modes;
            let mut points = ui.points.borrow_mut();
            for ((k, _), d) in pts.iter().zip(m.densities) {
                if let Some(p) = points.get_mut(*k) {
                    p.density = d;
                }
            }
        }
        if !ui.alive() {
            return;
        }
        ui.progress.set_visible(false);
        ui.list.set_sensitive(true);
        ui.auto_button.set_sensitive(true);
        refresh_fit(&ui);
        // Selecting the first row shows it (the list's handler does that).
        if let Some(row) = ui.list.row_at_index(0) {
            ui.list.select_row(Some(&row));
        }
    });
}

/// The rings of the slide shown: one per point, coloured by its kind, with a
/// dark edge so a ring shows on light and dark parts of the picture.
fn draw_rings(ui: &Ui, cr: &cairo::Context, w: f64, h: f64) {
    let Some(cur) = ui.current.get() else { return };
    let (pw, ph) = ui.shown_size.get();
    let Some(view) = View::fit(w, h, pw, ph) else { return };
    let o = ui.slides[cur].orientation;
    for p in ui.points.borrow().iter().filter(|p| p.slide == Some(cur)) {
        let (sx, sy) = view.screen(&o, p.point.x, p.point.y);
        cr.new_path();
        cr.arc(sx, sy, RING_RADIUS, 0.0, std::f64::consts::TAU);
        cr.set_source_rgb(0.0, 0.0, 0.0);
        cr.set_line_width(4.0);
        let _ = cr.stroke_preserve();
        let [r, g, b] = kind_colour(p.point.kind);
        cr.set_source_rgb(r, g, b);
        cr.set_line_width(2.0);
        let _ = cr.stroke();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nv_process::film_colour::FilmCurve;

    fn proxy(w: usize, h: usize, v: impl Fn(usize, usize) -> f32) -> Proxy {
        let mut px = Vec::with_capacity(w * h * 3);
        for y in 0..h {
            for x in 0..w {
                px.extend([v(x, y); 3]);
            }
        }
        Proxy::new(w, h, 1, px)
    }

    #[test]
    fn the_patch_is_about_one_and_a_half_percent_of_the_longer_side() {
        assert_eq!(patch_radius(1000, 600), 7, "a 15 pixel square");
        assert_eq!(patch_radius(100, 80), 1, "never less than a 3 pixel square");
        assert_eq!(patch_radius(4000, 3000), 29, "a 59 pixel square");
    }

    #[test]
    fn a_uniform_patch_gives_its_density() {
        let d = patch_density(&proxy(100, 100, |_, _| 0.2), 0.5, 0.5).expect("measured");
        for c in d {
            assert!((c - 0.69897).abs() < 1e-4, "{d:?}");
        }
    }

    #[test]
    fn the_median_is_taken_over_the_patch() {
        // The 3 by 3 patch at the centre of a 100 by 100 picture: five of its nine
        // pixels at 0.1 and four at 0.2. The median is 0.1, a density of 1.
        let dark = [(49, 49), (50, 49), (51, 49), (49, 50), (50, 50)];
        let p = proxy(100, 100, |x, y| if dark.contains(&(x, y)) { 0.1 } else { 0.2 });
        let d = patch_density(&p, 0.5, 0.5).expect("measured");
        assert!((d[1] - 1.0).abs() < 1e-5, "{d:?}");
    }

    #[test]
    fn a_patch_that_is_too_dark_or_too_bright_is_refused() {
        assert_eq!(patch_density(&proxy(100, 100, |_, _| 0.0005), 0.5, 0.5), None, "at the dark limit");
        assert_eq!(patch_density(&proxy(100, 100, |_, _| 0.0001), 0.5, 0.5), None);
        assert_eq!(patch_density(&proxy(100, 100, |_, _| 0.97), 0.5, 0.5), None, "at the bright limit");
        assert_eq!(patch_density(&proxy(100, 100, |_, _| 0.99), 0.5, 0.5), None);
        assert!(patch_density(&proxy(100, 100, |_, _| 0.0006), 0.5, 0.5).is_some());
        assert!(patch_density(&proxy(100, 100, |_, _| 0.969), 0.5, 0.5).is_some());
    }

    #[test]
    fn a_patch_at_the_edge_is_measured_inside_the_picture() {
        let d = patch_density(&proxy(100, 100, |_, _| 0.2), 0.0, 1.0).expect("measured");
        assert!((d[0] - 0.69897).abs() < 1e-4);
    }

    #[test]
    fn a_point_maps_to_the_raw_scan_under_every_turn_and_flip() {
        let (w, h) = (5usize, 3usize);
        let raw_at = (1usize, 2usize);
        for rotation in 0..4u8 {
            for flip_h in [false, true] {
                for flip_v in [false, true] {
                    let o = Orientation { rotation, flip_h, flip_v };
                    let src: Vec<u32> = (0..(w * h) as u32).collect();
                    let (dw, dh, shown) = o.apply(&src, w, h, 1);
                    let at = shown.iter().position(|&v| v == (raw_at.1 * w + raw_at.0) as u32).expect("the pixel is shown");
                    let (dx, dy) = (at % dw, at / dw);
                    let [fx, fy] = [(dx as f64 + 0.5) / dw as f64, (dy as f64 + 0.5) / dh as f64];
                    let [rx, ry] = raw_point(&o, fx, fy);
                    assert!((rx - (raw_at.0 as f64 + 0.5) / w as f64).abs() < 1e-9, "rotation {rotation} flips {flip_h} {flip_v}: x {rx}");
                    assert!((ry - (raw_at.1 as f64 + 0.5) / h as f64).abs() < 1e-9, "rotation {rotation} flips {flip_h} {flip_v}: y {ry}");
                    let [sx, sy] = shown_point(&o, rx, ry);
                    assert!((sx - fx).abs() < 1e-9 && (sy - fy).abs() < 1e-9);
                }
            }
        }
    }

    #[test]
    fn the_picture_is_fitted_and_centred_in_its_widget() {
        let v = View::fit(400.0, 400.0, 200.0, 100.0).expect("a view");
        assert_eq!((v.s, v.ox, v.oy), (2.0, 0.0, 100.0));
        let o = Orientation { rotation: 0, flip_h: false, flip_v: false };
        assert_eq!(v.screen(&o, 0.5, 0.5), (200.0, 200.0));
        assert_eq!(v.fraction(200.0, 200.0), Some((0.5, 0.5)));
        assert_eq!(v.fraction(10.0, 10.0), None, "above the picture");
        assert_eq!(v.fraction(399.0, 250.0), Some((0.9975, 0.75)), "the picture is as wide as the widget");
        assert_eq!(v.fraction(399.0, 310.0), None, "below it");
        assert!(View::fit(0.0, 10.0, 1.0, 1.0).is_none());
    }

    #[test]
    fn points_of_deleted_frames_are_dropped() {
        let p = |frame: &str| FilmPoint { frame: frame.into(), kind: 0, x: 0.5, y: 0.5 };
        let kept = keep_points(vec![p("a"), p("gone"), p("b")], &["a".to_owned(), "b".to_owned()]);
        assert_eq!(kept, vec![p("a"), p("b")]);
    }

    #[test]
    fn a_preview_renders_without_the_curve_and_a_scan_with_it() {
        let mut params = super::super::settings::base_params();
        params.conversion.film_curve = Some(FilmCurve { blue: [0.6, 0.15], top: 1.8, black: None });
        assert!(for_render(params.clone(), true).conversion.film_curve.is_none());
        assert_eq!(for_render(params.clone(), false).conversion.film_curve, params.conversion.film_curve);
        assert!(params.conversion.film_curve.is_some(), "the stored parameters keep it");
    }
}
