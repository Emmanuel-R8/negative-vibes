//! Measure Film Colour…: the red and blue shares of a Kodachrome film, measured
//! from the brightest spots of several of its slides, shown before and after,
//! and stored with the roll when the person applies them.
//!
//! Nothing is written until Apply. The measurement runs one frame at a time off
//! the UI thread, and stops when the dialog closes or the roll changes.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use crate::i18n::tr;
use adw::prelude::*;
use adw::subclass::prelude::ObjectSubclassIsExt;
use nv_process::film_colour::{self, BUILT_IN, FilmCurve, GroupColour, MIN_SLIDES, SURE_SLIDES, SlideColour};
use nv_process::params::ImageType;
use nv_process::{DEFAULT_PROXY_PIXELS, ProcessParams, Proxy};
use nv_store::RawReader;

use super::Window;
use super::frames::{self, Picture, Source, THUMB_SIDE};
use super::selection::State;
use crate::canvas_geom as geom;

/// The colour of the marks on a scan: magenta, which no film's cast makes.
const MARK: [u8; 4] = [255, 0, 255, 255];
/// Longest side of the pictures, in pixels.
const SIDE: usize = 2 * THUMB_SIDE as usize;

/// One film colour change, as the state to put back: the roll's shares and
/// curve, and the overrides and geometry of the frames it cleared.
#[derive(Clone)]
pub struct FilmStep {
    root: PathBuf,
    density: Option<[f32; 3]>,
    curve: Option<FilmCurve>,
    frames: Vec<State>,
}

/// The last film colour change that can be undone, and the one that can be
/// redone after it. Any other edit clears them.
#[derive(Default)]
pub struct FilmSlots {
    undo: Option<FilmStep>,
    redo: Option<FilmStep>,
}

/// Values measured on one frame, kept small: the proxy is reduced to the size
/// of the pictures, and the mask is in the same coordinates.
struct Measured {
    colour: SlideColour,
    small: Proxy,
    params: ProcessParams,
    scanned: Picture,
    now: Picture,
}

/// A selected Kodachrome frame that can be measured, or the reason it cannot.
struct Candidate {
    name: String,
    source: Source,
    reason: Option<&'static str>,
    measured: Option<Measured>,
}

/// What a selection of checks gives: the group, the slides that differ from
/// it (by candidate index), and each candidate's picture with the group's colour.
struct Computed {
    group: Option<GroupColour>,
    outliers: Vec<usize>,
    after: Vec<Option<Picture>>,
}

/// Mark the pixels `marks` (x, y) of a `w` by `h` RGBA picture. Each mark is a
/// 3 by 3 block, so it stays visible when the picture is shown small.
pub(super) fn draw_marks(px: &mut [u8], w: usize, h: usize, marks: &[[u32; 2]]) {
    for &[x, y] in marks {
        for dy in -1isize..=1 {
            for dx in -1isize..=1 {
                let (xx, yy) = (x as isize + dx, y as isize + dy);
                if xx < 0 || yy < 0 || xx as usize >= w || yy as usize >= h {
                    continue;
                }
                let o = (yy as usize * w + xx as usize) * 4;
                px[o..o + 4].copy_from_slice(&MARK);
            }
        }
    }
}

/// The line under the checks: the group's red and blue, and the current ones.
pub(super) fn summary_text(group: Option<[f32; 3]>, now: [f32; 3]) -> String {
    match group {
        None => tr("At least three slides are needed.").to_owned(),
        Some(d) => {
            let (red, blue) = (format!("{:.2}", d[0]), format!("{:.2}", d[2]));
            let (now_red, now_blue) = (format!("{:.2}", now[0]), format!("{:.2}", now[2]));
            tr_format!("Red {red}, blue {blue} (now {now_red} and {now_blue})", red = red, blue = blue, now_red = now_red, now_blue = now_blue)
        }
    }
}

/// The warning shown while fewer than [`SURE_SLIDES`] slides are checked.
pub(super) fn uncertain_text(slides: usize) -> String {
    tr_format!("Uncertain: measured on {n} slides. Five or more give a steadier result.", n = slides)
}

