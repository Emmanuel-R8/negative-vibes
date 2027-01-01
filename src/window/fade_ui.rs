//! Restore Faded Colour on automatic. The amount follows the film type, and for
//! a Kodachrome what its own slides say (`nv_process::film_fade`). Setting it by
//! hand turns automatic off.
use super::Window;
use super::history::Scope;
use crate::i18n::tr;
use adw::prelude::*;
use adw::subclass::prelude::ObjectSubclassIsExt;
use nv_process::film_fade::{self, Fading};
use nv_process::{DEFAULT_PROXY_PIXELS, ImageType, ProcessParams};
use nv_store::{RawReader, Roll};

/// The blacks are known for this scanner only; another one may not see as deep.
const SCANNER: &str = "8200i";

fn type_of(roll: &Roll, overrides: &nv_process::Settings) -> ImageType {
    overrides.image_type.or(roll.settings.process.image_type).unwrap_or(ImageType::ColourNegative)
}

/// The full scans the roll's Kodachrome can be judged by: frame, file, and the black if measured.
fn judged(roll: &Roll) -> impl Iterator<Item = (u32, &str, Option<f32>)> {
    roll.frames
        .iter()
        .filter(|f| type_of(roll, &f.overrides) == ImageType::Kodachrome)
        .filter_map(|f| f.raw.as_ref().filter(|r| r.scan.scanner.contains(SCANNER)).map(|r| (f.index, r.filename.as_str(), r.black)))
}

fn fading(roll: &Roll) -> Fading {
    film_fade::read(&judged(roll).filter_map(|(_, _, b)| b).collect::<Vec<_>>())
}

/// What automatic gives film of type `t` on this roll.
fn automatic(roll: &Roll, t: ImageType) -> f32 {
    match t {
        ImageType::Kodachrome => fading(roll).setting(),
        t => nv_process::default_vibrance(t),
    }
}

/// Put the automatic amount in `p`, unless the roll or the frame has its own.
pub(super) fn apply(roll: &Roll, frame: Option<u32>, p: &mut ProcessParams) {
    let own = frame.and_then(|i| roll.frame(i)).and_then(|f| f.overrides.acr);
    if roll.settings.restore_auto && roll.settings.process.acr.is_none() && own.is_none() {
        p.colour.acr = automatic(roll, p.image_type);
    }
}

impl Window {
    /// Whether `amount` for film of type `t`, set in `scope`, is what automatic gives there anyway.
    pub(super) fn is_automatic_restore(&self, amount: f32, t: ImageType, scope: Scope) -> bool {
        let roll = self.imp().roll.borrow();
        roll.as_ref().is_some_and(|r| r.settings.restore_auto && (scope == Scope::Roll || r.settings.process.acr.is_none()) && automatic(r, t) == amount)
    }

    /// The film type changed: show the amount for the new one, in the same edit.
    pub(super) fn suit_restore_to_type(&self, t: ImageType) {
        let amount = self.imp().roll.borrow().as_ref().filter(|r| r.settings.restore_auto && r.settings.process.acr.is_none()).map(|r| automatic(r, t));
        let own = self.selected().and_then(|i| self.imp().roll.borrow().as_ref()?.frame(i)?.overrides.acr);
        if let (Some(amount), None, Some((_, row, _))) = (amount, own, self.imp().colour_rows.borrow().as_ref()) {
            self.imp().updating_ui.set(true);
            row.set_value(amount as f64);
            self.imp().updating_ui.set(false);
        }
    }

    /// Go back to automatic, for the roll and the frame on screen.
    pub(super) fn restore_automatically(&self) {
        let selected = self.selected();
        {
            let mut roll = self.imp().roll.borrow_mut();
            let Some(roll) = roll.as_mut() else { return };
            roll.settings.restore_auto = true;
            roll.settings.process.acr = None;
            if let Some(f) = selected.and_then(|i| roll.frame_mut(i)) {
                f.overrides.acr = None;
            }
        }
        self.leave_as_scanned(&self.all_frame_indices());
        self.reload_after_film_change();
        self.schedule_autosave();
        self.measure_fading();
    }