fn to_rgba(rgb: &[u8]) -> Vec<u8> {
    rgb.as_chunks::<3>().0.iter().flat_map(|p| [p[0], p[1], p[2], 255]).collect()
}

/// The preview's frame, cut from the buffer. Up to [`DEFAULT_PROXY_PIXELS`]
/// pixels are cut directly, as `positive_from_buf` does; a bigger frame is cut
/// from a reduced copy of the whole picture.
fn cut_preview(buf: &nv_image::FrameBuf, crop: Option<[u32; 4]>) -> Option<Proxy> {
    let (bw, bh) = (buf.width as usize, buf.effective_height() as usize);
    let rect = crop.and_then(|c| geom::crop_to_rect(c, buf.width, buf.effective_height())).unwrap_or([0.0, 0.0, 1.0, 1.0]);
    let (x, y) = ((rect[0] * bw as f64) as usize, (rect[1] * bh as f64) as usize);
    let w = ((rect[2] * bw as f64).ceil() as usize).saturating_sub(x);
    let h = ((rect[3] * bh as f64).ceil() as usize).saturating_sub(y);
    if w == 0 || h == 0 {
        return None;
    }
    if w * h <= DEFAULT_PROXY_PIXELS {
        return Some(Proxy::from_raw_region(buf, x, y, w, h));
    }
    let whole = Proxy::from_raw(buf, DEFAULT_PROXY_PIXELS);
    Some(whole.crop([rect[0] as f32, rect[1] as f32, rect[2] as f32, rect[3] as f32]))
}

/// Measure one frame. Runs off the UI thread.
fn measure_source(src: Source, params: ProcessParams) -> Option<Measured> {
    let (picture, film_base) = if src.is_preview {
        let buf = RawReader::read(&src.path).ok()?;
        // The film base is read off the whole image, as the preview's pictures are.
        let film_base = nv_process::estimate_film_base_proxy(&Proxy::from_raw(&buf, 1 << 16));
        (cut_preview(&buf, src.crop)?, film_base)
    } else {
        let (whole, _) = RawReader::proxy(&src.path, DEFAULT_PROXY_PIXELS).ok()?;
        let film_base = nv_process::estimate_film_base_proxy(&whole);
        (whole, film_base)
    };
    // A preview is cut to its frame already; a scan still has the mount around it.
    let region = (!src.is_preview).then(|| nv_process::aperture::picture_region(&picture));
    let colour = film_colour::measure_slide(&picture, region)?;

    let small = super::guided_ui::reduced(&picture, SIDE);
    let (pw, ph) = (picture.width.max(1), picture.height.max(1));
    let marks: Vec<[u32; 2]> = colour
        .mask
        .iter()
        .map(|&[x, y]| {
            let sx = (x as usize * small.width / pw).min(small.width.saturating_sub(1));
            let sy = (y as usize * small.height / ph).min(small.height.saturating_sub(1));
            [sx as u32, sy as u32]
        })
        .collect();

    // A curve measured on scans is not shown on a preview; see `for_render`.
    let mut params = super::film_curve_ui::for_render(params, src.is_preview);
    params.dust.mode = nv_process::DustMode::Off;
    params.conversion.region = None;
    if params.conversion.film_base.is_none() {
        params.conversion.film_base = Some(film_base);
    }

    // The mark goes on the picture before it is turned, so it lands where its pixel is.
    let (w, h, mut px) = small.thumbnail_rgba(SIDE as u32);
    draw_marks(&mut px, w as usize, h as usize, &marks);
    let scanned = frames::finish(&src, (w, h, px))?;
    let now = render_with_params(&small, &params, &src)?;
    Some(Measured { colour, small, params, scanned, now })
}

fn render_with_params(small: &Proxy, params: &ProcessParams, src: &Source) -> Option<Picture> {
    let rgb = nv_process::render(small, params);
    frames::finish(src, (small.width as u32, small.height as u32, to_rgba(&rgb)))
}

/// The frame rendered with the group's red and blue, for the "after" picture.
fn render_after(m: &Measured, src: &Source, density: [f32; 3]) -> Option<Picture> {
    let mut params = m.params.clone();
    params.conversion.film_density = Some(density);
    render_with_params(&m.small, &params, src)
}