    /// Read the black of the scans that have none yet, one after another, off the UI thread.
    pub(super) fn measure_fading(&self) {
        let imp = self.imp();
        self.show_fading();
        if imp.fading_busy.get() {
            return;
        }
        // A file that could not be read is left for another session.
        let next = imp.roll.borrow().as_ref().filter(|r| r.settings.restore_auto).and_then(|r| {
            judged(r).filter(|(_, _, b)| b.is_none()).find_map(|(i, name, _)| self.raw_file(name).filter(|p| !imp.fading_unread.borrow().contains(p)).map(|p| (i, p)))
        });
        let Some((idx, path)) = next else { return };
        let root = imp.roll_root.borrow().clone();
        // A rescan keeps the file's name, so the time tells the two apart.
        let scan_of = move |win: &Window| win.imp().roll.borrow().as_ref()?.frame(idx)?.raw.as_ref().map(|r| (r.filename.clone(), r.scan.scanned_at.clone()));
        let scan = scan_of(self);
        imp.fading_busy.set(true);
        self.show_fading();
        let weak = self.downgrade();
        glib::MainContext::default().spawn_local(async move {
            let file = path.clone();
            // Zero: read, and nothing dark enough to tell.
            let black =
                gio::spawn_blocking(move || RawReader::proxy(&file, DEFAULT_PROXY_PIXELS).ok().map(|(p, _)| film_fade::slide_black(&p).unwrap_or(0.0))).await.ok().flatten();
            let Some(win) = weak.upgrade() else { return };
            let imp = win.imp();
            imp.fading_busy.set(false);
            if black.is_none() {
                imp.fading_unread.borrow_mut().insert(path);
            } else if win.is_open_roll(root.as_deref()) && scan_of(&win) == scan {
                let amount = |win: &Window| win.imp().roll.borrow().as_ref().map(|r| automatic(r, ImageType::Kodachrome));
                let before = amount(&win);
                if let Some(raw) = imp.roll.borrow_mut().as_mut().and_then(|r| r.frame_mut(idx)).and_then(|f| f.raw.as_mut()) {
                    raw.black = black;
                }
                if amount(&win) != before {
                    win.reload_after_film_change();
                }
                win.schedule_autosave();
            }
            win.measure_fading();
        });
    }

    /// Say under the control what automatic is doing.
    pub(super) fn show_fading(&self) {
        let imp = self.imp();
        let rows = imp.colour_rows.borrow();
        let Some((_, row, _)) = rows.as_ref() else { return };
        let text = {
            let roll = imp.roll.borrow();
            let own = self.selected().and_then(|i| roll.as_ref()?.frame(i)?.overrides.acr);
            match roll.as_ref().filter(|r| r.settings.restore_auto && r.settings.process.acr.is_none() && own.is_none()) {
                None => tr("Percent. Revives dull colour, leaves vivid colour alone").to_owned(),
                Some(roll) => {
                    let t = self.selected().and_then(|i| roll.frame(i)).map_or_else(|| type_of(roll, &Default::default()), |f| type_of(roll, &f.overrides));
                    let n = judged(roll).filter(|(_, _, b)| b.is_some_and(|b| b > 0.0)).count();
                    match (t, fading(roll)) {
                        (ImageType::ColourNegative, _) => tr("Automatic: the usual amount for negatives").to_owned(),
                        (ImageType::BwNegative | ImageType::Positive, _) => tr("Automatic: not used for this film").to_owned(),
                        (_, _) if imp.fading_busy.get() => tr("Automatic: measuring the slides…").to_owned(),
                        (_, Fading::TooFew) => tr_format!("Automatic: {n} of the {needed} scanned slides needed to measure fading", n = n, needed = film_fade::MIN_SLIDES),
                        (_, Fading::Unsure) => tr("Automatic: could not tell whether the film has faded").to_owned(),
                        (_, Fading::NotFaded) => tr_format!("Automatic: no fading found in {n} slides", n = n),
                        (_, Fading::Faded(loss)) => tr_format!("Automatic: about {p}% of the colour has faded", p = (loss * 100.0).round()),
                    }
                }
            }
        };
        row.set_subtitle(&text);
    }
}