fn compute(cands: &[Candidate], checked: &[bool]) -> Computed {
    let (mut colours, mut owners) = (Vec::new(), Vec::new());
    for (i, c) in cands.iter().enumerate() {
        if let (Some(m), true) = (&c.measured, checked.get(i).copied().unwrap_or(false)) {
            colours.push(m.colour.clone());
            owners.push(i);
        }
    }
    let group = film_colour::combine(&colours);
    let outliers = group.as_ref().map(|g| g.outliers.iter().map(|&k| owners[k]).collect()).unwrap_or_default();
    let after = match &group {
        Some(g) => cands.iter().map(|c| c.measured.as_ref().and_then(|m| render_after(m, &c.source, g.density))).collect(),
        None => vec![None; cands.len()],
    };
    Computed { group, outliers, after }
}

fn picture_column(caption: &str, pic: Option<Picture>) -> (gtk::Box, gtk::Picture) {
    let col = gtk::Box::new(gtk::Orientation::Vertical, 2);
    col.set_hexpand(true);
    col.append(&gtk::Label::builder().label(caption).css_classes(["caption"]).xalign(0.0).wrap(true).build());
    let picture = gtk::Picture::new();
    picture.set_content_fit(gtk::ContentFit::Contain);
    picture.set_can_shrink(true);
    picture.set_size_request(0, 120);
    picture.update_property(&[gtk::accessible::Property::Label(caption)]);
    if let Some(p) = pic {
        picture.set_paintable(frames::texture(p).as_ref());
    }
    col.append(&picture);
    (col, picture)
}

struct Row {
    note: gtk::Label,
    after: Option<gtk::Picture>,
}

/// The dialog's widgets and state. Only the UI thread touches it; no borrow is
/// held across a widget call or a call back into the window.
struct Ui {
    win: glib::WeakRef<Window>,
    root: PathBuf,
    now: [f32; 3],
    progress: gtk::ProgressBar,
    list: gtk::Box,
    summary: gtk::Label,
    uncertain: gtk::Label,
    apply: gtk::Button,
    cands: RefCell<Option<Arc<Vec<Candidate>>>>,
    checked: RefCell<Vec<bool>>,
    rows: RefCell<Vec<Row>>,
    group: RefCell<Option<GroupColour>>,
    generation: Cell<u64>,
    closed: Cell<bool>,
}

impl Ui {
    /// Still the dialog's roll, and still open.
    fn alive(&self) -> bool {
        !self.closed.get() && self.win.upgrade().is_some_and(|w| w.is_open_roll(Some(&self.root)))
    }
}

/// Recompute the group for the checked slides, off the UI thread. A result
/// that is no longer the latest is dropped.
fn refresh(ui: &Rc<Ui>) {
    let generation = ui.generation.get() + 1;
    ui.generation.set(generation);
    let Some(cands) = ui.cands.borrow().clone() else { return };
    let checked = ui.checked.borrow().clone();
    let ui = ui.clone();
    glib::MainContext::default().spawn_local(async move {
        let job = cands.clone();
        let Ok(computed) = gio::spawn_blocking(move || compute(&job, &checked)).await else { return };
        if ui.closed.get() || ui.generation.get() != generation {
            return;
        }
        show(&ui, &cands, computed);
    });
}

fn show(ui: &Rc<Ui>, cands: &[Candidate], computed: Computed) {
    let checked_count = ui.checked.borrow().iter().filter(|c| **c).count();
    // The handles are copied out, so no borrow is held across the widget calls.
    let rows: Vec<(gtk::Label, Option<gtk::Picture>)> = ui.rows.borrow().iter().map(|r| (r.note.clone(), r.after.clone())).collect();
    {
        for (i, (note, after)) in rows.iter().enumerate() {
            // Frames that could not be measured keep their reason.
            if cands.get(i).is_none_or(|c| c.measured.is_none()) {
                continue;
            }
            if let Some(picture) = after {
                let pic = computed.after.get(i).cloned().flatten();
                picture.set_paintable(pic.and_then(frames::texture).as_ref());
            }
            let differs = computed.outliers.contains(&i);
            note.set_label(if differs { tr("Differs from the others") } else { "" });
            note.set_visible(differs);
        }
    }
    let density = computed.group.as_ref().map(|g| g.density);
    ui.summary.set_label(&summary_text(density, ui.now));
    ui.uncertain.set_label(&uncertain_text(checked_count));
    ui.uncertain.set_visible(density.is_some() && checked_count < SURE_SLIDES);
    ui.apply.set_sensitive(density.is_some());
    *ui.group.borrow_mut() = computed.group;
}

fn build_rows(ui: &Rc<Ui>, cands: &[Candidate]) {
    let checked: Vec<bool> = cands.iter().map(|c| c.measured.is_some()).collect();
    *ui.checked.borrow_mut() = checked.clone();
    let mut rows = Vec::new();
    for (i, c) in cands.iter().enumerate() {
        let card = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let check = gtk::CheckButton::builder().active(checked[i]).sensitive(c.measured.is_some()).tooltip_text(tr("Use this slide")).build();
        check.update_property(&[gtk::accessible::Property::Label(&format!("{}: {}", tr("Use this slide"), c.name))]);
        head.append(&check);
        head.append(&gtk::Label::builder().label(&c.name).xalign(0.0).hexpand(true).css_classes(["heading"]).build());
        card.append(&head);

        let note = gtk::Label::builder().xalign(0.0).wrap(true).css_classes(["warning"]).visible(false).build();
        card.append(&note);
        let mut after = None;
        match &c.measured {
            None => {
                note.set_label(c.reason.unwrap_or_else(|| tr("No clear whites to measure")));
                note.set_visible(true);
            }
            Some(m) => {
                let (red, blue) = (format!("{:.2}", m.colour.red), format!("{:.2}", m.colour.blue));
                card.append(&gtk::Label::builder().label(tr_format!("Red {red}, blue {blue}", red = red, blue = blue)).xalign(0.0).css_classes(["dim-label"]).build());
                let pics = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                pics.set_homogeneous(true);
                let (col, _) = picture_column(tr("As scanned"), Some(m.scanned.clone()));
                pics.append(&col);
                let (col, _) = picture_column(tr("Corrected now"), Some(m.now.clone()));
                pics.append(&col);
                let (col, picture) = picture_column(tr("Corrected with the measured colour"), None);
                pics.append(&col);
                after = Some(picture);
                card.append(&pics);
            }
        }
        let (ui2, idx) = (ui.clone(), i);
        check.connect_toggled(move |c| {
            ui2.checked.borrow_mut()[idx] = c.is_active();
            refresh(&ui2);
        });
        ui.list.append(&card);
        rows.push(Row { note, after });
    }
    *ui.rows.borrow_mut() = rows;
}

pub(super) fn frame_name(roll: &nv_store::Roll, idx: u32) -> String {
    roll.frame(idx).and_then(|f| f.label.clone()).unwrap_or_else(|| format!("{} {idx}", tr("Frame")))
}

/// The bar along the bottom of a window while its slides are measured.
pub(super) fn measuring_bar() -> gtk::ProgressBar {
    gtk::ProgressBar::builder().show_text(true).text(tr("Measuring…")).margin_top(10).margin_bottom(14).margin_start(18).margin_end(18).build()
}

/// `done` slides of `total` are measured and the next one is under way.
pub(super) fn show_measuring(bar: &gtk::ProgressBar, done: usize, total: usize) {
    bar.set_text(Some(&tr_format!("Measuring frame {n} of {total}…", n = done + 1, total = total)));
    bar.set_fraction(done as f64 / total.max(1) as f64);
}

impl Window {
    /// The menu action: measure the selected Kodachrome slides and open the dialog.
    pub(super) fn open_measure_film_colour(&self) {
        let Some(root) = self.imp().roll_root.borrow().clone() else { return };
        let selected = self.selected_indices();
        let mut cands: Vec<Candidate> = Vec::new();
        let mut pending: Vec<(usize, ProcessParams)> = Vec::new();
        let mut usable = 0usize;
        {
            let roll = self.imp().roll.borrow();
            let Some(roll) = roll.as_ref() else { return };
            let order: Vec<u32> = roll.frames.iter().map(|f| f.index).filter(|i| selected.contains(i)).collect();
            for idx in order {
                let params = self.effective_params(idx);
                if params.image_type != ImageType::Kodachrome {
                    continue;
                }
                let Some((preview, scan)) = self.frame_files(idx) else { continue };
                let Some(source) = scan.or(preview) else { continue };
                let reason = params.input.is_some().then(|| tr("A scanner profile is in use"));
                if reason.is_none() {
                    usable += 1;
                    pending.push((cands.len(), params));
                }
                cands.push(Candidate { name: frame_name(roll, idx), source, reason, measured: None });
            }
        }
        if usable < MIN_SLIDES {
            self.show_toast(tr("Select at least three Kodachrome slides from the same film."));
            return;
        }

        let focus = self.selected();
        let now = focus.map(|i| self.effective_params(i).conversion.film_density.unwrap_or(BUILT_IN)).unwrap_or(BUILT_IN);
        let roll_has = self.imp().roll.borrow().as_ref().is_some_and(|r| r.settings.process.film_density.is_some());
        let frame_has = {
            let roll = self.imp().roll.borrow();
            roll.as_ref().is_some_and(|r| selected.iter().any(|&i| r.frame(i).is_some_and(|f| f.overrides.film_density.is_some())))
        };

        let window = adw::Window::builder().transient_for(self).modal(true).title(tr("Measure Film Colour")).default_width(640).default_height(720).build();
        let cancel = gtk::Button::builder().label(tr("Cancel")).build();
        let apply = gtk::Button::builder().label(tr("Apply")).css_classes(["suggested-action"]).sensitive(false).build();
        let builtin = gtk::Button::builder().label(tr("Use Built-in Values")).visible(roll_has || frame_has).halign(gtk::Align::Start).build();
        let header = adw::HeaderBar::builder().show_end_title_buttons(false).show_start_title_buttons(false).build();
        header.pack_start(&cancel);
        header.pack_end(&apply);

        let progress = measuring_bar();
        let intro = gtk::Label::builder()
            .label(tr("The brightest spots in each picture are used, because they are usually white. Leave out a slide whose marked spots are not white."))
            .xalign(0.0)
            .wrap(true)
            .build();
        let summary = gtk::Label::builder().xalign(0.0).wrap(true).css_classes(["heading"]).build();
        let uncertain = gtk::Label::builder().xalign(0.0).wrap(true).css_classes(["warning"]).visible(false).build();
        let list = gtk::Box::new(gtk::Orientation::Vertical, 12);
        let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
        body.set_margin_top(12);
        body.set_margin_bottom(12);
        body.set_margin_start(12);
        body.set_margin_end(12);
        body.append(&intro);
        body.append(&list);
        body.append(&summary);
        body.append(&uncertain);
        body.append(&builtin);
        let scroller = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&body).build();
        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        content.append(&header);
        content.append(&scroller);
        content.append(&progress);
        window.set_content(Some(&content));

        let ui = Rc::new(Ui {
            win: self.downgrade(),
            root: root.clone(),
            now,
            progress: progress.clone(),
            list,
            summary,
            uncertain,
            apply: apply.clone(),
            cands: RefCell::new(None),
            checked: RefCell::new(Vec::new()),
            rows: RefCell::new(Vec::new()),
            group: RefCell::new(None),
            generation: Cell::new(0),
            closed: Cell::new(false),
        });
        {
            let ui = ui.clone();
            window.connect_close_request(move |_| {
                ui.closed.set(true);
                // The rows hold this state and it holds them: let both go, and the pictures.
                ui.cands.take();
                ui.rows.take();
                while let Some(row) = ui.list.first_child() {
                    ui.list.remove(&row);
                }
                glib::Propagation::Proceed
            });
        }
        {
            let w = window.clone();
            cancel.connect_clicked(move |_| w.close());
        }
        {
            let (ui, w) = (ui.clone(), window.clone());
            apply.connect_clicked(move |_| {
                let group = ui.group.borrow().clone();
                let (Some(group), Some(win)) = (group, ui.win.upgrade()) else { return };
                let slides = ui.checked.borrow().iter().filter(|c| **c).count();
                win.apply_film_colour(&ui.root, Some(group.density), slides);
                w.close();
            });
        }
        {
            let (ui, w) = (ui.clone(), window.clone());
            builtin.connect_clicked(move |_| {
                if let Some(win) = ui.win.upgrade() {
                    win.apply_film_colour(&ui.root, None, 0);
                }
                w.close();
            });
        }
        window.present();

        glib::MainContext::default().spawn_local(async move {
            let total = pending.len();
            for (n, (i, params)) in pending.into_iter().enumerate() {
                if !ui.alive() {
                    return;
                }
                show_measuring(&ui.progress, n, total);
                let job_src = cands[i].source.clone();
                let measured = gio::spawn_blocking(move || measure_source(job_src, params)).await.ok().flatten();
                cands[i].measured = measured;
            }
            if !ui.alive() {
                return;
            }
            ui.progress.set_visible(false);
            let cands = Arc::new(cands);
            *ui.cands.borrow_mut() = Some(cands.clone());
            build_rows(&ui, &cands);
            refresh(&ui);
        });
    }

    /// Measure Film Colour's Apply: the measured shares on the roll, and no
    /// curve, since its one value replaces the fitted one. Undoable.
    pub(super) fn apply_film_colour(&self, root: &Path, density: Option<[f32; 3]>, slides: usize) -> bool {
        let indices = self.selected_indices();
        let message = match density {
            Some(_) => tr_format!("Film colour measured on {n} slides and applied to the roll", n = slides),
            None => tr("Built-in film colour restored for this roll").to_owned(),
        };
        self.apply_film(root, density, None, &indices, &message)
    }

    /// The one place a film colour goes onto a roll: the roll's shares and
    /// curve (`None` takes them off), and the frames' own shares and curves
    /// cleared, so the frames follow the roll. Shared by Measure Film Colour
    /// and Fit Colour Curve. The change is one undo step. Refuses when the
    /// open roll is not `root`.
    pub(super) fn apply_film(&self, root: &Path, density: Option<[f32; 3]>, curve: Option<FilmCurve>, indices: &[u32], message: &str) -> bool {
        if !self.is_open_roll(Some(root)) {
            self.show_toast(tr("The open roll changed, so the film colour was not applied"));
            return false;
        }
        let before = self.imp().roll.borrow().as_ref().map(|r| (r.settings.process.film_density, r.settings.process.film_curve));
        let Some((before_density, before_curve)) = before else { return false };
        let states = self.snapshot_of(indices.to_vec());
        {
            let mut roll = self.imp().roll.borrow_mut();
            let Some(roll) = roll.as_mut() else { return false };
            roll.settings.process.film_density = density;
            roll.settings.process.film_curve = curve;
            for &i in indices {
                if let Some(f) = roll.frame_mut(i) {
                    f.overrides.film_density = None;
                    f.overrides.film_curve = None;
                }
            }
        }
        self.leave_as_scanned(indices);
        self.reload_after_film_change();
        *self.imp().film_undo.borrow_mut() =
            FilmSlots { undo: Some(FilmStep { root: root.to_path_buf(), density: before_density, curve: before_curve, frames: states }), redo: None };
        self.schedule_autosave();
        self.show_toast(message);
        true
    }

    pub(super) fn reload_after_film_change(&self) {
        self.load_params_for(self.selected());
        self.rebuild_frame_list();
        self.spawn_thumbnails(self.all_frame_indices());
    }

    /// Any recorded edit makes the film colour step out of date.
    pub(super) fn forget_film_steps(&self) {
        *self.imp().film_undo.borrow_mut() = FilmSlots::default();
    }

    /// Undo (or, with `redo`, redo) the last film colour change if it is the
    /// next step. Returns false when it is not, and the other edits go on.
    pub(super) fn film_step(&self, redo: bool) -> bool {
        let step = {
            let mut slots = self.imp().film_undo.borrow_mut();
            let slot = if redo { &mut slots.redo } else { &mut slots.undo };
            if slot.as_ref().is_some_and(|s| self.is_open_roll(Some(&s.root))) { slot.take() } else { None }
        };
        let Some(step) = step else { return false };

        let indices: Vec<u32> = step.frames.iter().map(|s| s.index).collect();
        let now = self.snapshot_of(indices.clone());
        let (density_now, curve_now) = self.imp().roll.borrow().as_ref().map(|r| (r.settings.process.film_density, r.settings.process.film_curve)).unwrap_or((None, None));
        if let Some(roll) = self.imp().roll.borrow_mut().as_mut() {
            roll.settings.process.film_density = step.density;
            roll.settings.process.film_curve = step.curve;
        }
        self.leave_as_scanned(&indices);
        self.restore_states(step.frames);
        self.reload_after_film_change();
        self.schedule_autosave();

        let counterpart = FilmStep { root: step.root, density: density_now, curve: curve_now, frames: now };
        let mut slots = self.imp().film_undo.borrow_mut();
        if redo {
            slots.undo = Some(counterpart);
        } else {
            slots.redo = Some(counterpart);
        }
        true
    }

    /// A normal undo or redo ends the film colour step in the other direction.
    pub(super) fn forget_film_redo(&self) {
        self.imp().film_undo.borrow_mut().redo = None;
    }

    pub(super) fn forget_film_undo(&self) {
        self.imp().film_undo.borrow_mut().undo = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each pixel records its own place in its red channel. Marking a pixel
    /// before turning must mark the pixel that the turn puts in that place.
    #[test]
    fn marks_land_where_their_pixel_is_after_turning_and_flipping() {
        let (w, h) = (5usize, 3usize);
        for rotation in 0..4u8 {
            for flip_h in [false, true] {
                for flip_v in [false, true] {
                    let o = nv_process::Orientation { rotation, flip_h, flip_v };
                    let mut px = vec![0u8; w * h * 4];
                    for i in 0..w * h {
                        px[i * 4] = i as u8;
                        px[i * 4 + 3] = 255;
                    }
                    let mut marked = px.clone();
                    draw_marks(&mut marked, w, h, &[[1, 1]]);
                    let (_, _, plain) = o.apply(&px, w, h, 4);
                    let (w2, h2, out) = o.apply(&marked, w, h, 4);
                    // Where the pixel (1, 1), which holds the value 6, went.
                    let at = plain.as_chunks::<4>().0.iter().position(|p| p[0] == 6).expect("the pixel is somewhere");
                    assert_eq!(&out[at * 4..at * 4 + 4], &MARK, "rotation {rotation} flip {flip_h} {flip_v}");
                    assert!(at < w2 * h2);
                }
            }
        }
    }

    /// A mark at the corner covers the 2 by 2 part of its block that is inside
    /// the picture, and nothing beyond it, not even by wrapping round.
    #[test]
    fn a_mark_at_the_edge_is_clipped_not_wrapped() {
        let mut px = vec![0u8; 3 * 2 * 4];
        draw_marks(&mut px, 3, 2, &[[0, 0]]);
        for (x, y) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            assert_eq!(&px[(y * 3 + x) * 4..(y * 3 + x) * 4 + 4], &MARK, "({x}, {y}) not marked");
        }
        for (x, y) in [(2, 0), (2, 1)] {
            assert_eq!(&px[(y * 3 + x) * 4..(y * 3 + x) * 4 + 4], &[0, 0, 0, 0], "({x}, {y}) marked");
        }
    }

    #[test]
    fn the_summary_gives_the_group_and_the_current_shares() {
        let s = summary_text(Some([0.87, 1.0, 0.70]), [0.89, 1.0, 0.69]);
        for part in ["0.87", "0.70", "0.89", "0.69"] {
            assert!(s.contains(part), "{s}");
        }
        assert_eq!(summary_text(None, [0.89, 1.0, 0.69]), tr("At least three slides are needed."));
    }

    #[test]
    fn the_uncertain_line_names_the_count() {
        assert!(uncertain_text(3).contains('3'));
    }
}
